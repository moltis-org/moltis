//! Sub-agent tool: lets the LLM delegate tasks to a child agent loop.

use std::{
    collections::HashSet,
    sync::{Arc, OnceLock},
};

use {
    async_trait::async_trait,
    futures::{FutureExt, future::Abortable},
    tracing::info,
};

use crate::{
    error::Error,
    params::{bool_param, str_param, string_array_param, u64_param},
    policy::ToolPolicy,
    spawn_agent_tasks::{SpawnTaskStore, SpawnTaskUpdate},
};

use {
    moltis_agents::{
        AgentRunError,
        model::LlmProvider,
        provider_chain::ProviderChain,
        runner::{AgentLoopLimits, RunnerEvent, run_agent_loop_with_context_and_limits},
        tool_registry::{AgentTool, ToolRegistry, ToolSource},
    },
    moltis_config::{
        AgentRuntimeLimits,
        schema::{AgentPreset, AgentsConfig, FailoverConfig, PresetMcpPolicy},
    },
    moltis_providers::ProviderRegistry,
    moltis_sessions::{metadata::SqliteSessionMetadata, store::SessionStore},
};

use crate::sessions_communicate::{
    SendToSessionFn, SessionAccessPolicy, SessionsHistoryTool, SessionsListTool,
    SessionsSearchTool, SessionsSendTool,
};

/// Maximum nesting depth for sub-agents (prevents infinite recursion).
const MAX_SPAWN_DEPTH: u64 = 3;

/// Tool parameter injected via `tool_context` to track nesting depth.
const SPAWN_DEPTH_KEY: &str = "_spawn_depth";

/// Tool parameter injected by the runner to list the MCP tool names the
/// parent turn was actually allowed to use after its session/policy filters
/// (`mcp_disabled`, request `_tool_policy`, global and preset layers). A
/// sub-agent may never regain MCP tools outside this set; absent means the
/// parent had no such restriction.
const ALLOWED_MCP_TOOLS_KEY: &str = "_allowed_mcp_tools";

/// Narrow `parent_allowed_mcp` by this child's preset MCP server policy for a
/// nested spawn. Returns `None` only when there was no parent list and the
/// preset imposes no MCP restriction; otherwise returns the explicit tool-name
/// allow-list the nested spawn should enforce.
fn narrow_allowed_mcp(
    parent_allowed: Option<&HashSet<String>>,
    source: &ToolRegistry,
    preset_mcp: &PresetMcpPolicy,
) -> Option<Vec<String>> {
    let preset_filtered: Vec<String> = match preset_mcp {
        PresetMcpPolicy::All => source.list_mcp_names(),
        PresetMcpPolicy::Allow(servers) => source
            .clone_allowed_entries(|_, entry_source| match entry_source {
                ToolSource::Mcp { server } => servers.iter().any(|allowed| allowed == server),
                _ => true,
            })
            .list_mcp_names(),
        PresetMcpPolicy::Deny(servers) => source
            .clone_allowed_entries(|_, entry_source| match entry_source {
                ToolSource::Mcp { server } => !servers.iter().any(|denied| denied == server),
                _ => true,
            })
            .list_mcp_names(),
    };
    match parent_allowed {
        Some(allowed) => Some(
            preset_filtered
                .into_iter()
                .filter(|name| allowed.contains(name))
                .collect(),
        ),
        None => {
            if matches!(preset_mcp, PresetMcpPolicy::All) {
                None
            } else {
                Some(preset_filtered)
            }
        },
    }
}

/// Parse the parent's allowed MCP tool set from the tool call params.
///
/// Returns `None` when the runner did not supply the key (no parent
/// restriction) and `Some(set)` when it did, including an empty set (the
/// parent turn had every MCP tool filtered out).
fn parse_parent_allowed_mcp(params: &serde_json::Value) -> crate::Result<Option<HashSet<String>>> {
    let Some(raw) = params.get(ALLOWED_MCP_TOOLS_KEY).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let arr = raw.as_array().ok_or_else(|| {
        Error::message(format!(
            "parameter '{ALLOWED_MCP_TOOLS_KEY}' must be an array"
        ))
    })?;
    let mut allowed = HashSet::with_capacity(arr.len());
    for item in arr {
        if let Some(name) = item.as_str()
            && !name.trim().is_empty()
        {
            allowed.insert(name.trim().to_string());
        }
    }
    Ok(Some(allowed))
}

/// Minimal delegate-only toolset for coordinator-style sub-agents.
const DELEGATE_TOOLS: &[&str] = &[
    "spawn_agent",
    "spawn_status",
    "spawn_result",
    "spawn_list",
    "cancel_spawn",
    "sessions_list",
    "sessions_history",
    "sessions_search",
    "sessions_send",
    "task_list",
];

/// Callback for emitting events from the sub-agent back to the parent UI.
pub type OnSpawnEvent = Arc<dyn Fn(RunnerEvent) + Send + Sync>;

/// Resolved provider handle plus optional `ProviderChain` reference so callers
/// can inspect which fallback model actually answered after execution.
struct ResolvedProvider {
    provider: Arc<dyn LlmProvider>,
    chain: Option<Arc<ProviderChain>>,
}

impl ResolvedProvider {
    fn single(provider: Arc<dyn LlmProvider>) -> Self {
        Self {
            provider,
            chain: None,
        }
    }

    fn chained(chain: Arc<ProviderChain>) -> Self {
        let provider: Arc<dyn LlmProvider> = Arc::clone(&chain) as Arc<dyn LlmProvider>;
        Self {
            provider,
            chain: Some(chain),
        }
    }

    fn primary_model_id(&self) -> String {
        self.provider.id().to_string()
    }

    fn active_model_id(&self) -> String {
        self.chain
            .as_deref()
            .map_or_else(|| self.provider.id(), ProviderChain::last_used_model)
            .to_string()
    }
}

/// Dependencies for building policy-aware session tools in sub-agents.
#[derive(Clone)]
pub struct SessionDeps {
    pub session_metadata: Arc<SqliteSessionMetadata>,
    pub session_store: Arc<SessionStore>,
    pub send_to_session: SendToSessionFn,
}

/// A tool that spawns a sub-agent running its own agent loop.
///
/// By default the sub-agent executes synchronously (blocks until done) and
/// its result is returned as the tool output. With `nonblocking: true`, the
/// sub-agent runs in the background and the caller gets a `task_id` to poll
/// via `spawn_status` / `spawn_result`.
///
/// Sub-agents get a filtered copy of the parent's tool registry and a
/// focused system prompt.
pub struct SpawnAgentTool {
    provider_registry: Arc<tokio::sync::RwLock<ProviderRegistry>>,
    default_provider: Arc<dyn LlmProvider>,
    tool_registry: Arc<ToolRegistry>,
    /// Live shared registry the gateway keeps in sync with MCP servers. When
    /// set, MCP-sourced tools are refreshed from it on every spawn so servers
    /// started, added, or restarted after the tool was built reach sub-agents.
    shared_tool_registry: Option<Arc<tokio::sync::RwLock<ToolRegistry>>>,
    agents_config: Option<Arc<tokio::sync::RwLock<AgentsConfig>>>,
    failover_config: Option<FailoverConfig>,
    on_event: Option<OnSpawnEvent>,
    session_deps: Option<SessionDeps>,
    task_store: Arc<SpawnTaskStore>,
}

impl SpawnAgentTool {
    pub fn new(
        provider_registry: Arc<tokio::sync::RwLock<ProviderRegistry>>,
        default_provider: Arc<dyn LlmProvider>,
        tool_registry: Arc<ToolRegistry>,
    ) -> Self {
        Self {
            provider_registry,
            default_provider,
            tool_registry,
            shared_tool_registry: None,
            agents_config: None,
            failover_config: None,
            on_event: None,
            session_deps: None,
            task_store: default_spawn_task_store(),
        }
    }

    /// Attach the live shared tool registry that MCP tools are synchronized
    /// into. MCP-sourced tools are refreshed from it on every spawn, so MCP
    /// servers started or changed after `new()` are visible to sub-agents.
    pub fn with_shared_tool_registry(
        mut self,
        shared_tool_registry: Arc<tokio::sync::RwLock<ToolRegistry>>,
    ) -> Self {
        self.shared_tool_registry = Some(shared_tool_registry);
        self
    }

    /// Set an event callback so sub-agent activity is visible to the UI.
    pub fn with_on_event(mut self, on_event: OnSpawnEvent) -> Self {
        self.on_event = Some(on_event);
        self
    }

    /// Attach agent preset config for `preset` lookups.
    pub fn with_agents_config(
        mut self,
        agents_config: Arc<tokio::sync::RwLock<AgentsConfig>>,
    ) -> Self {
        self.agents_config = Some(agents_config);
        self
    }

    /// Attach global failover configuration used when a preset does not define
    /// its own `fallback_models`.
    pub fn with_failover(mut self, failover_config: FailoverConfig) -> Self {
        self.failover_config = Some(failover_config);
        self
    }

    /// Provide session dependencies so sub-agents can get policy-aware session tools.
    pub fn with_session_deps(mut self, deps: SessionDeps) -> Self {
        self.session_deps = Some(deps);
        self
    }

    /// Share background task state with `spawn_status` and `spawn_result`.
    pub fn with_task_store(mut self, task_store: Arc<SpawnTaskStore>) -> Self {
        self.task_store = task_store;
        self
    }

    fn emit(&self, event: RunnerEvent) {
        if let Some(ref cb) = self.on_event {
            cb(event);
        }
    }

    /// Snapshot the tool source for a sub-agent: the non-MCP tools captured at
    /// construction time, plus the MCP-sourced tools currently registered in
    /// the live shared registry. MCP servers can start, restart, or be added at
    /// runtime, so MCP tools are read fresh on every spawn. Only MCP tools are
    /// picked up from the shared registry; tools registered into it after the
    /// static snapshot for safety reasons (for example private connector tools)
    /// stay out of sub-agents.
    async fn live_tool_source(&self, parent_allowed_mcp: Option<&HashSet<String>>) -> ToolRegistry {
        let Some(shared) = self.shared_tool_registry.as_ref() else {
            let mut source = (*self.tool_registry).clone_without(&[]);
            // A static snapshot may predate the parent's filters. When the
            // runner tells us which MCP tools the parent turn could use, only
            // those may reach the child.
            if let Some(allowed) = parent_allowed_mcp {
                source = source.clone_allowed_entries(|name, entry_source| {
                    !matches!(entry_source, ToolSource::Mcp { .. }) || allowed.contains(name)
                });
            }
            return source;
        };
        let guard = shared.read().await;
        let mut source = self.tool_registry.clone_without_mcp();
        let mcp_tools = guard.clone_allowed_entries(|name, entry_source| {
            matches!(entry_source, ToolSource::Mcp { .. })
                && parent_allowed_mcp.is_none_or(|allowed| allowed.contains(name))
        });
        source.extend_from(&mcp_tools);
        source
    }

    fn build_sub_tools_from(
        &self,
        source: &ToolRegistry,
        allow_tools: &[String],
        deny_tools: &[String],
        delegate_only: bool,
        preset_mcp: &PresetMcpPolicy,
    ) -> ToolRegistry {
        // Allow/deny entries support glob patterns (for example the documented
        // preset `tools.deny = ["mcp__<server>__*"]`), matching the main-chat
        // policy layer (`ToolPolicy::is_allowed`). The sibling `delegate_only`
        // path stays an exact-name check against `DELEGATE_TOOLS`.
        let allow_policy = ToolPolicy {
            allow: allow_tools.to_vec(),
            deny: Vec::new(),
        };
        let deny_policy = ToolPolicy {
            allow: Vec::new(),
            deny: deny_tools.to_vec(),
        };
        let mut sub_tools = if delegate_only {
            let allowed: HashSet<&str> = DELEGATE_TOOLS.iter().copied().collect();
            source.clone_allowed_by(|name| allowed.contains(name))
        } else if !allow_tools.is_empty() {
            source.clone_allowed_by(|name| name != "spawn_agent" && allow_policy.is_allowed(name))
        } else {
            // Default behavior preserves old semantics.
            source.clone_without(&["spawn_agent"])
        };

        if !deny_tools.is_empty() {
            sub_tools = sub_tools.clone_allowed_by(|name| deny_policy.is_allowed(name));
        }

        // Preset MCP server policy (allow_servers / deny_servers) applies to
        // sub-agents, matching the main-chat runtime tool filters.
        match preset_mcp {
            PresetMcpPolicy::All => {},
            PresetMcpPolicy::Allow(servers) => {
                sub_tools = sub_tools.clone_allowed_entries(|_, source| match source {
                    ToolSource::Mcp { server } => servers.iter().any(|allowed| allowed == server),
                    _ => true,
                });
            },
            PresetMcpPolicy::Deny(servers) => {
                sub_tools = sub_tools.clone_allowed_entries(|_, source| match source {
                    ToolSource::Mcp { server } => !servers.iter().any(|denied| denied == server),
                    _ => true,
                });
            },
        }

        if delegate_only && sub_tools.get("spawn_agent").is_none() {
            sub_tools.replace(Box::new(self.child_spawn_tool()));
        }

        sub_tools
    }

    #[cfg(test)]
    fn build_sub_tools(
        &self,
        allow_tools: &[String],
        deny_tools: &[String],
        delegate_only: bool,
    ) -> ToolRegistry {
        self.build_sub_tools_from(
            &self.tool_registry,
            allow_tools,
            deny_tools,
            delegate_only,
            &PresetMcpPolicy::All,
        )
    }

    fn child_spawn_tool(&self) -> Self {
        Self {
            provider_registry: Arc::clone(&self.provider_registry),
            default_provider: Arc::clone(&self.default_provider),
            tool_registry: Arc::clone(&self.tool_registry),
            shared_tool_registry: self.shared_tool_registry.clone(),
            agents_config: self.agents_config.clone(),
            failover_config: self.failover_config.clone(),
            on_event: self.on_event.clone(),
            session_deps: self.session_deps.clone(),
            task_store: Arc::clone(&self.task_store),
        }
    }

    /// Apply reasoning_effort from the agent preset to the provider, if set.
    ///
    /// Returns the original provider if reasoning_effort is not configured or
    /// the provider doesn't support it. Warns when the preset overrides a
    /// reasoning effort already set via the model ID suffix.
    fn maybe_apply_reasoning_effort(
        provider: Arc<dyn LlmProvider>,
        preset: Option<&AgentPreset>,
    ) -> Arc<dyn LlmProvider> {
        let Some(effort) = preset.and_then(|p| p.reasoning_effort) else {
            return provider;
        };
        // Warn if the provider already has a (different) reasoning effort from
        // the model ID suffix — the preset value will take precedence.
        if let Some(existing) = provider.reasoning_effort()
            && existing != effort
        {
            tracing::warn!(
                model = %provider.id(),
                existing = ?existing,
                preset = ?effort,
                "preset reasoning_effort overrides model-ID suffix; using preset value"
            );
        }
        let cloned = Arc::clone(&provider);
        let new_provider = cloned.with_reasoning_effort(effort);
        if new_provider.is_none() {
            info!(
                model = %provider.id(),
                ?effort,
                "provider does not support reasoning effort; ignoring preset setting"
            );
        }
        new_provider.unwrap_or(provider)
    }

    async fn resolve_preset(
        &self,
        params: &serde_json::Value,
    ) -> crate::Result<(Option<String>, Option<AgentPreset>)> {
        let explicit_name = str_param(params, "preset").map(String::from);

        let Some(ref agents_config) = self.agents_config else {
            if explicit_name.is_some() {
                return Err(Error::message(
                    "spawn preset requested but agents presets are not configured",
                ));
            }
            return Ok((None, None));
        };

        let agents = agents_config.read().await;
        let preset_name = explicit_name.or_else(|| agents.default_preset.clone());
        let Some(preset_name) = preset_name else {
            return Ok((None, None));
        };
        let preset = agents.get_preset(&preset_name).cloned().ok_or_else(|| {
            Error::message(format!(
                "spawn preset '{preset_name}' not found in config.agents.presets"
            ))
        })?;
        Ok((Some(preset_name), Some(preset)))
    }

    fn provider_identity_key(provider: &dyn LlmProvider) -> (String, String) {
        (
            provider.name().to_string(),
            moltis_providers::model_id::raw_model_id(provider.id()).to_string(),
        )
    }

    /// Resolve the primary provider and any failover chain for this sub-agent.
    ///
    /// Precedence for fallbacks:
    /// 1. Non-empty `preset.fallback_models` (unless the caller explicitly
    ///    overrode `model` to a different resolved provider/model than the
    ///    preset's primary provider).
    /// 2. If a preset pins `model` without configuring `fallback_models`, keep
    ///    that model pin exact (no automatic global failover to unrelated
    ///    providers such as cloud APIs when a local model is pinned).
    /// 3. Otherwise, inherit global `failover_config` attached via
    ///    [`Self::with_failover`] (respecting `enabled` and `exact_model`,
    ///    matching the main chat runner).
    async fn resolve_provider(
        &self,
        explicit_model: Option<&str>,
        preset: Option<&AgentPreset>,
        preset_name: Option<&str>,
    ) -> crate::Result<ResolvedProvider> {
        let model_id = explicit_model
            .map(str::to_string)
            .or_else(|| preset.and_then(|p| p.model.clone()));

        let reg = self.provider_registry.read().await;

        let explicit_provider = if let Some(id) = explicit_model {
            Some(
                reg.get(id)
                    .ok_or_else(|| Error::message(format!("unknown model: {id}")))?,
            )
        } else {
            None
        };

        let matches_preset_primary = preset.is_some_and(|p| {
            let Some(ref explicit_p) = explicit_provider else {
                return true;
            };
            let explicit_key = Self::provider_identity_key(explicit_p.as_ref());
            let preset_key = match p.model.as_deref() {
                Some(preset_model_id) => reg
                    .get(preset_model_id)
                    .map(|preset_p| Self::provider_identity_key(preset_p.as_ref())),
                None => Some(Self::provider_identity_key(self.default_provider.as_ref())),
            };
            preset_key.as_ref() == Some(&explicit_key)
        });

        let use_preset_fallbacks =
            matches_preset_primary && preset.is_some_and(|p| !p.fallback_models.is_empty());

        // When a preset pins `model` without setting `fallback_models`, keep
        // the pin exact instead of silently failing over to unrelated global
        // providers (e.g. a local Ollama preset leaking to a cloud provider).
        let preset_model_pinned_without_fallbacks = matches_preset_primary
            && preset.is_some_and(|p| p.model.is_some() && p.fallback_models.is_empty());

        let resolve_model_list = |models: &[String], source: &str| -> Vec<Arc<dyn LlmProvider>> {
            let mut resolved = Vec::with_capacity(models.len());
            for fallback_id in models {
                if let Some(provider) = reg.get(fallback_id) {
                    resolved.push(provider);
                } else {
                    tracing::warn!(
                        preset = ?preset_name,
                        source,
                        fallback_model = %fallback_id,
                        "fallback model not found in provider registry; skipping"
                    );
                }
            }
            resolved
        };

        let (primary, raw_fallbacks) = if use_preset_fallbacks {
            let preset_fallback_ids = preset
                .map(|p| p.fallback_models.as_slice())
                .unwrap_or_default();
            let resolved_fallbacks = resolve_model_list(preset_fallback_ids, "preset");

            let primary = if let Some(base_provider) = explicit_provider {
                Self::maybe_apply_reasoning_effort(base_provider, preset)
            } else if let Some(ref id) = model_id {
                if let Some(base_provider) = reg.get(id) {
                    Self::maybe_apply_reasoning_effort(base_provider, preset)
                } else if !resolved_fallbacks.is_empty() {
                    tracing::warn!(
                        preset = ?preset_name,
                        model = %id,
                        "preset primary model not found in provider registry; falling back to preset fallback_models"
                    );
                    let mut iter = resolved_fallbacks.into_iter();
                    let promoted = iter
                        .next()
                        .ok_or_else(|| Error::message(format!("unknown model: {id}")))?;
                    let remaining: Vec<Arc<dyn LlmProvider>> = iter.collect();
                    drop(reg);
                    return Ok(Self::build_provider_chain(
                        Self::maybe_apply_reasoning_effort(promoted, preset),
                        remaining,
                        preset,
                    ));
                } else {
                    return Err(Error::message(format!("unknown model: {id}")));
                }
            } else {
                let base = Arc::clone(&self.default_provider);
                Self::maybe_apply_reasoning_effort(base, preset)
            };

            (primary, resolved_fallbacks)
        } else {
            let primary = if let Some(base_provider) = explicit_provider {
                Self::maybe_apply_reasoning_effort(base_provider, preset)
            } else if let Some(ref id) = model_id {
                let base_provider = reg
                    .get(id)
                    .ok_or_else(|| Error::message(format!("unknown model: {id}")))?;
                Self::maybe_apply_reasoning_effort(base_provider, preset)
            } else {
                let base = Arc::clone(&self.default_provider);
                Self::maybe_apply_reasoning_effort(base, preset)
            };

            let fallbacks = if preset_model_pinned_without_fallbacks {
                tracing::debug!(
                    preset = ?preset_name,
                    model = %primary.id(),
                    "preset pins model without fallback_models; skipping global failover"
                );
                Vec::new()
            } else if let Some(ref failover) = self.failover_config {
                let explicit_override_pinned = explicit_model.is_some();
                if !failover.enabled || (failover.exact_model && explicit_override_pinned) {
                    Vec::new()
                } else if failover.fallback_models.is_empty() {
                    reg.fallback_providers_for(primary.id(), primary.name())
                } else {
                    resolve_model_list(&failover.fallback_models, "global")
                }
            } else {
                Vec::new()
            };

            (primary, fallbacks)
        };

        drop(reg);

        Ok(Self::build_provider_chain(primary, raw_fallbacks, preset))
    }

    fn build_provider_chain(
        primary: Arc<dyn LlmProvider>,
        raw_fallbacks: Vec<Arc<dyn LlmProvider>>,
        preset: Option<&AgentPreset>,
    ) -> ResolvedProvider {
        if raw_fallbacks.is_empty() {
            return ResolvedProvider::single(primary);
        }

        let mut seen = HashSet::new();
        seen.insert(Self::provider_identity_key(primary.as_ref()));

        let mut chain = Vec::with_capacity(1 + raw_fallbacks.len());
        chain.push(Arc::clone(&primary));
        for fallback in raw_fallbacks {
            let key = Self::provider_identity_key(fallback.as_ref());
            if seen.insert(key) {
                chain.push(Self::maybe_apply_reasoning_effort(fallback, preset));
            }
        }

        if chain.len() == 1 {
            ResolvedProvider::single(primary)
        } else {
            ResolvedProvider::chained(Arc::new(ProviderChain::new(chain)))
        }
    }
}

fn default_spawn_task_store() -> Arc<SpawnTaskStore> {
    static STORE: OnceLock<Arc<SpawnTaskStore>> = OnceLock::new();
    Arc::clone(STORE.get_or_init(|| Arc::new(SpawnTaskStore::default())))
}

/// Resolve the memory directory for a preset based on its scope.
fn resolve_memory_dir(
    preset_name: &str,
    scope: &moltis_config::schema::MemoryScope,
) -> std::path::PathBuf {
    use moltis_config::schema::MemoryScope;
    match scope {
        MemoryScope::User => {
            let data_dir = moltis_config::data_dir();
            data_dir.join("agent-memory").join(preset_name)
        },
        MemoryScope::Project => std::path::PathBuf::from(".moltis")
            .join("agent-memory")
            .join(preset_name),
        MemoryScope::Local => std::path::PathBuf::from(".moltis")
            .join("agent-memory-local")
            .join(preset_name),
    }
}

/// Load the first N lines of MEMORY.md from the agent's memory directory.
/// Returns `None` if the file doesn't exist or is empty.
fn load_memory_context(
    preset_name: &str,
    config: &moltis_config::schema::PresetMemoryConfig,
) -> Option<String> {
    let dir = resolve_memory_dir(preset_name, &config.scope);
    load_memory_from_dir(&dir, config.max_lines)
}

/// Load memory content from a specific directory.
fn load_memory_from_dir(dir: &std::path::Path, max_lines: usize) -> Option<String> {
    let memory_path = dir.join("MEMORY.md");

    // Create directory if missing so agents can write to it later.
    let _ = std::fs::create_dir_all(dir);

    let content = std::fs::read_to_string(&memory_path).ok()?;
    if content.trim().is_empty() {
        return None;
    }

    let lines: Vec<&str> = content.lines().take(max_lines).collect();
    Some(lines.join("\n"))
}

/// Build the system prompt for a sub-agent, incorporating preset customizations.
fn build_sub_agent_prompt(
    task: &str,
    context: &str,
    preset: Option<&AgentPreset>,
    preset_name: Option<&str>,
) -> String {
    let mut prompt = String::new();

    // Add preset identity if available.
    if let Some(p) = preset {
        if let Some(ref name) = p.identity.name {
            prompt.push_str(&format!("You are {name}"));
            if let Some(ref emoji) = p.identity.emoji {
                prompt.push_str(&format!(" ({emoji})"));
            }
            prompt.push_str(". ");
        }
        if let Some(ref theme) = p.identity.theme {
            prompt.push_str(&format!("Your style is {theme}. "));
        }
    }

    // Add base instruction.
    if prompt.is_empty() {
        prompt.push_str("You are a sub-agent spawned to handle a specific task. ");
    }
    prompt.push_str("Complete the task thoroughly and return a clear result.\n\n");
    prompt.push_str(&format!(
        "Managed Files: use $MOLTIS_FILES_DIR when it is set (host: {}; supported container sandboxes: {}).\n\n",
        moltis_config::managed_files_dir().display(),
        crate::sandbox::SANDBOX_FILES_DIR,
    ));

    // Inject persistent memory if configured.
    if let Some(p) = preset
        && let Some(ref mem_config) = p.memory
        && let Some(name) = preset_name
        && let Some(memory_content) = load_memory_context(name, mem_config)
    {
        prompt.push_str("# Agent Memory\n\n");
        prompt.push_str(&memory_content);
        prompt.push_str("\n\n");
    }

    // Add task.
    prompt.push_str(&format!("Task: {task}"));

    // Add context if provided.
    if !context.is_empty() {
        prompt.push_str(&format!("\n\nContext: {context}"));
    }

    // Add preset system prompt suffix.
    if let Some(extra) = preset
        .and_then(|p| p.system_prompt_suffix.as_ref())
        .map(|s| s.trim())
        .filter(|v| !v.is_empty())
    {
        prompt.push_str("\n\n");
        prompt.push_str(extra);
    }

    prompt
}

#[async_trait]
impl AgentTool for SpawnAgentTool {
    fn name(&self) -> &str {
        "spawn_agent"
    }

    fn description(&self) -> &str {
        "Spawn a sub-agent to handle a complex, multi-step task autonomously. \
         The sub-agent runs its own agent loop with access to tools and returns \
         the result when done. Use this to delegate tasks that require multiple \
         tool calls or independent reasoning. Supports optional tool policy controls."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "task": {
                    "type": "string",
                    "description": "The task to delegate to the sub-agent"
                },
                "context": {
                    "type": "string",
                    "description": "Additional context for the sub-agent (optional)"
                },
                "preset": {
                    "type": "string",
                    "description": "Agent preset name (e.g. 'researcher', 'coder'). Presets define model, tool policies, and behavior."
                },
                "model": {
                    "type": "string",
                    "description": "Model ID to use (e.g. a cheaper model). If not specified, uses preset model or parent's model."
                },
                "allow_tools": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional whitelist of tool names for the sub-agent. spawn_agent is always excluded unless delegate_only is true."
                },
                "deny_tools": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional blacklist of tool names for the sub-agent."
                },
                "delegate_only": {
                    "type": "boolean",
                    "description": "If true, sub-agent is restricted to delegation/session/task tools."
                },
                "nonblocking": {
                    "type": "boolean",
                    "description": "If true, return immediately with a task_id and let the sub-agent continue in the background. Use spawn_status and spawn_result to inspect it."
                },
                "active_tools": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional non-empty per-turn whitelist of tool names visible to the sub-agent. Omit or pass empty to keep preset/default tools; use tool_choice {type:'none'} to disable all tools. Overrides preset tool_controls.active_tools when non-empty."
                },
                "tool_choice": {
                    "type": "object",
                    "description": "Optional provider tool choice for the sub-agent turn, e.g. {type:'tool', name:'classify_destination'}. Overrides preset tool_controls.tool_choice.",
                    "properties": {
                        "type": { "type": "string", "enum": ["auto", "any", "none", "tool"] },
                        "name": { "type": "string" }
                    },
                    "required": ["type"]
                }
            },
            "required": ["task"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        let task = str_param(&params, "task")
            .ok_or_else(|| Error::message("missing required parameter: task"))?;
        let context = str_param(&params, "context").unwrap_or("");
        let (preset_name, preset) = self.resolve_preset(&params).await?;
        let config = moltis_config::discover_and_load();
        let runtime_limits =
            AgentRuntimeLimits::resolve_for_spawned_agent(&config.tools, preset.as_ref());
        let explicit_model = str_param(&params, "model").map(String::from);

        let explicit_allow_tools = string_array_param(&params, "allow_tools")?;
        let allow_tools = if explicit_allow_tools.is_empty() {
            preset
                .as_ref()
                .map(|p| p.tools.allow.clone())
                .unwrap_or_default()
        } else {
            explicit_allow_tools
        };

        let explicit_deny_tools = string_array_param(&params, "deny_tools")?;
        let deny_tools = if explicit_deny_tools.is_empty() {
            preset
                .as_ref()
                .map(|p| p.tools.deny.clone())
                .unwrap_or_default()
        } else {
            explicit_deny_tools
        };

        let delegate_only = bool_param(
            &params,
            "delegate_only",
            preset.as_ref().map(|p| p.delegate_only).unwrap_or(false),
        );
        let nonblocking = bool_param(&params, "nonblocking", false);
        let mut tool_controls = preset
            .as_ref()
            .map(|p| p.tool_controls.clone())
            .unwrap_or_default();
        if let Some(raw_active_tools) = params.get("active_tools")
            && !raw_active_tools.is_null()
        {
            let explicit_active_tools = string_array_param(&params, "active_tools")?;
            if explicit_active_tools.is_empty() {
                tracing::warn!(
                    preset = ?preset_name,
                    "ignoring empty active_tools array in spawn_agent call; keeping preset/default tools"
                );
            } else {
                tool_controls.active_tools = Some(explicit_active_tools);
            }
        }
        if let Some(value) = params.get("tool_choice")
            && !value.is_null()
        {
            tool_controls.tool_choice = Some(
                serde_json::from_value(value.clone())
                    .map_err(|e| Error::message(format!("invalid tool_choice parameter: {e}")))?,
            );
        }

        // Check nesting depth.
        let depth = u64_param(&params, SPAWN_DEPTH_KEY, 0);
        if depth >= MAX_SPAWN_DEPTH {
            return Err(Error::message(format!(
                "maximum sub-agent nesting depth ({MAX_SPAWN_DEPTH}) exceeded"
            ))
            .into());
        }

        // Resolve provider (with preset/global failover chain and reasoning_effort).
        let resolved_provider = self
            .resolve_provider(
                explicit_model.as_deref(),
                preset.as_ref(),
                preset_name.as_deref(),
            )
            .await?;

        // Capture initial (primary) model ID for SubAgentStart and running task metadata.
        let model_id = resolved_provider.primary_model_id();

        info!(
            task = %task,
            depth = depth,
            model = %model_id,
            preset = ?preset_name,
            timeout_secs = runtime_limits.timeout_secs,
            timeout_source = runtime_limits.timeout_source.as_str(),
            max_iterations = runtime_limits.max_iterations,
            max_iterations_source = runtime_limits.max_iterations_source.as_str(),
            "spawning sub-agent"
        );

        self.emit(RunnerEvent::SubAgentStart {
            task: task.to_string(),
            model: model_id.clone(),
            depth,
        });

        // Build filtered tool registry from policy knobs, refreshing MCP tools
        // from the live shared registry so servers started after this tool was
        // constructed are available to the sub-agent. A sub-agent must never
        // regain MCP tools that the parent turn's session/policy filters had
        // removed, so intersect with the parent's allowed MCP set when the
        // runner supplied one.
        let parent_allowed_mcp = parse_parent_allowed_mcp(&params)?;
        let source_tools = self.live_tool_source(parent_allowed_mcp.as_ref()).await;
        let preset_mcp = preset
            .as_ref()
            .map(|p| p.mcp.clone())
            .unwrap_or(PresetMcpPolicy::All);
        let mut sub_tools = self.build_sub_tools_from(
            &source_tools,
            &allow_tools,
            &deny_tools,
            delegate_only,
            &preset_mcp,
        );

        // Apply session access policy if the preset configures one.
        if let Some(ref p) = preset
            && let Some(ref session_config) = p.sessions
            && let Some(ref deps) = self.session_deps
        {
            let policy = SessionAccessPolicy::from(session_config);
            sub_tools.replace(Box::new(
                SessionsListTool::new(Arc::clone(&deps.session_metadata))
                    .with_policy(policy.clone()),
            ));
            sub_tools.replace(Box::new(
                SessionsHistoryTool::new(
                    Arc::clone(&deps.session_store),
                    Arc::clone(&deps.session_metadata),
                )
                .with_policy(policy.clone()),
            ));
            sub_tools.replace(Box::new(
                SessionsSearchTool::new(
                    Arc::clone(&deps.session_store),
                    Arc::clone(&deps.session_metadata),
                )
                .with_policy(policy.clone()),
            ));
            sub_tools.replace(Box::new(
                SessionsSendTool::new(
                    Arc::clone(&deps.session_metadata),
                    Arc::clone(&deps.send_to_session),
                )
                .with_policy(policy),
            ));
        }

        // Build system prompt with identity injection and memory.
        let system_prompt =
            build_sub_agent_prompt(task, context, preset.as_ref(), preset_name.as_deref());

        // Build tool context with incremented depth and propagated session key.
        let session_key = params
            .get("_session_key")
            .and_then(serde_json::Value::as_str)
            .map(String::from);
        let mut tool_context = serde_json::json!({
            SPAWN_DEPTH_KEY: depth + 1,
        });
        if let Some(ref key) = session_key {
            tool_context["_session_key"] = serde_json::Value::String(key.clone());
        }
        if let Some(active_tools) = tool_controls.active_tools {
            tool_context["active_tools"] = serde_json::json!(active_tools);
        }
        if let Some(tool_choice) = tool_controls.tool_choice {
            tool_context["tool_choice"] = serde_json::to_value(tool_choice)?;
        }
        // Propagate the MCP ceiling a nested spawn must respect: whatever the
        // parent allowed, narrowed by this child's preset MCP policy. Do not
        // derive it from `sub_tools`, because a `delegate_only` child holds no
        // MCP tools itself yet its nested spawn (non-delegate_only) may still
        // use the parent's allowed MCP servers.
        let propagated_allowed_mcp =
            narrow_allowed_mcp(parent_allowed_mcp.as_ref(), &source_tools, &preset_mcp);
        tool_context[ALLOWED_MCP_TOOLS_KEY] = serde_json::json!(propagated_allowed_mcp);

        if nonblocking {
            #[cfg(feature = "metrics")]
            {
                use moltis_metrics::{counter, gauge, labels, spawn as spawn_metrics};
                counter!(spawn_metrics::SPAWNED_TOTAL, labels::MODE => "nonblocking").increment(1);
                gauge!(spawn_metrics::TASKS_IN_FLIGHT).increment(1.0);
            }

            let (abort_handle, abort_registration) = futures::future::AbortHandle::new_pair();
            let task_entry = self
                .task_store
                .insert_running(
                    task.to_string(),
                    session_key,
                    model_id.clone(),
                    preset_name.clone(),
                    abort_handle,
                )
                .await;
            let task_id = task_entry.id.clone();
            let store = Arc::clone(&self.task_store);
            let on_event = self.on_event.clone();
            let task_for_run = task.to_string();
            let model_for_run = model_id.clone();
            let preset_for_log = preset_name.clone();
            tokio::spawn(async move {
                let result = Abortable::new(
                    std::panic::AssertUnwindSafe(run_spawned_agent(
                        Arc::clone(&resolved_provider.provider),
                        sub_tools,
                        system_prompt,
                        task_for_run.clone(),
                        tool_context,
                        runtime_limits,
                    ))
                    .catch_unwind(),
                    abort_registration,
                )
                .await;

                let result = match result {
                    Ok(result) => result,
                    Err(_aborted) => {
                        store
                            .complete(&task_id, SpawnTaskUpdate {
                                text: None,
                                model: None,
                                iterations: 0,
                                tool_calls_made: 0,
                                error: Some("cancelled by caller".to_string()),
                            })
                            .await;

                        #[cfg(feature = "metrics")]
                        {
                            use moltis_metrics::{counter, gauge, labels, spawn as spawn_metrics};
                            counter!(
                                spawn_metrics::COMPLETED_TOTAL,
                                labels::STATUS => "cancelled"
                            )
                            .increment(1);
                            gauge!(spawn_metrics::TASKS_IN_FLIGHT).decrement(1.0);
                        }

                        if let Some(cb) = on_event {
                            cb(RunnerEvent::SubAgentEnd {
                                task: task_for_run,
                                model: model_for_run,
                                depth,
                                iterations: 0,
                                tool_calls_made: 0,
                            });
                        }
                        return;
                    },
                };

                let completed_model = if matches!(result, Ok(Ok(_))) {
                    resolved_provider.active_model_id()
                } else {
                    model_for_run
                };

                let (update, iterations, tool_calls_made) = match result {
                    Ok(Ok(result)) => {
                        let iterations = result.iterations;
                        let tool_calls_made = result.tool_calls_made;
                        (
                            SpawnTaskUpdate {
                                text: Some(result.text),
                                model: Some(completed_model.clone()),
                                iterations,
                                tool_calls_made,
                                error: None,
                            },
                            iterations,
                            tool_calls_made,
                        )
                    },
                    Ok(Err(err)) => (
                        SpawnTaskUpdate {
                            text: None,
                            model: None,
                            iterations: 0,
                            tool_calls_made: 0,
                            error: Some(err.to_string()),
                        },
                        0,
                        0,
                    ),
                    Err(_panic) => {
                        tracing::error!(
                            task_id = %task_id,
                            task = %task_for_run,
                            "nonblocking sub-agent panicked"
                        );
                        (
                            SpawnTaskUpdate {
                                text: None,
                                model: None,
                                iterations: 0,
                                tool_calls_made: 0,
                                error: Some("sub-agent panicked".to_string()),
                            },
                            0,
                            0,
                        )
                    },
                };

                let status_label = if update.error.is_some() {
                    "failed"
                } else {
                    "completed"
                };

                store.complete(&task_id, update).await;

                info!(
                    task_id = %task_id,
                    task = %task_for_run,
                    model = %completed_model,
                    depth = depth,
                    iterations = iterations,
                    tool_calls = tool_calls_made,
                    preset = ?preset_for_log,
                    status = status_label,
                    "nonblocking sub-agent finished"
                );

                #[cfg(feature = "metrics")]
                {
                    use moltis_metrics::{counter, gauge, labels, spawn as spawn_metrics};
                    counter!(
                        spawn_metrics::COMPLETED_TOTAL,
                        labels::STATUS => status_label.to_string()
                    )
                    .increment(1);
                    gauge!(spawn_metrics::TASKS_IN_FLIGHT).decrement(1.0);
                }

                if let Some(cb) = on_event {
                    cb(RunnerEvent::SubAgentEnd {
                        task: task_for_run,
                        model: completed_model,
                        depth,
                        iterations,
                        tool_calls_made,
                    });
                }
            });

            return Ok(serde_json::json!({
                "task_id": task_entry.id,
                "status": "running",
                "started_at": task_entry.started_at,
                "model": model_id,
                "preset": preset_name,
            }));
        }

        #[cfg(feature = "metrics")]
        {
            use moltis_metrics::{counter, labels, spawn as spawn_metrics};
            counter!(spawn_metrics::SPAWNED_TOTAL, labels::MODE => "blocking").increment(1);
        }

        let result = run_spawned_agent(
            Arc::clone(&resolved_provider.provider),
            sub_tools,
            system_prompt,
            task.to_string(),
            tool_context,
            runtime_limits,
        )
        .await;

        let completed_model = if result.is_ok() {
            resolved_provider.active_model_id()
        } else {
            model_id
        };

        // Emit SubAgentEnd regardless of success/failure.
        let (iterations, tool_calls_made) = match &result {
            Ok(r) => (r.iterations, r.tool_calls_made),
            Err(_) => (0, 0),
        };
        self.emit(RunnerEvent::SubAgentEnd {
            task: task.to_string(),
            model: completed_model.clone(),
            depth,
            iterations,
            tool_calls_made,
        });

        #[cfg(feature = "metrics")]
        {
            use moltis_metrics::{counter, labels, spawn as spawn_metrics};
            let status = if result.is_ok() {
                "completed"
            } else {
                "failed"
            };
            counter!(
                spawn_metrics::COMPLETED_TOTAL,
                labels::STATUS => status.to_string()
            )
            .increment(1);
        }

        let result = result?;

        info!(
            task = %task,
            model = %completed_model,
            depth = depth,
            iterations = result.iterations,
            tool_calls = result.tool_calls_made,
            preset = ?preset_name,
            "sub-agent completed"
        );

        Ok(serde_json::json!({
            "text": result.text,
            "iterations": result.iterations,
            "tool_calls_made": result.tool_calls_made,
            "model": completed_model,
            "preset": preset_name,
        }))
    }
}

#[tracing::instrument(skip(provider, sub_tools, system_prompt, tool_context, runtime_limits), fields(task_len = task.len()))]
async fn run_spawned_agent(
    provider: Arc<dyn LlmProvider>,
    sub_tools: ToolRegistry,
    system_prompt: String,
    task: String,
    tool_context: serde_json::Value,
    runtime_limits: AgentRuntimeLimits,
) -> Result<moltis_agents::runner::AgentRunResult, AgentRunError> {
    let user_content = moltis_agents::UserContent::text(&task);
    let agent_future = run_agent_loop_with_context_and_limits(
        provider,
        &sub_tools,
        &system_prompt,
        &user_content,
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits {
            max_iterations: Some(runtime_limits.max_iterations),
        },
    );

    if runtime_limits.timeout_secs > 0 {
        let timeout_secs = runtime_limits.timeout_secs;
        let duration = std::time::Duration::from_secs(timeout_secs);
        match tokio::time::timeout(duration, agent_future).await {
            Ok(r) => r,
            Err(_) => Err(AgentRunError::Other(anyhow::anyhow!(
                "sub-agent timed out after {timeout_secs}s"
            ))),
        }
    } else {
        agent_future.await
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "spawn_agent_tests.rs"]
mod spawn_agent_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "spawn_agent_failover_tests.rs"]
mod spawn_agent_failover_tests;

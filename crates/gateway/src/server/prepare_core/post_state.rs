use {
    super::feedback::install_feedback,
    anyhow::Context as _,
    secrecy::Secret,
    std::{
        path::PathBuf,
        sync::{Arc, atomic::Ordering},
    },
    tracing::{debug, info, warn},
};
mod credential_env;
mod webauthn;
mod webhook_security;

use credential_env::{
    CredentialEnvVarProvider, ensure_sandbox_api_key, gateway_credentials_allowed,
};

use {
    moltis_providers::{PendingDiscoveries, ProviderRegistry},
    moltis_sessions::{
        metadata::SqliteSessionMetadata, session_events::SessionEventBus, store::SessionStore,
    },
};

use crate::{
    approval::GatewayApprovalBroadcaster,
    auth,
    broadcast::{BroadcastOpts, broadcast},
    chat::{LiveChatService, LiveModelService},
    external_agents::{
        ExternalAgentChatService, ExternalAgentSessionService, GatewayExternalAgentService,
    },
    methods::MethodRegistry,
    provider_setup::LiveProviderSetupService,
    services::GatewayServices,
    state::{DiscoveredHookInfo, GatewayState},
};

#[cfg(feature = "tailscale")]
use crate::tailscale::{TailscaleMode, validate_tailscale_config};

use crate::server::{
    helpers::{StartupMemProbe, env_flag_enabled, restore_saved_local_llm_models},
    prepared::PreparedGatewayCore,
    startup::deferred_openclaw_status,
};

use webauthn::build_webauthn_registry;

#[cfg(feature = "wasm")]
use crate::server::helpers::env_value_with_overrides;

#[cfg(feature = "fs-tools")]
use crate::server::helpers::fs_tools_host_warning_message;

#[cfg(feature = "file-watcher")]
use crate::server::helpers::start_skill_hot_reload_watcher;

pub(super) struct PostStateInputs {
    pub profile: crate::server::CoreStartupProfile,
    pub bind: String,
    pub port: u16,
    pub config: moltis_config::MoltisConfig,
    pub log_buffer: Option<crate::logs::LogBuffer>,
    pub data_dir: PathBuf,
    pub resolved_auth: auth::ResolvedAuth,
    pub deploy_platform: Option<String>,
    pub session_event_bus: SessionEventBus,
    pub services: GatewayServices,
    pub registry: Arc<tokio::sync::RwLock<ProviderRegistry>>,
    pub effective_providers: moltis_config::schema::ProvidersConfig,
    pub config_env_overrides: std::collections::HashMap<String, String>,
    pub runtime_env_overrides: std::collections::HashMap<String, String>,
    pub provider_summary: String,
    pub mcp_configured_count: usize,
    pub startup_discovery_pending: PendingDiscoveries,
    pub model_store: Arc<tokio::sync::RwLock<crate::chat::DisabledModelsStore>>,
    pub live_model_service: Arc<LiveModelService>,
    pub provider_setup_service: Arc<LiveProviderSetupService>,
    pub live_mcp: Arc<crate::mcp_service::LiveMcpService>,
    pub memory_manager: Option<moltis_memory::runtime::DynMemoryRuntime>,
    pub code_index: Arc<moltis_code_index::CodeIndex>,
    #[cfg(any(feature = "qmd", feature = "code-index-builtin"))]
    pub project_store: Arc<dyn moltis_projects::ProjectStore>,
    pub credential_store: Arc<auth::CredentialStore>,
    pub db_pool: sqlx::SqlitePool,
    pub session_store: Arc<SessionStore>,
    pub session_metadata: Arc<SqliteSessionMetadata>,
    pub session_share_store: Arc<crate::share_store::ShareStore>,
    pub session_state_store: Arc<moltis_sessions::state_store::SessionStateStore>,
    pub agent_persona_store: Arc<crate::agent_persona::AgentPersonaStore>,
    pub sandbox_router: Arc<moltis_tools::sandbox::SandboxRouter>,
    pub cron_service: Arc<moltis_cron::service::CronService>,
    pub deferred_state: Arc<tokio::sync::OnceCell<Arc<GatewayState>>>,
    pub startup_mem_probe: StartupMemProbe,
    pub approval_manager: Arc<moltis_tools::approval::ApprovalManager>,
    pub hook_registry: Option<Arc<moltis_common::hooks::HookRegistry>>,
    pub discovered_hooks_info: Vec<DiscoveredHookInfo>,
    pub persisted_disabled: std::collections::HashSet<String>,
    pub agents_config: Arc<tokio::sync::RwLock<moltis_config::AgentsConfig>>,
    #[cfg(feature = "msteams")]
    pub msteams_webhook_plugin: Arc<tokio::sync::RwLock<moltis_msteams::MsTeamsPlugin>>,
    #[cfg(feature = "slack")]
    pub slack_webhook_plugin: Arc<tokio::sync::RwLock<moltis_slack::SlackPlugin>>,
    #[cfg(feature = "telephony")]
    pub telephony_webhook_plugin: Arc<tokio::sync::RwLock<moltis_telephony::TelephonyPlugin>>,
    #[cfg(feature = "local-llm")]
    pub local_llm_service: Option<Arc<crate::local_llm_setup::LiveLocalLlmService>>,
    #[cfg(feature = "vault")]
    pub vault: Option<Arc<moltis_vault::Vault>>,
    #[cfg(feature = "trusted-network")]
    pub audit_buffer: Option<crate::network_audit::NetworkAuditBuffer>,
    #[cfg(feature = "trusted-network")]
    pub proxy_shutdown_tx: Option<tokio::sync::watch::Sender<bool>>,
    #[cfg(feature = "tailscale")]
    pub tailscale_mode_override: Option<String>,
    #[cfg(feature = "tailscale")]
    pub tailscale_reset_on_exit_override: Option<bool>,
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(super) async fn complete_startup(
    inputs: PostStateInputs,
) -> anyhow::Result<PreparedGatewayCore> {
    let PostStateInputs {
        profile,
        bind,
        port,
        config,
        log_buffer,
        data_dir,
        resolved_auth,
        deploy_platform,
        session_event_bus,
        mut services,
        registry,
        effective_providers,
        config_env_overrides,
        runtime_env_overrides,
        provider_summary,
        mcp_configured_count,
        startup_discovery_pending,
        model_store,
        live_model_service,
        provider_setup_service,
        live_mcp,
        memory_manager,
        credential_store,
        db_pool,
        session_store,
        session_metadata,
        session_share_store: _session_share_store,
        session_state_store,
        agent_persona_store: _agent_persona_store,
        sandbox_router,
        cron_service,
        deferred_state,
        mut startup_mem_probe,
        approval_manager,
        hook_registry,
        discovered_hooks_info,
        persisted_disabled,
        agents_config,
        #[cfg(feature = "msteams")]
        msteams_webhook_plugin,
        #[cfg(feature = "slack")]
        slack_webhook_plugin,
        #[cfg(feature = "telephony")]
        telephony_webhook_plugin,
        #[cfg(feature = "local-llm")]
        local_llm_service,
        #[cfg(feature = "vault")]
        vault,
        #[cfg(feature = "trusted-network")]
        audit_buffer,
        #[cfg(feature = "trusted-network")]
        proxy_shutdown_tx,
        #[cfg(feature = "tailscale")]
        tailscale_mode_override,
        #[cfg(feature = "tailscale")]
        tailscale_reset_on_exit_override,
        code_index,
        #[cfg(any(feature = "qmd", feature = "code-index-builtin"))]
        project_store,
    } = inputs;

    let openclaw_startup_status = deferred_openclaw_status();

    let is_localhost =
        matches!(bind.as_str(), "127.0.0.1" | "::1" | "localhost") || bind.ends_with(".localhost");

    #[cfg(feature = "metrics")]
    let metrics_handle = {
        let metrics_config = moltis_metrics::MetricsRecorderConfig {
            enabled: config.metrics.enabled,
            prefix: None,
            global_labels: vec![
                ("service".to_string(), "moltis-gateway".to_string()),
                ("version".to_string(), moltis_config::VERSION.to_string()),
            ],
        };
        match moltis_metrics::init_metrics(metrics_config) {
            Ok(handle) => {
                if config.metrics.enabled {
                    info!("Metrics collection enabled");
                }
                Some(handle)
            },
            Err(e) => {
                warn!("Failed to initialize metrics: {e}");
                None
            },
        }
    };

    #[cfg(feature = "metrics")]
    let metrics_store: Option<Arc<dyn crate::state::MetricsStore>> = {
        let metrics_db_path = data_dir.join("metrics.db");
        match moltis_metrics::SqliteMetricsStore::new(&metrics_db_path).await {
            Ok(store) => {
                info!(
                    "Metrics history store initialized at {}",
                    metrics_db_path.display()
                );
                Some(Arc::new(store))
            },
            Err(e) => {
                warn!("Failed to initialize metrics store: {e}");
                None
            },
        }
    };

    let browser_for_lifecycle = Arc::clone(&services.browser);
    #[cfg(feature = "connectors")]
    let connector_manager = Arc::new(
        crate::connectors::ConnectorManager::open(
            &data_dir,
            config.server.db_pool_max_connections,
            #[cfg(feature = "vault")]
            vault.clone(),
        )
        .await
        .map_err(anyhow::Error::new)
        .context("failed to initialize connector manager")?,
    );
    #[cfg(feature = "connectors")]
    connector_manager
        .configure_planner(Arc::clone(&registry))
        .context("failed to initialize connector planner")?;
    #[cfg(feature = "connectors")]
    if let Some(channel_registry) = services.channel_registry.as_ref() {
        connector_manager
            .configure_channel_registry(Arc::clone(channel_registry))
            .context("failed to initialize connector channel registry")?;
    }
    let pairing_store = Arc::new(crate::pairing::PairingStore::new(db_pool.clone()));
    #[cfg(feature = "tls")]
    let tls_enabled_for_gateway = config.tls.enabled;
    #[cfg(not(feature = "tls"))]
    let tls_enabled_for_gateway = false;

    #[cfg(feature = "qmd")]
    let code_index_for_tools = Arc::clone(&code_index);

    #[cfg(feature = "code-index-builtin")]
    #[allow(unused_variables)]
    let code_index_for_tools_builtin = Arc::clone(&code_index);

    #[cfg(feature = "telephony")]
    {
        services.telephony_plugin = Some(Arc::clone(&telephony_webhook_plugin));
    }

    let external_agent_service = Arc::new(GatewayExternalAgentService::new(
        config.external_agents.clone(),
        Arc::clone(&session_metadata),
        Arc::clone(&approval_manager),
        data_dir.clone(),
    ));
    external_agent_service.spawn_change_broadcaster(&deferred_state);
    let session_service = Arc::clone(&services.session);
    services = services.with_session(Arc::new(ExternalAgentSessionService::new(
        session_service,
        Arc::clone(&external_agent_service),
    )));
    services = services.with_external_agent(external_agent_service.clone());

    let state = GatewayState::with_options(
        resolved_auth,
        services,
        config.clone(),
        Some(Arc::clone(&sandbox_router)),
        Some(Arc::clone(&credential_store)),
        Some(pairing_store),
        is_localhost,
        env_flag_enabled("MOLTIS_BEHIND_PROXY"),
        env_flag_enabled("MOLTIS_TRUST_DOCKER_LOOPBACK"),
        tls_enabled_for_gateway,
        hook_registry.clone(),
        memory_manager.clone(),
        code_index,
        port,
        config.server.ws_request_logs,
        deploy_platform.clone(),
        Some(session_event_bus),
        #[cfg(feature = "metrics")]
        metrics_handle,
        #[cfg(feature = "metrics")]
        metrics_store.clone(),
        #[cfg(feature = "vault")]
        vault.clone(),
    );

    #[cfg(feature = "connectors")]
    {
        state
            .connector_manager
            .set(Arc::clone(&connector_manager))
            .map_err(|_| anyhow::anyhow!("connector manager was initialized more than once"))?;
        #[cfg(feature = "vault")]
        connector_manager
            .migrate_plaintext_credentials()
            .await
            .map_err(anyhow::Error::new)
            .context("failed to migrate connector credentials into the vault")?;
        match connector_manager
            .reconcile_configured_caldav_accounts(&config.caldav)
            .await
        {
            Ok(report) => {
                info!(
                    created = report.created,
                    adopted = report.adopted,
                    updated = report.updated,
                    unchanged = report.unchanged,
                    disabled = report.disabled,
                    deferred = report.deferred,
                    invalid = report.invalid,
                    ambiguous = report.ambiguous,
                    "reconciled configured CalDAV accounts into connectors"
                );
            },
            Err(error) => {
                warn!(?error, "configured CalDAV connector reconciliation failed");
            },
        }
        connector_manager.start_projection_maintenance().await;
        if !profile.is_headless() {
            connector_manager.start_scheduler().await;
        }
    }

    // ── Agent instrumentation ─────────────────────────────────────────────
    // Applied on the state's own instance so RPC and lifecycle callers observe
    // the same backends that were installed here. Runs before any agent can be
    // invoked, so the first turn is traced.
    {
        let status = state
            .instrumentation
            .apply(&state.config.instrumentation, &state.version);
        if status.active {
            tracing::info!(backends = ?status.backends, "agent instrumentation enabled");
        }
        for skipped in &status.skipped {
            tracing::warn!(
                backend = %skipped.name,
                reason = %skipped.reason,
                "instrumentation backend could not start"
            );
        }
    }

    install_feedback(&state, &db_pool);

    if !profile.is_headless() {
        let (webhook_tx, webhook_rx) = tokio::sync::mpsc::channel::<i64>(256);
        let webhook_store: Arc<dyn moltis_webhooks::store::WebhookStore> = {
            let inner: Arc<dyn moltis_webhooks::store::WebhookStore> = Arc::new(
                moltis_webhooks::store::SqliteWebhookStore::with_pool(db_pool.clone()),
            );
            #[cfg(feature = "vault")]
            {
                Arc::new(crate::webhooks::VaultWebhookStore::new(
                    Arc::clone(&inner),
                    vault.clone(),
                ))
            }
            #[cfg(not(feature = "vault"))]
            {
                inner
            }
        };
        let _ = state.webhook_store.set(Arc::clone(&webhook_store));
        let _ = state.webhook_worker_tx.set(webhook_tx);

        let worker_store = Arc::clone(&webhook_store);
        let worker_state_ref = Arc::clone(&state);
        let worker = moltis_webhooks::worker::WebhookWorker::new(
            webhook_rx,
            worker_store,
            Arc::new(move |req: moltis_webhooks::worker::ExecuteRequest| {
                let chat_state = Arc::clone(&worker_state_ref);
                Box::pin(async move {
                    let chat = chat_state.chat();
                    let mut params = serde_json::json!({
                        "text": req.message,
                        "_session_key": req.session_key,
                        "_private_context": false,
                        "_tool_audience": "public",
                    });
                    if let Some(ref model) = req.model {
                        params["model"] = serde_json::Value::String(model.clone());
                    }
                    if let Some(ref agent_id) = req.agent_id {
                        params["agent_id"] = serde_json::Value::String(agent_id.clone());
                    }
                    params["_tool_policy"] =
                        webhook_security::request_tool_policy(req.tool_policy.as_ref())?;
                    let result = chat
                        .send_sync(params)
                        .await
                        .map_err(|e| anyhow::anyhow!("{e}"))?;
                    let input_tokens = result.get("inputTokens").and_then(|v| v.as_i64());
                    let output_tokens = result.get("outputTokens").and_then(|v| v.as_i64());
                    let output = result
                        .get("text")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    Ok(moltis_webhooks::worker::ProcessResult {
                        output,
                        input_tokens,
                        output_tokens,
                        session_key: req.session_key,
                    })
                })
            }),
        );
        tokio::spawn(worker.run());
    }

    let _ = deferred_state.set(Arc::clone(&state));

    #[cfg(feature = "local-llm")]
    if let Some(svc) = &local_llm_service {
        svc.set_state(Arc::clone(&state));

        // Register existing local models with the lifecycle manager and start idle checker.
        let global_timeout = config
            .providers
            .get("local")
            .or_else(|| config.providers.get("local-llm"))
            .and_then(|e| e.idle_timeout_secs);
        svc.populate_lifecycle(global_timeout).await;
        if !profile.is_headless() {
            svc.lifecycle().spawn_idle_checker();
        }
    }

    provider_setup_service.set_broadcaster(Arc::new(crate::provider_setup::GatewayBroadcaster {
        state: Arc::clone(&state),
    }));
    live_model_service.set_state(crate::chat::GatewayChatRuntime::from_state(Arc::clone(
        &state,
    )));

    match credential_store.ssh_target_count().await {
        Ok(count) => state.ssh_target_count.store(count, Ordering::Relaxed),
        Err(error) => warn!(%error, "failed to load ssh target count"),
    }

    {
        let mut inner = state.inner.write().await;
        inner.discovered_hooks = discovered_hooks_info;
        inner.disabled_hooks = persisted_disabled;
        inner.shiki_cdn_url = config.server.shiki_cdn_url.clone();
        #[cfg(feature = "metrics")]
        {
            inner.metrics_history =
                crate::state::MetricsHistory::new(config.metrics.history_points);
        }
    }

    let setup_code_display = auth::ensure_startup_setup_code(
        &state,
        &credential_store,
        std::env::var("MOLTIS_E2E_SETUP_CODE").ok(),
    )
    .await;

    #[cfg(feature = "tailscale")]
    let tailscale_mode: TailscaleMode = {
        let mode_str = tailscale_mode_override.unwrap_or_else(|| config.tailscale.mode.clone());
        mode_str.parse().unwrap_or(TailscaleMode::Off)
    };
    #[cfg(feature = "tailscale")]
    let tailscale_reset_on_exit =
        tailscale_reset_on_exit_override.unwrap_or(config.tailscale.reset_on_exit);

    #[cfg(feature = "tailscale")]
    if tailscale_mode != TailscaleMode::Off {
        validate_tailscale_config(tailscale_mode, &bind, credential_store.is_setup_complete())?;
    }

    let webauthn_registry = build_webauthn_registry(&config, port).await?;

    if startup_discovery_pending.is_empty() {
        debug!("startup model discovery skipped, no pending provider discoveries");
    } else {
        let registry_for_startup_discovery = Arc::clone(&registry);
        let state_for_startup_discovery = Arc::clone(&state);
        let provider_config_for_startup_discovery = effective_providers.clone();
        let provider_config_for_registry_rebuild = provider_config_for_startup_discovery.clone();
        let global_cw_overrides = moltis_providers::extract_cw_overrides(&config.models);
        let env_overrides_for_startup_discovery = config_env_overrides.clone();
        #[cfg(feature = "local-llm")]
        let local_llm_svc_for_discovery = local_llm_service.clone();
        #[cfg(feature = "local-llm")]
        let global_timeout_for_discovery = config
            .providers
            .get("local")
            .or_else(|| config.providers.get("local-llm"))
            .and_then(|e| e.idle_timeout_secs);
        let discovery = async move {
            let startup_discovery_started = std::time::Instant::now();
            let prefetched = match tokio::task::spawn_blocking(move || {
                ProviderRegistry::collect_discoveries(startup_discovery_pending)
            })
            .await
            {
                Ok(prefetched) => prefetched,
                Err(error) => {
                    warn!(
                        error = %error,
                        "startup background model discovery worker failed while collecting results"
                    );
                    return;
                },
            };

            let prefetched_models: usize = prefetched.values().map(Vec::len).sum();
            let mut new_registry = match tokio::task::spawn_blocking(move || {
                ProviderRegistry::from_config_with_prefetched(
                    &provider_config_for_registry_rebuild,
                    &env_overrides_for_startup_discovery,
                    &prefetched,
                    global_cw_overrides.clone(),
                )
            })
            .await
            {
                Ok(new_registry) => new_registry,
                Err(error) => {
                    warn!(
                        error = %error,
                        "startup background model discovery worker failed while rebuilding registry"
                    );
                    return;
                },
            };

            restore_saved_local_llm_models(
                &mut new_registry,
                &provider_config_for_startup_discovery,
            );
            let provider_summary = new_registry.provider_summary();
            let model_count = new_registry.list_models().len();
            {
                let mut reg = registry_for_startup_discovery.write().await;
                *reg = new_registry;
            }

            // Re-populate the lifecycle manager so it tracks the same
            // Arcs the rebuilt registry uses for inference.
            #[cfg(feature = "local-llm")]
            if let Some(svc) = &local_llm_svc_for_discovery {
                svc.lifecycle().clear().await;
                svc.populate_lifecycle(global_timeout_for_discovery).await;
            }

            info!(
                provider_summary = %provider_summary,
                models = model_count,
                prefetched_models,
                elapsed_ms = startup_discovery_started.elapsed().as_millis(),
                "startup background model discovery complete, provider registry updated"
            );

            broadcast(
                &state_for_startup_discovery,
                "models.updated",
                serde_json::json!({
                    "reason": "startup-discovery",
                    "models": model_count,
                    "providerSummary": provider_summary,
                }),
                BroadcastOpts::default(),
            )
            .await;
        };
        if profile.is_headless() {
            discovery.await;
        } else {
            tokio::spawn(discovery);
        }
    }

    {
        let mut inner = state.inner.write().await;
        let mut hb_cfg = config.heartbeat.clone();
        if hb_cfg.active_hours.validate().is_err() {
            hb_cfg.active_hours = moltis_config::schema::ActiveHoursConfig::default();
        }
        inner.heartbeat_config = hb_cfg;
        inner.channels_offered = config.channels.offered.clone();
    }
    #[cfg(feature = "graphql")]
    state.set_graphql_enabled(config.graphql.enabled);

    let live_chat = {
        let broadcaster: Arc<dyn moltis_tools::exec::ApprovalBroadcaster> =
            Arc::new(GatewayApprovalBroadcaster::new(Arc::clone(&state)));
        // Build gateway URL for sandbox-to-gateway communication.
        // Only inject when the sandbox network policy allows host access
        // (Trusted or Bypass). With NetworkPolicy::Blocked the container
        // has --network=none and host.docker.internal won't resolve.
        let sandbox_network_allows_host =
            gateway_credentials_allowed(profile, &sandbox_router.config().network);
        let sandbox_gateway_url = if sandbox_network_allows_host {
            let scheme = if tls_enabled_for_gateway {
                "https"
            } else {
                "http"
            };
            Some(format!("{scheme}://host.docker.internal:{port}"))
        } else {
            None
        };
        let sandbox_api_key = if sandbox_network_allows_host {
            ensure_sandbox_api_key(&credential_store).await
        } else {
            None
        };

        let env_provider: Arc<dyn moltis_tools::exec::EnvVarProvider> =
            Arc::new(CredentialEnvVarProvider {
                store: Arc::clone(&credential_store),
                gateway_url: sandbox_gateway_url,
                sandbox_api_key: sandbox_api_key.map(Secret::new),
            });
        let eq = cron_service.events_queue().clone();
        let cs = Arc::clone(&cron_service);
        let exec_cb: moltis_tools::exec::ExecCompletionFn = Arc::new(move |event| {
            let summary = format!("Command `{}` exited {}", event.command, event.exit_code);
            let eq = Arc::clone(&eq);
            let cs = Arc::clone(&cs);
            tokio::spawn(async move {
                eq.enqueue(summary, moltis_cron::WAKE_REASON_EXEC_EVENT.into())
                    .await;
                cs.wake(moltis_cron::WAKE_REASON_EXEC_EVENT).await;
            });
        });
        let mut exec_tool = moltis_tools::exec::ExecTool::default()
            .with_default_timeout(std::time::Duration::from_secs(
                config.tools.exec.default_timeout_secs,
            ))
            .with_max_output_bytes(config.tools.exec.max_output_bytes)
            .with_approval(Arc::clone(&approval_manager), Arc::clone(&broadcaster))
            .with_sandbox_router(Arc::clone(&sandbox_router))
            .with_env_provider(Arc::clone(&env_provider))
            .with_completion_callback(exec_cb);

        let fs_deny_policy = super::super::helpers::exec_fs_deny_policy_from_config(&config);
        if let Some(ref policy) = fs_deny_policy {
            exec_tool = exec_tool.with_fs_deny_policy(Arc::clone(policy));
        }

        {
            let provider = Arc::new(crate::node_exec::GatewayNodeExecProvider::new(
                Arc::clone(&state),
                Arc::clone(&state.node_count),
                Arc::clone(&state.ssh_target_count),
                config.tools.exec.ssh_target.clone(),
                config.tools.exec.max_output_bytes,
            ));
            let default_node = match config.tools.exec.host.as_str() {
                "node" => config.tools.exec.node.clone(),
                "ssh" => config.tools.exec.ssh_target.clone(),
                _ => None,
            };
            exec_tool = exec_tool.with_node_provider(provider, default_node);
        }

        let cron_tool = moltis_tools::cron_tool::CronTool::new(Arc::clone(&cron_service));

        let mut tool_registry = moltis_agents::tool_registry::ToolRegistry::new();
        let mut process_tool = moltis_tools::process::ProcessTool::new()
            .with_sandbox_router(Arc::clone(&sandbox_router))
            .with_approval(Arc::clone(&approval_manager), Arc::clone(&broadcaster));
        if let Some(policy) = fs_deny_policy {
            process_tool = process_tool.with_fs_deny_policy(policy);
        }

        let sandbox_packages_tool = moltis_tools::sandbox_packages::SandboxPackagesTool::new()
            .with_sandbox_router(Arc::clone(&sandbox_router));

        tool_registry.register(Box::new(exec_tool));
        tool_registry.register_public(Box::new(moltis_tools::calc::CalcTool::new()));
        #[cfg(feature = "fs-tools")]
        {
            use moltis_config::schema::FsBinaryPolicy;
            let fs_cfg = &config.tools.fs;
            let path_policy = match moltis_tools::fs::FsPathPolicy::new(
                &fs_cfg.allow_paths,
                &fs_cfg.deny_paths,
            ) {
                Ok(p) => {
                    if p.is_empty() {
                        None
                    } else {
                        Some(p)
                    }
                },
                Err(e) => {
                    warn!(error = %e, "invalid tools.fs path policy — fs tools will run without path allow/deny");
                    None
                },
            };
            let workspace_root = fs_cfg.workspace_root.as_ref().map(PathBuf::from);
            let binary_policy = match fs_cfg.binary_policy {
                FsBinaryPolicy::Reject => moltis_tools::fs::BinaryPolicy::Reject,
                FsBinaryPolicy::Base64 => moltis_tools::fs::BinaryPolicy::Base64,
            };
            let checkpoint_manager = if fs_cfg.checkpoint_before_mutation {
                Some(Arc::new(moltis_tools::checkpoints::CheckpointManager::new(
                    moltis_config::data_dir(),
                )))
            } else {
                None
            };
            let shared_fs_state = if fs_cfg.track_reads {
                Some(moltis_tools::fs::new_fs_state(
                    fs_cfg.must_read_before_write,
                ))
            } else {
                None
            };
            let ctx = moltis_tools::fs::FsToolsContext {
                workspace_root,
                fs_state: shared_fs_state.clone(),
                path_policy,
                binary_policy,
                respect_gitignore: fs_cfg.respect_gitignore,
                checkpoint_manager,
                sandbox_router: Some(Arc::clone(&sandbox_router)),
                approval_manager: fs_cfg
                    .require_approval
                    .then(|| Arc::clone(&approval_manager)),
                broadcaster: fs_cfg.require_approval.then(|| Arc::clone(&broadcaster)),
                max_read_bytes: Some(fs_cfg.max_read_bytes),
                context_window_tokens: fs_cfg.context_window_tokens,
            };
            moltis_tools::fs::register_fs_tools(&mut tool_registry, ctx);
            if let Some(message) = fs_tools_host_warning_message(&sandbox_router) {
                warn!("{message}");
            }
        }
        #[cfg(feature = "wasm")]
        {
            use secrecy::ExposeSecret;

            let wasm_limits = sandbox_router
                .config()
                .wasm_tool_limits
                .clone()
                .unwrap_or_default();
            let epoch_interval_ms = sandbox_router
                .config()
                .wasm_epoch_interval_ms
                .unwrap_or(100);
            let brave_api_key = config
                .tools
                .web
                .search
                .api_key
                .as_ref()
                .map(|s| s.expose_secret().clone())
                .or_else(|| env_value_with_overrides(&runtime_env_overrides, "BRAVE_API_KEY"))
                .filter(|k| !k.trim().is_empty());
            if let Err(e) = moltis_tools::wasm_tool_runner::register_wasm_tools(
                &mut tool_registry,
                &wasm_limits,
                epoch_interval_ms,
                config.tools.web.fetch.timeout_seconds,
                config.tools.web.fetch.cache_ttl_minutes,
                config.tools.web.search.timeout_seconds,
                config.tools.web.search.cache_ttl_minutes,
                brave_api_key.as_deref(),
            ) {
                warn!(%e, "wasm tool registration failed");
            }
        }
        tool_registry.register(Box::new(process_tool));
        tool_registry.register(Box::new(sandbox_packages_tool));
        tool_registry.register(Box::new(cron_tool));
        tool_registry.register(Box::new(moltis_tools::webhook_tool::WebhookTool::new(
            Arc::clone(&state.services.webhooks),
        )));
        tool_registry.register(Box::new(crate::channel_agent_tools::SendMessageTool::new(
            Arc::clone(&state.services.channel),
        )));
        #[cfg(feature = "telephony")]
        crate::server::prepare_core::tool_registration::register_voice_call_tool(
            &mut tool_registry,
            &state,
        )
        .await;
        // MCP management tools — let agents add/remove/restart MCP servers directly.
        {
            let mcp = Arc::clone(&state.services.mcp);
            tool_registry.register(Box::new(crate::mcp_agent_tools::McpListTool::new(
                Arc::clone(&mcp),
            )));
            tool_registry.register(Box::new(
                crate::mcp_agent_tools::McpAddTool::new(Arc::clone(&mcp))
                    .with_approval(Arc::clone(&approval_manager), Arc::clone(&broadcaster)),
            ));
            tool_registry.register(Box::new(crate::mcp_agent_tools::McpRemoveTool::new(
                Arc::clone(&mcp),
            )));
            tool_registry.register(Box::new(crate::mcp_agent_tools::McpStatusTool::new(
                Arc::clone(&mcp),
            )));
            tool_registry.register(Box::new(
                crate::mcp_agent_tools::McpRestartTool::new(Arc::clone(&mcp))
                    .with_approval(Arc::clone(&approval_manager), Arc::clone(&broadcaster)),
            ));
        }
        #[cfg(feature = "msteams")]
        {
            let tp = Arc::clone(&msteams_webhook_plugin);
            tool_registry.register(Box::new(
                crate::teams_agent_tools::TeamsSearchMessagesTool::new(Arc::clone(&tp)),
            ));
            tool_registry.register(Box::new(
                crate::teams_agent_tools::TeamsMemberInfoTool::new(Arc::clone(&tp)),
            ));
            tool_registry.register(Box::new(
                crate::teams_agent_tools::TeamsPinMessageTool::new(Arc::clone(&tp)),
            ));
            tool_registry.register(Box::new(
                crate::teams_agent_tools::TeamsEditMessageTool::new(Arc::clone(&tp)),
            ));
            tool_registry.register(Box::new(
                crate::teams_agent_tools::TeamsReadMessageTool::new(Arc::clone(&tp)),
            ));
        }
        tool_registry.register(Box::new(
            crate::channel_agent_tools::UpdateChannelSettingsTool::new(
                Arc::clone(&state.services.channel),
                state.services.channel_store.clone(),
            ),
        ));
        tool_registry.register(Box::new(
            moltis_tools::send_image::SendImageTool::new()
                .with_sandbox_router(Arc::clone(&sandbox_router)),
        ));
        #[cfg(feature = "provider-openai-codex")]
        if moltis_providers::openai_codex::has_stored_tokens() {
            tool_registry.register(Box::new(
                moltis_tools::image_generation::GenerateImageTool::new(),
            ));
        }
        tool_registry.register(Box::new(
            moltis_tools::send_document::SendDocumentTool::new()
                .with_sandbox_router(Arc::clone(&sandbox_router))
                .with_session_store(Arc::clone(&session_store)),
        ));
        if let Some(t) = moltis_tools::web_search::WebSearchTool::from_config_with_env_overrides(
            &config.tools.web.search,
            &runtime_env_overrides,
        ) {
            #[cfg(feature = "firecrawl")]
            let t = t.with_firecrawl_config(&config.tools.web.firecrawl);
            tool_registry.register_public(Box::new(t.with_env_provider(Arc::clone(&env_provider))));
        }
        if let Some(t) = moltis_tools::web_fetch::WebFetchTool::from_config(&config.tools.web.fetch)
        {
            #[cfg(feature = "firecrawl")]
            let t = t.with_firecrawl(&config.tools.web.firecrawl);
            #[cfg(feature = "trusted-network")]
            let t = super::apply_web_fetch_network_policy(t, profile, sandbox_router.config());
            tool_registry.register_public(Box::new(t));
        }
        #[cfg(feature = "firecrawl")]
        if let Some(t) =
            moltis_tools::firecrawl::FirecrawlScrapeTool::from_config(&config.tools.web.firecrawl)
        {
            tool_registry.register(Box::new(t));
        }
        if let Some(t) = moltis_tools::browser::BrowserTool::from_tools_config(&config.tools) {
            let t = if sandbox_router.backend_name() != "none" {
                t.with_sandbox_router(Arc::clone(&sandbox_router))
            } else {
                t
            };
            tool_registry.register(Box::new(t));
        }

        #[cfg(feature = "caldav")]
        {
            if let Some(t) = moltis_caldav::tool::CalDavTool::from_config(&config.caldav) {
                tool_registry.register(Box::new(t));
            }
        }

        #[cfg(feature = "home-assistant")]
        {
            if let Some(t) =
                moltis_home_assistant::tool::HomeAssistantTool::from_config(&config.home_assistant)
            {
                tool_registry.register(Box::new(t));
            }
        }

        if let Some(ref mm) = memory_manager {
            tool_registry.register(Box::new(moltis_memory::tools::MemorySearchTool::new(
                Arc::clone(mm),
            )));
            tool_registry.register(Box::new(moltis_memory::tools::MemoryGetTool::new(
                Arc::clone(mm),
            )));
            tool_registry.register(Box::new(moltis_memory::tools::MemorySaveTool::new(
                Arc::clone(mm),
            )));
            tool_registry.register(Box::new(moltis_memory::tools::MemoryDeleteTool::new(
                Arc::clone(mm),
            )));
            tool_registry.register(Box::new(moltis_chat::MemoryForgetTool::new(
                Arc::clone(mm),
                Arc::clone(&registry),
                Arc::clone(&session_metadata),
            )));
        }

        // ── Code index tools ─────────────────────────────────────────────
        #[cfg(feature = "qmd")]
        {
            use crate::project_aware_tools::ProjectAwareCodeIndexTool;
            moltis_code_index::tools::register_tools_wrapped(
                &mut tool_registry,
                code_index_for_tools,
                |tool| {
                    Box::new(ProjectAwareCodeIndexTool::new(
                        tool,
                        Arc::clone(&project_store),
                    ))
                },
            );
        }

        #[cfg(all(feature = "code-index-builtin", not(feature = "qmd")))]
        {
            use crate::project_aware_tools::ProjectAwareCodeIndexTool;
            moltis_code_index::tools::register_tools_wrapped(
                &mut tool_registry,
                code_index_for_tools_builtin,
                |tool| {
                    Box::new(ProjectAwareCodeIndexTool::new(
                        tool,
                        Arc::clone(&project_store),
                    ))
                },
            );
        }

        {
            let node_info_provider: Arc<dyn moltis_tools::nodes::NodeInfoProvider> =
                Arc::new(crate::node_exec::GatewayNodeInfoProvider::new(
                    Arc::clone(&state),
                    config.tools.exec.ssh_target.clone(),
                ));
            tool_registry.register(Box::new(moltis_tools::nodes::NodesListTool::new(
                Arc::clone(&node_info_provider),
            )));
            tool_registry.register(Box::new(moltis_tools::nodes::NodesDescribeTool::new(
                Arc::clone(&node_info_provider),
            )));
            tool_registry.register(Box::new(moltis_tools::nodes::NodesSelectTool::new(
                Arc::clone(&node_info_provider),
            )));
        }

        tool_registry.register(Box::new(
            moltis_tools::session_state::SessionStateTool::new(Arc::clone(&session_state_store)),
        ));

        let state_for_session_create = Arc::clone(&state);
        let metadata_for_session_create = Arc::clone(&session_metadata);
        let create_session: moltis_tools::sessions_manage::CreateSessionFn = Arc::new(
            move |req: moltis_tools::sessions_manage::CreateSessionRequest| {
                let state = Arc::clone(&state_for_session_create);
                let metadata = Arc::clone(&metadata_for_session_create);
                Box::pin(async move {
                    let key = req.key;

                    let mut resolve_params = serde_json::json!({ "key": key.clone() });
                    if let Some(inherit) = req.inherit_agent_from {
                        resolve_params["inherit_agent_from"] = serde_json::json!(inherit);
                    }
                    state
                        .services
                        .session
                        .resolve(resolve_params)
                        .await
                        .map_err(|e| moltis_tools::Error::message(e.to_string()))?;

                    let mut patch = serde_json::Map::new();
                    patch.insert("key".to_string(), serde_json::json!(key.clone()));
                    if let Some(label) = req.label {
                        patch.insert("label".to_string(), serde_json::json!(label));
                    }
                    if let Some(model) = req.model {
                        patch.insert("model".to_string(), serde_json::json!(model));
                    }
                    if let Some(project_id) = req.project_id {
                        patch.insert("projectId".to_string(), serde_json::json!(project_id));
                    }
                    if patch.len() > 1 {
                        state
                            .services
                            .session
                            .patch(serde_json::Value::Object(patch))
                            .await
                            .map_err(|e| moltis_tools::Error::message(e.to_string()))?;
                    }

                    let entry = metadata.get(&key).await.ok_or_else(|| {
                        moltis_tools::Error::message(format!(
                            "session '{key}' not found after create"
                        ))
                    })?;
                    Ok(serde_json::json!({
                        "entry": {
                            "id": entry.id,
                            "key": entry.key,
                            "label": entry.label,
                            "model": entry.model,
                            "createdAt": entry.created_at,
                            "updatedAt": entry.updated_at,
                            "messageCount": entry.message_count,
                            "projectId": entry.project_id,
                            "agent_id": entry.agent_id,
                            "agentId": entry.agent_id,
                            "version": entry.version,
                        }
                    }))
                })
            },
        );

        let state_for_session_delete = Arc::clone(&state);
        let delete_session: moltis_tools::sessions_manage::DeleteSessionFn = Arc::new(
            move |req: moltis_tools::sessions_manage::DeleteSessionRequest| {
                let state = Arc::clone(&state_for_session_delete);
                Box::pin(async move {
                    state
                        .services
                        .session
                        .delete(serde_json::json!({
                            "key": req.key,
                            "force": req.force,
                        }))
                        .await
                        .map_err(|e| moltis_tools::Error::message(e.to_string()))
                })
            },
        );

        tool_registry.register(Box::new(
            moltis_tools::sessions_manage::SessionsCreateTool::new(
                Arc::clone(&session_metadata),
                create_session,
            ),
        ));
        tool_registry.register(Box::new(
            moltis_tools::sessions_manage::SessionsDeleteTool::new(
                Arc::clone(&session_metadata),
                delete_session,
            ),
        ));
        tool_registry.register(Box::new(
            moltis_tools::sessions_communicate::SessionsListTool::new(Arc::clone(
                &session_metadata,
            )),
        ));
        tool_registry.register(Box::new(
            moltis_tools::sessions_communicate::SessionsHistoryTool::new(
                Arc::clone(&session_store),
                Arc::clone(&session_metadata),
            ),
        ));
        tool_registry.register(Box::new(
            moltis_tools::sessions_communicate::SessionsSearchTool::new(
                Arc::clone(&session_store),
                Arc::clone(&session_metadata),
            ),
        ));

        let state_for_session_send = Arc::clone(&state);
        let send_to_session: moltis_tools::sessions_communicate::SendToSessionFn = Arc::new(
            move |req: moltis_tools::sessions_communicate::SendToSessionRequest| {
                let state = Arc::clone(&state_for_session_send);
                Box::pin(async move {
                    let mut params = serde_json::json!({
                        "text": req.message,
                        "_session_key": req.key,
                    });
                    if let Some(model) = req.model {
                        params["model"] = serde_json::json!(model);
                    }
                    let chat = state.chat();
                    if req.wait_for_reply {
                        chat.send_sync(params)
                            .await
                            .map_err(|e| moltis_tools::Error::message(e.to_string()))
                    } else {
                        chat.send(params)
                            .await
                            .map_err(|e| moltis_tools::Error::message(e.to_string()))
                    }
                })
            },
        );
        tool_registry.register(Box::new(
            moltis_tools::sessions_communicate::SessionsSendTool::new(
                Arc::clone(&session_metadata),
                send_to_session,
            ),
        ));
        tool_registry.register(Box::new(
            moltis_tools::checkpoints::CheckpointsListTool::new(data_dir.clone()),
        ));
        tool_registry.register(Box::new(
            moltis_tools::checkpoints::CheckpointRestoreTool::new(data_dir.clone()),
        ));

        tool_registry.register(Box::new(moltis_tools::task_list::TaskListTool::new(
            &data_dir,
        )));
        #[cfg(feature = "voice")]
        {
            let mut speak_tool =
                crate::voice_agent_tools::SpeakTool::new(Arc::clone(&state.services.tts));
            if let Some(ref vps) = state.services.voice_persona_store {
                speak_tool = speak_tool.with_voice_persona_store(Arc::clone(vps));
            }
            tool_registry.register(Box::new(speak_tool));
            tool_registry.register(Box::new(crate::voice_agent_tools::TranscribeTool::new(
                Arc::clone(&state.services.stt),
            )));
        }

        {
            use moltis_skills::{discover::FsSkillDiscoverer, usage::SkillUsageStore};

            let skill_usage = SkillUsageStore::open(&data_dir).await;

            tool_registry.register(Box::new(
                moltis_tools::skill_tools::CreateSkillTool::new(data_dir.clone())
                    .with_usage_store(skill_usage.clone()),
            ));
            tool_registry.register(Box::new(
                moltis_tools::skill_tools::UpdateSkillTool::new(data_dir.clone())
                    .with_usage_store(skill_usage.clone()),
            ));
            tool_registry.register(Box::new(
                moltis_tools::skill_tools::PatchSkillTool::new(data_dir.clone())
                    .with_usage_store(skill_usage.clone()),
            ));
            tool_registry.register(Box::new(
                moltis_tools::skill_tools::DeleteSkillTool::new(data_dir.clone())
                    .with_usage_store(skill_usage.clone()),
            ));

            let fs_discoverer =
                FsSkillDiscoverer::new(FsSkillDiscoverer::default_paths_for(&data_dir));

            #[cfg(feature = "bundled-skills")]
            {
                let bundled_store = Arc::new(moltis_skills::bundled::BundledSkillStore::new());
                let read_discoverer: Arc<dyn moltis_skills::discover::SkillDiscoverer> =
                    Arc::new(moltis_skills::discover::CompositeSkillDiscoverer::new(
                        Box::new(fs_discoverer),
                        Arc::clone(&bundled_store),
                    ));
                tool_registry.register(Box::new(
                    moltis_tools::skill_tools::ReadSkillTool::with_bundled(
                        read_discoverer,
                        bundled_store,
                    )
                    .with_usage_store(skill_usage.clone()),
                ));
            }
            #[cfg(not(feature = "bundled-skills"))]
            {
                let read_discoverer = Arc::new(fs_discoverer);
                tool_registry.register(Box::new(
                    moltis_tools::skill_tools::ReadSkillTool::new(read_discoverer)
                        .with_usage_store(skill_usage.clone()),
                ));
            }

            if config.skills.enable_agent_sidecar_files {
                tool_registry.register(Box::new(
                    moltis_tools::skill_tools::WriteSkillFilesTool::new(data_dir.clone()),
                ));
            }

            let _ = state.skill_usage_store.set(skill_usage);
        }

        tool_registry.register(Box::new(
            moltis_tools::branch_session::BranchSessionTool::new(
                Arc::clone(&session_store),
                Arc::clone(&session_metadata),
            ),
        ));

        let location_requester = Arc::new(crate::server::location::GatewayLocationRequester {
            state: Arc::clone(&state),
        });
        tool_registry.register(Box::new(moltis_tools::location::LocationTool::new(
            location_requester,
        )));

        let map_provider = match config.tools.maps.provider {
            moltis_config::schema::MapProvider::GoogleMaps => {
                moltis_tools::map::MapProvider::GoogleMaps
            },
            moltis_config::schema::MapProvider::AppleMaps => {
                moltis_tools::map::MapProvider::AppleMaps
            },
            moltis_config::schema::MapProvider::OpenStreetMap => {
                moltis_tools::map::MapProvider::OpenStreetMap
            },
        };
        tool_registry.register(Box::new(moltis_tools::map::ShowMapTool::with_provider(
            map_provider,
        )));

        // MCP tools are synchronized into this shared registry after startup
        // and whenever an MCP server is added, restarted, or removed. The
        // spawn tool reads MCP-sourced tools from it on every spawn, so a
        // sub-agent sees servers that finish starting after gateway boot.
        let shared_tool_registry = Arc::new(tokio::sync::RwLock::new(tool_registry));

        if let Some(default_provider) = registry.read().await.first_with_tools() {
            let spawn_task_store =
                Arc::new(moltis_tools::spawn_agent_tasks::SpawnTaskStore::default());
            let state_for_spawn = Arc::clone(&state);
            let on_spawn_event: moltis_tools::spawn_agent::OnSpawnEvent = Arc::new(move |event| {
                use moltis_agents::runner::RunnerEvent;
                let state = Arc::clone(&state_for_spawn);
                let payload = match &event {
                    RunnerEvent::SubAgentStart { task, model, depth } => {
                        serde_json::json!({
                            "state": "sub_agent_start",
                            "task": task,
                            "model": model,
                            "depth": depth,
                        })
                    },
                    RunnerEvent::SubAgentEnd {
                        task,
                        model,
                        depth,
                        iterations,
                        tool_calls_made,
                    } => serde_json::json!({
                        "state": "sub_agent_end",
                        "task": task,
                        "model": model,
                        "depth": depth,
                        "iterations": iterations,
                        "toolCallsMade": tool_calls_made,
                    }),
                    _ => return,
                };
                tokio::spawn(async move {
                    broadcast(&state, "chat", payload, BroadcastOpts::default()).await;
                });
            });
            let mut tool_registry = shared_tool_registry.write().await;
            tool_registry.register(Box::new(
                moltis_tools::spawn_agent_tasks::SpawnStatusTool::new(Arc::clone(
                    &spawn_task_store,
                )),
            ));
            tool_registry.register(Box::new(
                moltis_tools::spawn_agent_tasks::SpawnResultTool::new(Arc::clone(
                    &spawn_task_store,
                )),
            ));
            tool_registry.register(Box::new(
                moltis_tools::spawn_agent_tasks::SpawnListTool::new(Arc::clone(&spawn_task_store)),
            ));
            tool_registry.register(Box::new(
                moltis_tools::spawn_agent_tasks::SpawnCancelTool::new(Arc::clone(
                    &spawn_task_store,
                )),
            ));
            let base_tools = Arc::new(tool_registry.clone_without(&[]));
            let spawn_tool = moltis_tools::spawn_agent::SpawnAgentTool::new(
                Arc::clone(&registry),
                default_provider,
                base_tools,
            )
            .with_on_event(on_spawn_event)
            .with_agents_config(agents_config)
            .with_failover(config.failover.clone())
            .with_task_store(Arc::clone(&spawn_task_store))
            .with_shared_tool_registry(Arc::clone(&shared_tool_registry));
            tool_registry.register(Box::new(spawn_tool));
        }

        // Register after spawn_agent snapshots its tools so a narrowed parent
        // policy cannot regain private connector data through a sub-agent.
        #[cfg(feature = "connectors")]
        {
            let mut tool_registry = shared_tool_registry.write().await;
            tool_registry.register(Box::new(crate::connector_agent_tools::ConnectorsTool::new(
                Arc::clone(&connector_manager),
            )));
            let reader = connector_manager.reader();
            tool_registry.register(Box::new(moltis_connector_gmail::GmailConnectorTool::new(
                Arc::clone(&reader),
            )));
            tool_registry.register(Box::new(
                moltis_connector_himalaya::HimalayaConnectorTool::new(reader),
            ));
        }

        let mut chat_service = LiveChatService::new(
            Arc::clone(&registry),
            Arc::clone(&model_store),
            crate::chat::GatewayChatRuntime::from_state(Arc::clone(&state)),
            Arc::clone(&session_store),
            Arc::clone(&session_metadata),
        )
        .with_session_state_store(Arc::clone(&session_state_store))
        .with_tools(Arc::clone(&shared_tool_registry))
        .with_config(config.clone())
        .with_failover(config.failover.clone());

        if let Some(ref hooks) = state.inner.read().await.hook_registry {
            chat_service = chat_service.with_hooks_arc(Arc::clone(hooks));
        }

        let live_chat = Arc::new(chat_service);
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        state.guest_chat.get_or_init(|| Arc::downgrade(&live_chat));
        let inner_chat: Arc<dyn moltis_service_traits::ChatService> = live_chat.clone();
        let chat_with_external_agents = Arc::new(ExternalAgentChatService::new(
            inner_chat,
            external_agent_service,
            Arc::clone(&state),
            Arc::clone(&session_store),
            Arc::clone(&session_metadata),
        ));
        state.set_chat(chat_with_external_agents);

        live_mcp
            .set_tool_registry(Arc::clone(&shared_tool_registry))
            .await;
        if profile.is_headless() {
            let started = live_mcp.manager().start_enabled().await;
            if !started.is_empty() {
                info!(servers = ?started, "headless MCP servers started");
            }
        }
        crate::mcp_service::sync_mcp_tools(live_mcp.manager(), &shared_tool_registry).await;

        let schemas = shared_tool_registry.read().await.list_schemas();
        let tool_names: Vec<&str> = schemas.iter().filter_map(|s| s["name"].as_str()).collect();
        info!(tools = ?tool_names, "agent tools registered");
        live_chat
    };

    #[cfg(feature = "file-watcher")]
    if !profile.is_headless() {
        let watcher_state = Arc::clone(&state);
        tokio::spawn(async move {
            let (mut watcher, mut rx) = match start_skill_hot_reload_watcher().await {
                Ok(started) => started,
                Err(error) => {
                    tracing::warn!("skills: failed to start file watcher: {error}");
                    return;
                },
            };

            loop {
                let Some(event) = rx.recv().await else {
                    break;
                };
                broadcast(
                    &watcher_state,
                    "skills.changed",
                    serde_json::json!({}),
                    BroadcastOpts::default(),
                )
                .await;

                if matches!(
                    event,
                    moltis_skills::watcher::SkillWatchEvent::ManifestChanged
                ) {
                    match start_skill_hot_reload_watcher().await {
                        Ok((new_watcher, new_rx)) => {
                            watcher = new_watcher;
                            rx = new_rx;
                        },
                        Err(error) => {
                            tracing::warn!("skills: failed to refresh file watcher: {error}");
                        },
                    }
                }
            }

            drop(watcher);
        });
    }

    {
        let health_state = Arc::clone(&state);
        let health_mcp = Arc::clone(&live_mcp);
        tokio::spawn(async move {
            crate::mcp_health::run_health_monitor(health_state, health_mcp).await;
        });
    }

    let methods = Arc::new(MethodRegistry::new());

    #[cfg(feature = "push-notifications")]
    let push_service: Option<Arc<crate::push::PushService>> = if profile.is_headless() {
        None
    } else {
        match crate::push::PushService::new(&data_dir).await {
            Ok(svc) => {
                info!("push notification service initialized");
                state.set_push_service(Arc::clone(&svc)).await;
                Some(svc)
            },
            Err(e) => {
                tracing::warn!("failed to initialize push notification service: {e}");
                None
            },
        }
    };

    startup_mem_probe.checkpoint("prepare_gateway.ready");

    Ok(PreparedGatewayCore {
        state: Arc::clone(&state),
        live_chat,
        mcp_manager: Arc::clone(live_mcp.manager()),
        methods: Arc::clone(&methods),
        webauthn_registry,
        #[cfg(feature = "msteams")]
        msteams_webhook_plugin,
        #[cfg(feature = "slack")]
        slack_webhook_plugin,
        #[cfg(feature = "telephony")]
        telephony_webhook_plugin,
        #[cfg(feature = "push-notifications")]
        push_service,
        #[cfg(feature = "trusted-network")]
        audit_buffer,
        sandbox_router,
        browser_for_lifecycle,
        cron_service,
        log_buffer,
        config,
        data_dir,
        provider_summary,
        mcp_configured_count,
        openclaw_status: openclaw_startup_status,
        setup_code_display,
        port,
        tls_enabled: tls_enabled_for_gateway,
        #[cfg(feature = "tailscale")]
        tailscale_mode,
        #[cfg(feature = "tailscale")]
        tailscale_reset_on_exit,
        browser_tool_for_warmup: None,
        #[cfg(feature = "trusted-network")]
        _proxy_shutdown_tx: proxy_shutdown_tx,
    })
}

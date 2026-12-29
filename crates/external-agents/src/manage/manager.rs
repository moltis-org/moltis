//! Host-side coordinator for agent install jobs and headless sign-in flows.
//! State changes are published on a broadcast channel so the gateway can push
//! `external_agents.changed` events to clients.

use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

#[cfg(feature = "metrics")]
use moltis_metrics::{counter, external_agents as metric_names, histogram, labels};
use {
    secrecy::{ExposeSecret, SecretString},
    tokio::sync::{broadcast, mpsc},
};

use crate::{
    manage::{
        catalog::{API_KEY_METHOD, AgentId},
        credentials::{self, SavedEnv},
        error::{ManageError, ManageResult},
        install::{self, INSTALL_TIMEOUT},
        login::{LoginEvent, LoginOptions, LoginProcess, spawn_login},
        output::strip_ansi,
        paths::{default_search_path, resolve_program_in},
        types::{
            AuthMethodKind, AuthState, InstallPhase, InstallStatus, MAX_AUTH_CODE_BYTES,
            ManagedAgent, truncate_bytes,
        },
    },
    types::AgentTransportKind,
};

/// Maximum number of installs allowed to run concurrently.
const MAX_CONCURRENT_INSTALLS: usize = 2;
/// Abandoned sign-in flows (and their login processes) are reaped after this.
const AUTH_SESSION_TTL: Duration = Duration::from_secs(15 * 60);
/// How often a running login CLI's credential files are checked.
const CREDENTIAL_POLL_INTERVAL: Duration = Duration::from_secs(2);
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_VERSION_BYTES: usize = 64;
const CODE_LABEL: &str = "Authorization code";

/// Host environment the manager installs into and probes.
#[derive(Clone, Debug)]
pub struct AgentHost {
    pub home: Option<PathBuf>,
    /// Moltis data directory; saved API keys live under `agent-env/`.
    pub data_dir: PathBuf,
    /// `PATH` used to find, install, and run agents.
    pub search_path: OsString,
    /// Whether the gateway's own environment variables count as credentials.
    pub inherit_env: bool,
}

impl AgentHost {
    /// Host for the current process, rooted at `data_dir`.
    #[must_use]
    pub fn detect(data_dir: PathBuf) -> Self {
        Self {
            home: moltis_config::home_dir(),
            data_dir,
            search_path: default_search_path(),
            inherit_env: true,
        }
    }

    fn env_var(&self, name: &str) -> Option<String> {
        if self.inherit_env {
            std::env::var(name).ok()
        } else {
            None
        }
    }
}

struct AuthSession {
    id: u64,
    method_id: String,
    state: AuthState,
    started: Instant,
    /// Running login CLI; dropping it kills the process tree.
    process: Option<LoginProcess>,
}

struct CachedVersion {
    path: PathBuf,
    modified: Option<SystemTime>,
    version: Option<String>,
}

struct Inner {
    host: AgentHost,
    installs: Mutex<HashMap<AgentId, InstallStatus>>,
    auths: Mutex<HashMap<AgentId, AuthSession>>,
    versions: Mutex<HashMap<AgentId, CachedVersion>>,
    next_auth_id: AtomicU64,
    changes: broadcast::Sender<AgentId>,
    install_timeout: Duration,
    auth_ttl: Duration,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
    fn notify(&self, agent: AgentId) {
        let _ = self.changes.send(agent);
    }

    fn set_install(&self, agent: AgentId, status: InstallStatus) {
        lock(&self.installs).insert(agent, status);
        self.notify(agent);
    }

    /// Applies `update` to `agent`'s sign-in if it is still session `id`.
    fn update_auth(&self, agent: AgentId, id: u64, update: impl FnOnce(&mut AuthSession)) {
        let changed = {
            let mut auths = lock(&self.auths);
            match auths.get_mut(&agent).filter(|session| session.id == id) {
                Some(session) => {
                    update(session);
                    true
                },
                None => false,
            }
        };
        if changed {
            self.notify(agent);
        }
    }
}

/// Coordinates installs and sign-ins for the fixed agent catalog.
#[derive(Clone)]
pub struct AgentManager {
    inner: Arc<Inner>,
}

impl AgentManager {
    #[must_use]
    pub fn new(host: AgentHost) -> Self {
        Self::with_timeouts(host, INSTALL_TIMEOUT, AUTH_SESSION_TTL)
    }

    #[must_use]
    pub fn with_timeouts(host: AgentHost, install_timeout: Duration, auth_ttl: Duration) -> Self {
        let (changes, _) = broadcast::channel(64);
        Self {
            inner: Arc::new(Inner {
                host,
                installs: Mutex::new(HashMap::new()),
                auths: Mutex::new(HashMap::new()),
                versions: Mutex::new(HashMap::new()),
                next_auth_id: AtomicU64::new(1),
                changes,
                install_timeout,
                auth_ttl,
            }),
        }
    }

    #[must_use]
    pub fn host(&self) -> &AgentHost {
        &self.inner.host
    }

    /// Receives the id of every agent whose install or sign-in state changed.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<AgentId> {
        self.inner.changes.subscribe()
    }

    /// Status of every catalog agent.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip(self)))]
    pub async fn catalog(&self) -> Vec<ManagedAgent> {
        self.snapshots(AgentId::ALL).await
    }

    /// Status of one agent.
    pub async fn agent(&self, agent: AgentId) -> ManagedAgent {
        let mut list = self.snapshots(&[agent]).await;
        list.pop()
            .unwrap_or_else(|| self.compose(agent, Probe::default(), None))
    }

    async fn snapshots(&self, agents: &[AgentId]) -> Vec<ManagedAgent> {
        self.purge_expired_auths();
        let host = self.inner.host.clone();
        let list = agents.to_vec();
        let probes = tokio::task::spawn_blocking(move || {
            list.iter()
                .map(|agent| probe(&host, *agent))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_else(|_| vec![Probe::default(); agents.len()]);
        let versions = futures::future::join_all(
            agents
                .iter()
                .zip(&probes)
                .map(|(agent, probe)| self.version(*agent, probe.version_path.as_deref())),
        )
        .await;
        agents
            .iter()
            .zip(probes)
            .zip(versions)
            .map(|((agent, probe), version)| self.compose(*agent, probe, version))
            .collect()
    }

    fn compose(&self, agent: AgentId, probe: Probe, version: Option<String>) -> ManagedAgent {
        let install = lock(&self.inner.installs)
            .get(&agent)
            .cloned()
            .unwrap_or_default();
        let auth = lock(&self.inner.auths)
            .get(&agent)
            .map(|session| session.state.clone());
        ManagedAgent {
            id: agent,
            name: agent.display_name().to_owned(),
            kinds: agent.kinds().to_vec(),
            installed: probe.installed,
            installable: agent.installable(),
            authenticated: probe.authenticated,
            version,
            login_hint: agent.login_hint().to_owned(),
            membership: agent.membership().map(ToOwned::to_owned),
            auth_methods: agent.auth_methods(),
            install,
            auth,
        }
    }

    async fn version(&self, agent: AgentId, path: Option<&Path>) -> Option<String> {
        let path = path?;
        let modified = tokio::fs::metadata(path)
            .await
            .ok()
            .and_then(|meta| meta.modified().ok());
        if let Some(cached) = lock(&self.inner.versions).get(&agent)
            && cached.path == path
            && cached.modified == modified
        {
            return cached.version.clone();
        }
        let version = probe_version(path, &self.inner.host.search_path).await;
        lock(&self.inner.versions).insert(agent, CachedVersion {
            path: path.to_path_buf(),
            modified,
            version: version.clone(),
        });
        version
    }

    fn purge_expired_auths(&self) {
        let ttl = self.inner.auth_ttl;
        let expired: Vec<_> = {
            let mut auths = lock(&self.inner.auths);
            let ids: Vec<_> = auths
                .iter()
                .filter(|(_, session)| session.started.elapsed() >= ttl)
                .map(|(agent, _)| *agent)
                .collect();
            ids.into_iter()
                .filter_map(|agent| auths.remove(&agent))
                .collect()
        };
        drop(expired);
    }

    /// Starts installing `agent` in the background.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip(self)))]
    pub fn start_install(&self, agent: AgentId) -> ManageResult<()> {
        if !agent.installable() {
            return Err(ManageError::CannotInstall(agent.display_name()));
        }
        {
            let mut installs = lock(&self.inner.installs);
            let running = |status: &InstallStatus| status.state == InstallPhase::Running;
            if installs.get(&agent).is_some_and(running) {
                return Err(ManageError::AlreadyInstalling);
            }
            if installs.values().filter(|s| running(s)).count() >= MAX_CONCURRENT_INSTALLS {
                return Err(ManageError::TooManyInstalls);
            }
            installs.insert(
                agent,
                InstallStatus::running(format!("Installing {}…", agent.display_name())),
            );
        }
        self.inner.notify(agent);
        #[cfg(feature = "tracing")]
        tracing::info!(agent = %agent, "external agent install started");
        #[cfg(feature = "metrics")]
        counter!(metric_names::AGENT_INSTALLS_TOTAL, labels::KIND => agent.as_str()).increment(1);

        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let started = Instant::now();
            let step_inner = Arc::clone(&inner);
            let result = install::install_agent(
                agent,
                inner.host.home.as_deref(),
                &inner.host.search_path,
                inner.install_timeout,
                move |step| step_inner.set_install(agent, InstallStatus::running(step)),
            )
            .await;
            #[cfg(feature = "metrics")]
            histogram!(metric_names::AGENT_INSTALL_DURATION_SECONDS, labels::KIND => agent.as_str())
                .record(started.elapsed().as_secs_f64());
            #[cfg(not(feature = "metrics"))]
            let _ = started;
            lock(&inner.versions).remove(&agent);
            match result {
                Ok(()) => {
                    #[cfg(feature = "tracing")]
                    tracing::info!(agent = %agent, "external agent installed");
                    inner.set_install(agent, InstallStatus::succeeded());
                },
                Err(error) => {
                    #[cfg(feature = "tracing")]
                    tracing::warn!(agent = %agent, %error, "external agent install failed");
                    #[cfg(feature = "metrics")]
                    counter!(metric_names::AGENT_INSTALL_ERRORS_TOTAL, labels::KIND => agent.as_str())
                        .increment(1);
                    inner.set_install(agent, InstallStatus::failed(error.to_string()));
                },
            }
        });
        Ok(())
    }

    /// Starts sign-in method `method_id` for `agent`, replacing any previous
    /// flow, and returns the agent's status.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip(self)))]
    pub async fn start_auth(&self, agent: AgentId, method_id: &str) -> ManageResult<ManagedAgent> {
        let method = agent.auth_method(method_id)?;
        let previous = lock(&self.inner.auths).remove(&agent);
        drop(previous);
        let id = self.inner.next_auth_id.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "metrics")]
        counter!(
            metric_names::AGENT_AUTH_STARTS_TOTAL,
            labels::KIND => agent.as_str(),
            labels::METHOD => method.id.clone()
        )
        .increment(1);

        let mut session = AuthSession {
            id,
            method_id: method.id.clone(),
            state: AuthState::InProgress {
                method_id: method.id.clone(),
                url: None,
                user_code: None,
                instructions: format!("Starting {}…", method.name),
                expects_code: false,
                code_label: None,
            },
            started: Instant::now(),
            process: None,
        };
        let mut login_events = None;
        if method.kind == AuthMethodKind::ApiKey {
            session.state = AuthState::InProgress {
                method_id: method.id.clone(),
                url: None,
                user_code: None,
                instructions: format!(
                    "Paste your API key for {}. It is stored privately on the gateway host.",
                    agent.display_name()
                ),
                expects_code: true,
                code_label: Some(agent.api_key_label().to_owned()),
            };
        } else {
            let spec = agent
                .login_spec(&method.id)
                .ok_or(ManageError::UnsupportedMethod)?;
            match resolve_program_in(spec.program, &self.inner.host.search_path) {
                None => {
                    session.state = AuthState::failed(format!(
                        "`{}` is not installed on the gateway host. Install {} first.",
                        spec.program,
                        agent.display_name()
                    ));
                },
                Some(program) => {
                    let (tx, rx) = mpsc::unbounded_channel();
                    let opts = LoginOptions {
                        agent,
                        spec,
                        program,
                        home: self.inner.host.home.clone(),
                        search_path: self.inner.host.search_path.clone(),
                        ttl: self.inner.auth_ttl,
                        poll_interval: CREDENTIAL_POLL_INTERVAL,
                    };
                    match spawn_login(opts, tx) {
                        Ok(process) => {
                            session.process = Some(process);
                            login_events = Some(rx);
                        },
                        Err(error) => session.state = AuthState::failed(error.to_string()),
                    }
                },
            }
        }
        lock(&self.inner.auths).insert(agent, session);
        if let Some(rx) = login_events {
            tokio::spawn(consume_login_events(Arc::clone(&self.inner), agent, id, rx));
        }
        self.inner.notify(agent);
        Ok(self.agent(agent).await)
    }

    /// Submits a pasted authorization code or API key for the active sign-in.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip(self, code)))]
    pub async fn submit_auth(
        &self,
        agent: AgentId,
        code: SecretString,
    ) -> ManageResult<ManagedAgent> {
        let (session_id, is_api_key, expects_code, input) = {
            let auths = lock(&self.inner.auths);
            let session = auths
                .get(&agent)
                .filter(|session| session.state.is_in_progress())
                .ok_or(ManageError::NoActiveAuth)?;
            (
                session.id,
                session.method_id == API_KEY_METHOD,
                session.state.expects_code(),
                session.process.as_ref().map(LoginProcess::input),
            )
        };
        if is_api_key {
            credentials::validate_api_key(code.expose_secret())?;
            let data_dir = self.inner.host.data_dir.clone();
            let saved = tokio::task::spawn_blocking(move || {
                credentials::save_api_key(&data_dir, agent, &code)
            })
            .await
            .map_err(|error| ManageError::Task(error.to_string()))?;
            record_auth_completion(agent, saved.is_ok());
            self.inner.update_auth(agent, session_id, |session| {
                session.state = match saved {
                    Ok(_) => AuthState::Succeeded,
                    Err(error) => AuthState::failed(error.to_string()),
                };
            });
        } else {
            // The code is written to a login CLI's stdin: only accept it once
            // the CLI has prompted for one, and only as a single token of
            // URL/code characters so it cannot carry commands or keystrokes.
            if !expects_code {
                return Err(ManageError::CodeNotExpected);
            }
            if !is_valid_auth_code(code.expose_secret().trim()) {
                return Err(ManageError::InvalidCode);
            }
            let input = input.ok_or(ManageError::NoActiveAuth)?;
            let sent = input.send_code(&code).await;
            self.inner.update_auth(agent, session_id, |session| {
                if let AuthState::InProgress { instructions, .. } = &mut session.state {
                    match &sent {
                        Ok(()) => *instructions = "Code sent. Finishing sign-in…".to_owned(),
                        Err(error) => session.state = AuthState::failed(error.to_string()),
                    }
                }
            });
        }
        Ok(self.agent(agent).await)
    }

    /// Cancels any sign-in for `agent`, killing its login process.
    pub fn cancel_auth(&self, agent: AgentId) {
        let removed = lock(&self.inner.auths).remove(&agent);
        if removed.is_some() {
            drop(removed);
            self.inner.notify(agent);
        }
    }

    /// Saved API keys for the identity owning `kind`, for injection into the
    /// agent's process environment.
    pub async fn saved_env_for_kind(&self, kind: AgentTransportKind) -> SavedEnv {
        let Some(agent) = AgentId::for_kind(kind) else {
            return SavedEnv::default();
        };
        let data_dir = self.inner.host.data_dir.clone();
        tokio::task::spawn_blocking(move || credentials::load_saved_env(&data_dir, agent))
            .await
            .unwrap_or_default()
    }
}

fn record_auth_completion(agent: AgentId, success: bool) {
    #[cfg(feature = "metrics")]
    counter!(
        metric_names::AGENT_AUTH_COMPLETIONS_TOTAL,
        labels::KIND => agent.as_str(),
        labels::SUCCESS => success.to_string()
    )
    .increment(1);
    #[cfg(feature = "tracing")]
    tracing::info!(agent = %agent, success, "external agent sign-in finished");
    #[cfg(not(any(feature = "metrics", feature = "tracing")))]
    let _ = (agent, success);
}

async fn consume_login_events(
    inner: Arc<Inner>,
    agent: AgentId,
    id: u64,
    mut rx: mpsc::UnboundedReceiver<LoginEvent>,
) {
    while let Some(event) = rx.recv().await {
        if matches!(event, LoginEvent::Succeeded | LoginEvent::Failed(_)) {
            record_auth_completion(agent, event == LoginEvent::Succeeded);
        }
        inner.update_auth(agent, id, |session| match event {
            LoginEvent::Progress {
                url,
                user_code,
                instructions,
                expects_code,
            } => {
                session.state = AuthState::InProgress {
                    method_id: session.method_id.clone(),
                    url,
                    user_code,
                    instructions,
                    expects_code,
                    code_label: expects_code.then(|| CODE_LABEL.to_owned()),
                };
            },
            LoginEvent::Succeeded => {
                session.state = AuthState::Succeeded;
                session.process = None;
            },
            LoginEvent::Failed(message) => {
                session.state = AuthState::failed(message);
                session.process = None;
            },
        });
    }
}

#[derive(Clone, Debug, Default)]
struct Probe {
    installed: bool,
    authenticated: bool,
    version_path: Option<PathBuf>,
}

fn probe(host: &AgentHost, agent: AgentId) -> Probe {
    let programs = agent.programs();
    let installed = !programs.is_empty()
        && programs
            .iter()
            .all(|program| resolve_program_in(program, &host.search_path).is_some());
    let authenticated =
        credentials::is_authenticated_in(agent, host.home.as_deref(), &host.data_dir, |name| {
            host.env_var(name)
        }) || (agent == AgentId::Claude && host.inherit_env && has_macos_claude_keychain_item());
    let version_path = agent
        .version_program()
        .filter(|_| installed)
        .and_then(|program| resolve_program_in(program, &host.search_path));
    Probe {
        installed,
        authenticated,
        version_path,
    }
}

/// Claude Code on macOS stores its OAuth token in the login keychain.
#[cfg(target_os = "macos")]
fn has_macos_claude_keychain_item() -> bool {
    std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "Claude Code-credentials"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(target_os = "macos"))]
fn has_macos_claude_keychain_item() -> bool {
    false
}

async fn probe_version(path: &Path, search_path: &OsString) -> Option<String> {
    let mut cmd = tokio::process::Command::new(path);
    cmd.arg("--version")
        .env("PATH", search_path)
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(VERSION_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_version(&String::from_utf8_lossy(&output.stdout))
}

/// Picks the first version-looking token (`1.2.3`, `v0.4`) from `--version`
/// output, falling back to the first line.
fn parse_version(output: &str) -> Option<String> {
    let line = output
        .lines()
        .map(|line| strip_ansi(line).trim().to_owned())
        .find(|line| !line.is_empty())?;
    let token = line
        .split_whitespace()
        .map(|token| token.trim_matches(|c: char| matches!(c, '(' | ')' | ',')))
        .find(|token| {
            let digits = token.strip_prefix('v').unwrap_or(token);
            digits.starts_with(|c: char| c.is_ascii_digit()) && digits.contains('.')
        })
        .map(ToOwned::to_owned)
        .unwrap_or(line);
    Some(truncate_bytes(token, MAX_VERSION_BYTES))
}

/// Whether `code` looks like a pasted OAuth authorization code or callback
/// URL: non-empty, bounded, and limited to URL-safe characters (no
/// whitespace or control characters).
pub(crate) fn is_valid_auth_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= MAX_AUTH_CODE_BYTES
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._~#/:?=&%+-".contains(&byte))
}

#[cfg(test)]
#[path = "manager_tests.rs"]
mod tests;

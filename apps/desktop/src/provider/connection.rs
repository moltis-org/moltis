//! Background connection supervisor for `provider:moltis`.
//!
//! Opens the transport (direct HTTPS/HTTP or SSH tunnel), runs [`ManagedClient`],
//! handles TLS TOFU probes, authentication prompts, local daemon auto-start,
//! session history reconciliation, and live WebSocket event streaming.

#[cfg(feature = "local-daemon")]
use std::time::Instant;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use {
    moltis_client::{
        ClientIdentity, ClientUpdate, ConnectOptions, Endpoint, FailureKind, ManagedClient,
        SecretString,
        api::Rpc,
        auth::AuthClient,
        backoff::Backoff,
        protocol::{
            EventFrame,
            chat_event::{ChatEvent, ChatEventKind},
            client_api::{ExecApprovalRequest, SessionEvent, events},
        },
        tls,
    },
    moonframe::Handle,
    tokio::sync::watch,
};

#[cfg(feature = "ssh")]
use moltis_client::ssh::SshTunnel;

#[cfg(feature = "local-daemon")]
use crate::local_daemon::{self, AutoStart, ServiceCheck};

use crate::{
    history::HistoryPreview,
    keychain,
    provider::state::{ConnectionPhase, ProviderState},
    servers::{ServerKind, ServerProfile},
};

/// Refusal shown instead of sending credentials over plaintext HTTP to a remote host.
const PLAINTEXT_REFUSED: &str = "This server uses plain http://, which would send your credentials unencrypted. Use https:// or an SSH tunnel.";

/// Gateway WebSocket events subscribed by Moltis Desktop.
const SUBSCRIPTIONS: &[&str] = &[
    events::CHAT,
    events::SESSION,
    events::PROJECTS_CHANGED,
    events::EXEC_APPROVAL_REQUESTED,
    events::EXEC_APPROVAL_RESOLVED,
    events::MODELS_UPDATED,
    crate::provider::external_agents::CHANGED_EVENT,
];

/// Shared handle to provider state and the active `ManagedClient`.
#[derive(Clone)]
pub struct RuntimeCtx {
    pub state: Arc<Mutex<ProviderState>>,
    pub client: Arc<Mutex<Option<ManagedClient>>>,
    pub host: Handle,
}

impl RuntimeCtx {
    pub fn publish(&self) {
        let snapshot = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.snapshot()
        };
        self.host.publish_json(&snapshot);
    }

    // Ignore late replies from older refreshes, including the initial models.list.
    pub fn refresh_models(&self, generation: u64) {
        let (epoch, revision) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation || !guard.is_connected() || guard.demo {
                return;
            }
            guard.model_revision += 1;
            (guard.data_epoch, guard.model_revision)
        };
        let Some(client) = self.live_client() else {
            return;
        };
        let ctx = self.clone();
        tokio::spawn(async move {
            let Ok(models) = client.models_list().await else {
                return;
            };
            {
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation != generation || guard.data_epoch != epoch {
                    return;
                }
                guard.apply_models(revision, models);
            }
            ctx.publish();
        });
    }

    pub fn live_client(&self) -> Option<ManagedClient> {
        self.client
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Handle to cancel the currently running connection supervisor task.
pub struct ConnectionTask {
    shutdown: watch::Sender<bool>,
}

impl ConnectionTask {
    pub fn cancel(&self) {
        let _ = self.shutdown.send(true);
    }
}

impl Drop for ConnectionTask {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Start supervising a connection to `profile`.
pub fn spawn(ctx: RuntimeCtx, profile: ServerProfile, generation: u64) -> ConnectionTask {
    let (shutdown, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        if let Err(error) = run(ctx.clone(), profile, generation, shutdown_rx).await {
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation == generation {
                guard.phase = ConnectionPhase::Failed {
                    reason: format!("{error:#}"),
                };
            }
            drop(guard);
            ctx.publish();
        }
    });
    ConnectionTask { shutdown }
}

/// How long to wait for a freshly started local `moltis` service to write
/// `moltis.toml`, generate `certs/ca.pem`, and accept connections.
#[cfg(feature = "local-daemon")]
pub const LOCAL_START_TIMEOUT: Duration = Duration::from_secs(45);

/// Control decision returned by [`handle_update`] to the supervisor loop.
enum LoopAction {
    /// Keep reading updates from the active `ManagedClient`.
    Continue,
    /// Tear down the current `ManagedClient` and open a fresh one (e.g. after
    /// `moltis.toml` or `certs/ca.pem` changed on first local daemon boot).
    #[cfg(feature = "local-daemon")]
    Reconnect,
    /// Keep the transport available for the login request until the profile changes.
    AwaitLogin,
    /// Stop the connection supervisor (e.g. waiting on user action).
    Stop,
}

async fn run(
    ctx: RuntimeCtx,
    mut profile: ServerProfile,
    generation: u64,
    mut shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let api_key = keychain::read_api_key(&profile);
    {
        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != generation {
            return Ok(());
        }
        guard.api_key = api_key.clone();
        #[cfg(feature = "local-daemon")]
        let keep_starting = guard
            .local_starting_until
            .is_some_and(|until| Instant::now() < until);
        #[cfg(not(feature = "local-daemon"))]
        let keep_starting = false;
        if !keep_starting {
            guard.phase = ConnectionPhase::Connecting { attempt: 1 };
        }
    }
    ctx.publish();

    'connect: loop {
        if *shutdown.borrow() || !is_current(&ctx, generation) {
            return Ok(());
        }

        // On a clean local install, `moltis.toml` does not exist yet (port 0)
        // until the local daemon finishes its first boot. Wait for the config
        // file instead of failing against localhost:0.
        #[cfg(feature = "local-daemon")]
        if profile.is_local() {
            if let Some(reloaded) = profile.reloaded_local() {
                profile = reloaded.clone();
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation == generation {
                    guard.active = Some(reloaded);
                }
                drop(guard);
                ctx.publish();
            }
            if profile.is_unconfigured_local() {
                match wait_or_prompt_unconfigured_local(
                    &ctx,
                    &mut profile,
                    generation,
                    &mut shutdown,
                )
                .await
                {
                    LoopAction::Reconnect => continue 'connect,
                    LoopAction::Stop | LoopAction::AwaitLogin => return Ok(()),
                    LoopAction::Continue => {},
                }
            }
        }

        let mut backoff = Backoff::default();

        let (endpoint, mut _tunnel) = loop {
            if *shutdown.borrow() || !is_current(&ctx, generation) {
                return Ok(());
            }
            match open_transport(&profile).await {
                Ok(transport) => break transport,
                Err(error) => {
                    let retry_in = backoff.next_delay();
                    {
                        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.generation != generation {
                            return Ok(());
                        }
                        guard.phase = ConnectionPhase::Reconnecting {
                            reason: format!("{error:#}"),
                            retry_in_ms: u64::try_from(retry_in.as_millis()).unwrap_or(5_000),
                        };
                    }
                    ctx.publish();
                    tokio::select! {
                        () = tokio::time::sleep(retry_in) => {},
                        _ = shutdown.changed() => return Ok(()),
                    }
                },
            }
        };

        if !endpoint.protects_credentials() {
            anyhow::bail!("{PLAINTEXT_REFUSED}");
        }

        {
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation {
                return Ok(());
            }
            guard.endpoint = Some(endpoint.clone());
        }

        let mut options = ConnectOptions::new(endpoint.clone(), client_identity());
        options.api_key = api_key.clone();
        let subscriptions: Vec<String> = SUBSCRIPTIONS.iter().map(|s| (*s).to_string()).collect();
        let (client, mut updates) = ManagedClient::spawn(options, subscriptions);
        {
            let guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation {
                client.shutdown();
                return Ok(());
            }
            *ctx.client.lock().unwrap_or_else(|e| e.into_inner()) = Some(client.clone());
        }

        let should_reconnect = loop {
            let update = tokio::select! {
                u = updates.recv() => match u {
                    Some(u) => u,
                    None => break false,
                },
                _ = shutdown.changed() => {
                    client.shutdown();
                    break false;
                },
            };
            if !is_current(&ctx, generation) {
                client.shutdown();
                break false;
            }
            #[cfg(feature = "ssh")]
            if let ClientUpdate::Disconnected { retry_in, .. } = &update
                && _tunnel.as_mut().is_some_and(|tunnel| !tunnel.is_alive())
            {
                client.shutdown();
                tokio::select! {
                    () = tokio::time::sleep(*retry_in) => break true,
                    _ = shutdown.changed() => break false,
                }
            }
            match handle_update(
                &ctx,
                &client,
                &mut profile,
                &endpoint,
                api_key.as_ref(),
                generation,
                update,
            )
            .await
            {
                LoopAction::Continue => {},
                #[cfg(feature = "local-daemon")]
                LoopAction::Reconnect => {
                    client.shutdown();
                    break true;
                },
                LoopAction::AwaitLogin => {
                    client.shutdown();
                    let _ = shutdown.changed().await;
                    break false;
                },
                LoopAction::Stop => {
                    client.shutdown();
                    break false;
                },
            }
        };

        if should_reconnect && !*shutdown.borrow() && is_current(&ctx, generation) {
            continue 'connect;
        }
        break;
    }

    let guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.generation == generation {
        let mut slot = ctx.client.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }
    Ok(())
}

/// Handle a local profile whose `moltis.toml` does not exist yet (port 0).
#[cfg(feature = "local-daemon")]
async fn wait_or_prompt_unconfigured_local(
    ctx: &RuntimeCtx,
    profile: &mut ServerProfile,
    generation: u64,
    shutdown: &mut watch::Receiver<bool>,
) -> LoopAction {
    let starting_until = {
        let guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.local_starting_until
    };
    if let Some(until) = starting_until {
        if Instant::now() < until {
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(400)) => {},
                _ = shutdown.changed() => return LoopAction::Stop,
            }
            if let Some(reloaded) = profile.reloaded_local() {
                *profile = reloaded.clone();
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation == generation {
                    guard.active = Some(reloaded);
                }
                drop(guard);
                ctx.publish();
            }
            return LoopAction::Reconnect;
        }
        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation == generation {
            guard.local_starting_until = None;
            guard.phase = ConnectionPhase::LocalNotRunning {
                moltis_path: find_moltis_binary(),
                starting: false,
                error: Some(
                    "Moltis was started as a background service, but did not finish initializing within 45s. Check ~/.moltis/logs/ or click Retry."
                        .into(),
                ),
            };
        }
        drop(guard);
        ctx.publish();
        return LoopAction::Stop;
    }

    handle_local_refused(ctx, generation).await
}

#[cfg(feature = "ssh")]
async fn open_transport(profile: &ServerProfile) -> anyhow::Result<(Endpoint, Option<SshTunnel>)> {
    match &profile.kind {
        ServerKind::Direct { endpoint } => Ok((endpoint.clone(), None)),
        ServerKind::Ssh { target, tls } => {
            let tunnel = SshTunnel::open(target).await?;
            let endpoint = tunnel.endpoint(tls.clone())?;
            Ok((endpoint, Some(tunnel)))
        },
    }
}

#[cfg(not(feature = "ssh"))]
async fn open_transport(profile: &ServerProfile) -> anyhow::Result<(Endpoint, Option<()>)> {
    match &profile.kind {
        ServerKind::Direct { endpoint } => Ok((endpoint.clone(), None)),
    }
}

async fn handle_update(
    ctx: &RuntimeCtx,
    client: &ManagedClient,
    profile: &mut ServerProfile,
    endpoint: &Endpoint,
    api_key: Option<&SecretString>,
    generation: u64,
    update: ClientUpdate,
) -> LoopAction {
    match update {
        ClientUpdate::Connecting { attempt } => {
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation {
                return LoopAction::Stop;
            }
            #[cfg(feature = "local-daemon")]
            let keep_starting = guard
                .local_starting_until
                .is_some_and(|until| Instant::now() < until);
            #[cfg(not(feature = "local-daemon"))]
            let keep_starting = false;
            if !guard.is_connected() && !keep_starting {
                guard.phase = ConnectionPhase::Connecting { attempt };
            }
            drop(guard);
            ctx.publish();
            LoopAction::Continue
        },
        ClientUpdate::Connected { hello } => {
            let local_setup = crate::provider::onboarding::pending(
                profile,
                endpoint,
                &profile.onboarding_marker(),
            )
            .await;
            let (selected_key, data_epoch, check_local_version) = {
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation != generation {
                    return LoopAction::Stop;
                }
                guard.phase = ConnectionPhase::Connected;
                guard.local_setup = local_setup && guard.mode.allows_local_daemon();
                guard.connected_once = true;
                guard.guest = crate::provider::guest::Guest::connected(&hello);
                #[cfg(feature = "local-daemon")]
                {
                    guard.local_starting_until = None;
                }
                guard.daemon_version = Some(hello.server.version.clone());
                guard.invalidate_data();
                let selected = guard
                    .sessions
                    .selected()
                    .unwrap_or(crate::sessions::MAIN_SESSION)
                    .to_string();
                let is_local = profile.id == crate::servers::LOCAL_ID
                    && profile.is_local()
                    && guard.mode.allows_local_daemon();
                (selected, guard.data_epoch, is_local)
            };
            ctx.publish();

            // Fetch initial sessions, models, identity, and selected history concurrently.
            let ctx_clone = ctx.clone();
            let client_clone = client.clone();
            let running_version = hello.server.version.clone();
            tokio::spawn(async move {
                fetch_initial_state(
                    ctx_clone,
                    client_clone,
                    selected_key,
                    generation,
                    data_epoch,
                    check_local_version.then_some(running_version),
                )
                .await;
            });
            LoopAction::Continue
        },
        ClientUpdate::Disconnected {
            reason,
            kind,
            retry_in,
        } => {
            {
                let mut state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.generation != generation {
                    return LoopAction::Stop;
                }
                state.guest = Default::default();
            }
            ctx.publish();
            if kind == FailureKind::Tls {
                // Reload local CA if the local daemon wrote one after initial discovery.
                #[cfg(feature = "local-daemon")]
                if profile.is_local() {
                    if let Some(reloaded) = profile.reloaded_local() {
                        *profile = reloaded.clone();
                        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.generation != generation {
                            return LoopAction::Stop;
                        }
                        guard.active = Some(reloaded);
                        drop(guard);
                        ctx.publish();
                        return LoopAction::Reconnect;
                    }
                    let starting = ctx
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .local_starting_until
                        .is_some_and(|until| Instant::now() < until);
                    if starting {
                        tokio::time::sleep(Duration::from_millis(400)).await;
                        return LoopAction::Reconnect;
                    }
                }
                if let Ok(fp) = tls::probe_fingerprint(endpoint).await {
                    let display = tls::display_fingerprint(&fp);
                    let changed =
                        matches!(profile.tls(), moltis_client::TlsTrust::Fingerprint { .. });
                    let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation != generation {
                        return LoopAction::Stop;
                    }
                    guard.phase = ConnectionPhase::UntrustedCertificate {
                        server_id: profile.id.clone(),
                        generation,
                        fingerprint: display,
                        changed,
                    };
                    drop(guard);
                    ctx.publish();
                    return LoopAction::Stop;
                }
            }

            #[cfg(feature = "local-daemon")]
            if kind == FailureKind::Unreachable && profile.is_local() {
                if let Some(reloaded) = profile.reloaded_local() {
                    *profile = reloaded.clone();
                    let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation != generation {
                        return LoopAction::Stop;
                    }
                    guard.active = Some(reloaded);
                    drop(guard);
                    ctx.publish();
                    return LoopAction::Reconnect;
                }
                let starting_until = ctx
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .local_starting_until;
                if let Some(until) = starting_until {
                    if Instant::now() < until {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        if let Some(reloaded) = profile.reloaded_local() {
                            *profile = reloaded.clone();
                            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                            if guard.generation != generation {
                                return LoopAction::Stop;
                            }
                            guard.active = Some(reloaded);
                            drop(guard);
                            ctx.publish();
                            return LoopAction::Reconnect;
                        }
                        client.reconnect_now();
                        return LoopAction::Continue;
                    }
                    let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation != generation {
                        return LoopAction::Stop;
                    }
                    guard.local_starting_until = None;
                    guard.phase = ConnectionPhase::LocalNotRunning {
                        moltis_path: find_moltis_binary(),
                        starting: false,
                        error: Some(
                            "The local Moltis service started, but did not become reachable within 45s. Check ~/.moltis/logs/ or click Retry."
                                .into(),
                        ),
                    };
                    drop(guard);
                    ctx.publish();
                    return LoopAction::Stop;
                }
                match handle_local_refused(ctx, generation).await {
                    LoopAction::Continue => {},
                    other => return other,
                }
            }

            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());

            if guard.generation != generation {
                return LoopAction::Stop;
            }
            guard.phase = ConnectionPhase::Reconnecting {
                reason,
                retry_in_ms: u64::try_from(retry_in.as_millis()).unwrap_or(3_000),
            };
            drop(guard);
            ctx.publish();
            LoopAction::Continue
        },
        ClientUpdate::AuthFailed { reason } => {
            let status = match AuthClient::new(endpoint.clone()) {
                Ok(auth) => auth.status(api_key).await.ok(),
                Err(_) => None,
            };
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation {
                return LoopAction::Stop;
            }
            #[cfg(feature = "local-daemon")]
            {
                guard.local_starting_until = None;
            }
            guard.phase = ConnectionPhase::NeedsLogin {
                reason,
                status,
                busy: false,
                error: None,
            };
            drop(guard);
            ctx.publish();
            LoopAction::AwaitLogin
        },
        ClientUpdate::Event(frame) => {
            handle_event(ctx, client, generation, &frame);
            LoopAction::Continue
        },
        ClientUpdate::Lagged(_) => {
            let (selected_key, data_epoch) = {
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation != generation {
                    return LoopAction::Stop;
                }
                guard.invalidate_data();
                let key = guard
                    .sessions
                    .selected()
                    .unwrap_or(crate::sessions::MAIN_SESSION)
                    .to_string();
                (key, guard.data_epoch)
            };
            // Invalidate pending provider forms before the asynchronous reload.
            ctx.publish();
            let ctx_clone = ctx.clone();
            let client_clone = client.clone();
            tokio::spawn(async move {
                fetch_initial_state(
                    ctx_clone,
                    client_clone,
                    selected_key,
                    generation,
                    data_epoch,
                    None,
                )
                .await;
            });
            LoopAction::Continue
        },
    }
}

#[cfg(feature = "local-daemon")]
async fn handle_local_refused(ctx: &RuntimeCtx, generation: u64) -> LoopAction {
    let (already_connected, already_auto_started, allows_local, desktop) = {
        let guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.connected_once,
            guard.auto_started,
            guard.mode.allows_local_daemon(),
            guard
                .active
                .as_ref()
                .is_some_and(|profile| profile.id == crate::servers::DESKTOP_ID),
        )
    };
    if !allows_local || already_connected {
        return LoopAction::Continue;
    }
    if !already_auto_started && let Some(action) = installed_auto_start(desktop) {
        {
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation {
                return LoopAction::Stop;
            }
            guard.auto_started = true;
            guard.local_starting_until = Some(Instant::now() + LOCAL_START_TIMEOUT);
            guard.phase = ConnectionPhase::LocalNotRunning {
                moltis_path: find_moltis_binary(),
                starting: true,
                error: None,
            };
        }
        ctx.publish();
        let outcome = tokio::task::spawn_blocking(move || match action {
            AutoStart::Desktop => {
                local_daemon::desktop_service(crate::provider::action_target::Service::Start)
            },
            AutoStart::Start(path) => local_daemon::start_installed_service(&path),
            AutoStart::Install => {
                let bundled = local_daemon::bundled_daemon()
                    .or_else(find_moltis_binary)
                    .ok_or_else(|| anyhow::anyhow!("moltis binary not found"))?;
                local_daemon::install_service(&bundled)
            },
        })
        .await;
        match outcome {
            Ok(Ok(())) => return LoopAction::Reconnect,
            Ok(Err(error)) => {
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation == generation {
                    guard.local_starting_until = None;
                    guard.phase = ConnectionPhase::LocalNotRunning {
                        moltis_path: find_moltis_binary(),
                        starting: false,
                        error: Some(format!("{error:#}")),
                    };
                }
                drop(guard);
                ctx.publish();
                return LoopAction::Stop;
            },
            Err(_) => return LoopAction::Stop,
        }
    }

    let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
    if guard.generation == generation {
        guard.phase = ConnectionPhase::LocalNotRunning {
            moltis_path: find_moltis_binary(),
            starting: false,
            error: None,
        };
    }
    drop(guard);
    ctx.publish();
    LoopAction::Stop
}

#[cfg(feature = "local-daemon")]
pub fn find_moltis_binary() -> Option<std::path::PathBuf> {
    local_daemon::find_moltis(
        local_daemon::bundled_dir().as_deref(),
        std::env::var_os("PATH"),
        moltis_config::home_dir().as_deref(),
    )
}

#[cfg(feature = "local-daemon")]
fn installed_auto_start(desktop: bool) -> Option<AutoStart> {
    if desktop {
        return Some(AutoStart::Desktop);
    }
    let home = moltis_config::home_dir()?;
    let installed = local_daemon::installed_service_binary(&home, &moltis_config::data_dir());
    let bundled = local_daemon::bundled_daemon().map(|moltis| local_daemon::service_path(&moltis));
    local_daemon::auto_start(installed.as_deref(), bundled.as_deref())
}

async fn fetch_initial_state(
    ctx: RuntimeCtx,
    client: ManagedClient,
    selected_hint: String,
    generation: u64,
    data_epoch: u64,
    local_running_version: Option<String>,
) {
    // Optional capabilities must not delay the initial transcript.
    tokio::spawn(load_reply_capabilities(
        ctx.clone(),
        client.clone(),
        generation,
        data_epoch,
    ));
    let revision = ctx
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .model_revision;
    let (sessions_res, models_res, identity_res) = tokio::join!(
        client.sessions_list(),
        client.models_list(),
        client.agent_identity(),
    );

    let selected_key = {
        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != generation || guard.data_epoch != data_epoch {
            return;
        }
        if let Ok(entries) = sessions_res {
            guard.sessions.replace(entries);
        }
        if let Ok(models) = models_res {
            guard.apply_models(revision, models);
        }
        if let Ok(identity) = identity_res {
            guard.identity = Some(identity);
        }
        guard
            .sessions
            .selected()
            .map(str::to_owned)
            .unwrap_or(selected_hint)
    };
    ctx.publish();

    load_session_history(&ctx, &client, &selected_key, generation, data_epoch).await;

    #[cfg(feature = "local-daemon")]
    if let Some(running) = local_running_version {
        let bundled_check = tokio::task::spawn_blocking(move || {
            let home = moltis_config::home_dir()?;
            let installed =
                local_daemon::installed_service_binary(&home, &moltis_config::data_dir());
            let bundled = local_daemon::bundled_daemon().map(|m| local_daemon::service_path(&m));
            let bundled_ver = local_daemon::bundled_version();
            Some(local_daemon::check_service(
                installed.as_deref(),
                bundled.as_deref(),
                Some(running.as_str()),
                bundled_ver,
            ))
        })
        .await
        .ok()
        .flatten();
        if let Some(outdated) = bundled_check {
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation == generation {
                match outdated {
                    ServiceCheck::Fine => {},
                    ServiceCheck::Reinstall => guard.reinstall = true,
                    ServiceCheck::Restart { running, bundled } => {
                        guard.outdated = Some((running, bundled))
                    },
                }
            }
            drop(guard);
            ctx.publish();
        }
    }
    #[cfg(not(feature = "local-daemon"))]
    let _ = local_running_version;
}

#[derive(serde::Deserialize)]
struct Capability {
    enabled: bool,
    #[serde(default)]
    instrumentation_active: bool,
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn load_reply_capabilities(
    ctx: RuntimeCtx,
    client: ManagedClient,
    generation: u64,
    epoch: u64,
) {
    let params = serde_json::json!({});
    let (voice, feedback) = tokio::join!(
        client.call_typed::<_, Capability>("tts.status", &params),
        client.call_typed::<_, Capability>("feedback.status", &params),
    );
    {
        let mut state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != generation || state.data_epoch != epoch {
            return;
        }
        state.voice_enabled = voice.is_ok_and(|v| v.enabled);
        state.feedback_enabled = feedback.is_ok_and(|f| f.enabled && f.instrumentation_active);
    }
    ctx.publish();
}

// Unlike chat.history, preview preserves the storage offsets across filtered
// tool messages. Request the entire history because preview indexes its slice.
#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn indexed_history(
    client: &ManagedClient,
    key: &str,
) -> moltis_client::Result<Vec<crate::transcript::HistoryRow>> {
    use crate::transcript::HistoryRow;
    let preview: moltis_client::Result<HistoryPreview> = client
        .call_typed(
            "sessions.preview",
            &serde_json::json!({"key":key,"limit":u32::MAX}),
        )
        .await;
    match preview {
        Ok(preview) => Ok(preview.into_rows()),
        Err(_) => Ok(client
            .chat_history(key)
            .await?
            .into_iter()
            .map(|message| HistoryRow {
                index: None,
                message,
            })
            .collect()),
    }
}

/// Fetch history and token context for `session_key` if not yet cached.
pub async fn load_session_history(
    ctx: &RuntimeCtx,
    client: &ManagedClient,
    session_key: &str,
    generation: u64,
    data_epoch: u64,
) {
    let request_id = {
        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != generation || guard.data_epoch != data_epoch {
            return;
        }
        guard.transcripts.begin_load(session_key)
    };
    let Some(request_id) = request_id else {
        return;
    };

    let (history_res, context_res) = tokio::join!(
        indexed_history(client, session_key),
        client.chat_context(session_key),
    );

    {
        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != generation || guard.data_epoch != data_epoch {
            return;
        }
        match history_res {
            Ok(history) => {
                guard
                    .transcripts
                    .finish_load(session_key, request_id, &history);
            },
            Err(error) => {
                crate::logging::warn!(%session_key, %error, "failed to load chat history");
                guard.transcripts.fail_load(session_key, request_id);
            },
        }
        if let Ok(context) = context_res {
            guard
                .contexts
                .insert(session_key.to_string(), context.token_usage);
        }
    }
    ctx.publish();
}

fn handle_event(ctx: &RuntimeCtx, client: &ManagedClient, generation: u64, frame: &EventFrame) {
    let Some(payload) = frame.payload.as_ref() else {
        return;
    };
    match frame.event.as_str() {
        events::CHAT => {
            let Ok(chat_event) = serde_json::from_value::<ChatEvent>(payload.clone()) else {
                return;
            };
            let is_final = matches!(chat_event.kind, ChatEventKind::Final(_));
            let session_key = chat_event.session_key.clone();
            let (unknown_session, data_epoch) = {
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation != generation {
                    return;
                }
                let (_, unknown) = guard.sessions.apply_chat_event(&chat_event);
                guard.transcripts.apply(&chat_event);
                (unknown, guard.data_epoch)
            };
            ctx.publish();

            if unknown_session {
                let ctx_clone = ctx.clone();
                let client_clone = client.clone();
                tokio::spawn(async move {
                    if let Ok(entries) = client_clone.sessions_list().await {
                        let mut guard = ctx_clone.state.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.generation == generation && guard.data_epoch == data_epoch {
                            guard.sessions.replace(entries);
                        }
                        drop(guard);
                        ctx_clone.publish();
                    }
                });
            }
            if is_final && !session_key.is_empty() {
                let ctx_clone = ctx.clone();
                let client_clone = client.clone();
                tokio::spawn(async move {
                    if let Ok(context) = client_clone.chat_context(&session_key).await {
                        let mut guard = ctx_clone.state.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.generation == generation && guard.data_epoch == data_epoch {
                            guard.contexts.insert(session_key, context.token_usage);
                        }
                        drop(guard);
                        ctx_clone.publish();
                    }
                });
            }
        },
        events::PROJECTS_CHANGED => {
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation {
                return;
            }
            guard.projects_revision += 1;
            drop(guard);
            ctx.publish();
        },
        events::SESSION => {
            if let Ok(ev) = serde_json::from_value::<SessionEvent>(payload.clone()) {
                let changed = {
                    let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation != generation {
                        return;
                    }
                    let changed = guard.sessions.apply_session_event(&ev);
                    payload
                        .get("entry")
                        .and_then(|value| serde_json::from_value(value.clone()).ok())
                        .is_some_and(|entry| guard.sessions.apply_organization(entry))
                        || changed
                };
                if changed {
                    ctx.publish();
                }
            }
        },
        events::EXEC_APPROVAL_REQUESTED => {
            if let Ok(req) = serde_json::from_value::<ExecApprovalRequest>(payload.clone()) {
                let auto_approve = {
                    let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation != generation || guard.demo {
                        return;
                    }
                    let auto = guard.auto_accept;
                    if !auto
                        && !guard
                            .approvals
                            .iter()
                            .any(|a| a.request_id == req.request_id)
                    {
                        guard.approvals.push(req.clone());
                    }
                    auto
                };
                if auto_approve {
                    let client_clone = client.clone();
                    let req_id = req.request_id;
                    tokio::spawn(async move {
                        let _ = client_clone
                            .resolve_approval(
                                &req_id,
                                moltis_client::protocol::client_api::ApprovalDecision::Approved,
                            )
                            .await;
                    });
                } else {
                    ctx.publish();
                }
            }
        },
        events::EXEC_APPROVAL_RESOLVED => {
            if let Some(request_id) = payload
                .get("requestId")
                .or_else(|| payload.get("request_id"))
                .and_then(serde_json::Value::as_str)
            {
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation != generation {
                    return;
                }
                guard.approvals.retain(|a| a.request_id != request_id);
                drop(guard);
                ctx.publish();
            }
        },
        events::MODELS_UPDATED => ctx.refresh_models(generation),
        crate::provider::external_agents::CHANGED_EVENT => {
            let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation != generation || !guard.external_agents.record(payload) {
                return;
            }
            drop(guard);
            ctx.publish();
        },
        _ => {},
    }
}

fn is_current(ctx: &RuntimeCtx, generation: u64) -> bool {
    let guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
    guard.generation == generation
}

fn client_identity() -> ClientIdentity {
    ClientIdentity {
        display_name: Some(format!("Moltis Desktop on {}", hostname())),
        ..ClientIdentity::new("moltis-desktop", env!("CARGO_PKG_VERSION"))
    }
}

pub fn hostname() -> String {
    gethostname::gethostname()
        .into_string()
        .ok()
        .map(|h| h.trim_end_matches(".local").to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this computer".into())
}

/// Timeout used for mDNS discovery scans.
pub const MDNS_SCAN_DURATION: Duration = Duration::from_secs(3);

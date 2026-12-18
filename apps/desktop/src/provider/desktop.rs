use std::sync::{Arc, Mutex};

use {
    moltis_client::{
        Endpoint, SecretString, TlsTrust,
        api::Rpc,
        auth::AuthClient,
        protocol::client_api::{ApprovalDecision, ChatSendParams, methods},
    },
    moonframe::{AsyncNative, Data, Handle},
    serde_json::{Value, json},
};

#[cfg(feature = "local-daemon")]
use crate::provider::action_target::Service;

use crate::{
    chat_view::tool_output_page,
    data_conv::{data_to_json, json_to_data},
    keychain,
    mode::AppMode,
    provider::{
        action_target::Target,
        connection::{self, ConnectionTask, RuntimeCtx},
        demo, http,
        state::{ConnectionPhase, ProviderState},
    },
    servers::ServerProfile,
    sessions::{MAIN_SESSION, new_session_key},
};

/// Scopes minted when signing in from Moltis Desktop (full parity with Web UI).
const FULL_DESKTOP_SCOPES: &[&str] = &[
    "operator.read",
    "operator.write",
    "operator.approvals",
    "operator.admin",
];

/// Native async Moonframe provider for Moltis (`app.moltis`, `provider:moltis`).
pub struct MoltisProvider {
    state: Arc<Mutex<ProviderState>>,
    client: Arc<Mutex<Option<moltis_client::ManagedClient>>>,
    demo: Arc<Mutex<demo::DemoBackend>>,
    task: Option<ConnectionTask>,
    playback: crate::provider::voice::Playback,
    guest_serial: Arc<tokio::sync::Semaphore>,
}

impl MoltisProvider {
    #[must_use]
    pub fn new(mode: AppMode) -> Self {
        Self {
            state: Arc::new(Mutex::new(ProviderState::new(mode))),
            client: Arc::new(Mutex::new(None)),
            demo: Arc::new(Mutex::new(demo::DemoBackend::new())),
            task: None,
            playback: Default::default(),
            guest_serial: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    fn is_demo(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).demo
    }

    fn enter_demo(&mut self, host: &Handle) {
        self.task = None;
        *self.demo.lock().unwrap_or_else(|e| e.into_inner()) = demo::DemoBackend::new();
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(client) = self.client.lock().unwrap_or_else(|e| e.into_inner()).take() {
                client.shutdown();
            }
            demo::DemoBackend::seed_provider_state(&mut guard);
        }
        self.publish(host);
    }

    fn exit_demo(&mut self, host: &Handle) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.demo {
                return;
            }
            guard.demo = false;
            guard.reset_for_server_switch();
        }
        self.start_connection(host);
    }

    fn ctx(&self, host: &Handle) -> RuntimeCtx {
        RuntimeCtx {
            state: Arc::clone(&self.state),
            client: Arc::clone(&self.client),
            host: host.clone(),
        }
    }

    fn publish(&self, host: &Handle) {
        let snapshot = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.snapshot()
        };
        host.publish_json(&snapshot);
    }

    fn start_connection(&mut self, host: &Handle) {
        self.task = None;
        let (profile, generation) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.generation += 1;
            if let Some(client) = self.client.lock().unwrap_or_else(|e| e.into_inner()).take() {
                client.shutdown();
            }
            guard.endpoint = None;
            guard.api_key = None;
            guard.phase = ConnectionPhase::Connecting { attempt: 1 };
            let Some(profile) = guard.active.clone() else {
                guard.phase = ConnectionPhase::Onboarding;
                drop(guard);
                self.publish(host);
                return;
            };
            (profile, guard.generation)
        };
        self.task = Some(connection::spawn(self.ctx(host), profile, generation));
    }

    fn reply_json(host: &Handle, to: &str, payload: &Value) {
        host.send(to, json_to_data(payload));
    }

    fn active_session_key(&self, requested: Option<&str>) -> String {
        if let Some(key) = requested.filter(|s| !s.is_empty()) {
            return key.to_string();
        }
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .sessions
            .selected()
            .unwrap_or(MAIN_SESSION)
            .to_string()
    }

    async fn handle_prompt(&mut self, host: &Handle, from: &str, msg: &Value) {
        let reply_id = msg.get("id").cloned();
        let prompt = msg
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let chat_key = self.active_session_key(msg.get("chat").and_then(Value::as_str));

        // Handle slash commands locally or via RPC.
        if let Some(rest) = prompt.strip_prefix('/') {
            let cmd = rest.split_whitespace().next().unwrap_or_default();
            match cmd {
                "new" => {
                    self.create_new_session(host);
                    self.send_ok_reply(host, from, reply_id);
                    return;
                },
                "abort" => {
                    self.handle_abort(host, &chat_key).await;
                    self.send_ok_reply(host, from, reply_id);
                    return;
                },
                "clear" => {
                    let res = self
                        .rpc_call("chat.clear", json!({ "sessionKey": chat_key }))
                        .await;
                    self.send_rpc_reply(host, from, reply_id, res);
                    return;
                },
                "compact" => {
                    let res = self
                        .rpc_call("chat.compact", json!({ "sessionKey": chat_key }))
                        .await;
                    self.send_rpc_reply(host, from, reply_id, res);
                    return;
                },
                "context" => {
                    if let Some(client) = self.ctx(host).live_client()
                        && let Ok(context) = client.chat_context(&chat_key).await
                    {
                        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                        guard.contexts.insert(chat_key, context.token_usage);
                        drop(guard);
                        self.publish(host);
                    }
                    self.send_ok_reply(host, from, reply_id);
                    return;
                },
                "models" => {
                    let generation = self
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .generation;
                    self.ctx(host).refresh_models(generation);
                    self.send_ok_reply(host, from, reply_id);
                    return;
                },
                _ => {},
            }
        }

        let demo_generation = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.demo.then_some(guard.generation)
        };
        if let Some(generation) = demo_generation {
            demo::spawn_demo_chat_turn(
                Arc::clone(&self.state),
                host.clone(),
                generation,
                chat_key,
                prompt,
            );
            self.send_ok_reply(host, from, reply_id);
            return;
        }

        let Some(client) = self.ctx(host).live_client() else {
            self.send_err_reply(host, from, reply_id, "Not connected to a Moltis daemon");
            return;
        };

        let (model, seq) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.seq += 1;
            (guard.active_model.clone(), guard.seq)
        };

        let params = ChatSendParams {
            rich_replies: true,
            text: prompt,
            session_key: Some(chat_key),
            model,
            seq: Some(seq),
        };
        match client.chat_send(&params).await {
            Ok(_) => self.send_ok_reply(host, from, reply_id),
            Err(error) => self.send_err_reply(host, from, reply_id, &error.to_string()),
        }
    }

    async fn handle_abort(&self, host: &Handle, chat_key: &str) {
        if let Some(client) = self.ctx(host).live_client() {
            let _ = client.chat_abort(chat_key).await;
        }
    }

    fn create_new_session(&self, host: &Handle) {
        let key = new_session_key();
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.sessions.insert_draft(&key);
        guard.transcripts.insert_draft(&key);
        drop(guard);
        self.publish(host);
    }

    async fn select_session(&self, host: &Handle, key: &str) {
        let (changed, generation, data_epoch) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let changed = guard.sessions.select(key);
            (changed, guard.generation, guard.data_epoch)
        };
        if changed {
            self.publish(host);
        }
        if let Some(client) = self.ctx(host).live_client() {
            connection::load_session_history(&self.ctx(host), &client, key, generation, data_epoch)
                .await;
        }
    }

    async fn delete_session(&self, host: &Handle, key: &str) {
        if self.is_demo() {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let remaining: Vec<_> = guard
                .sessions
                .entries()
                .iter()
                .filter(|s| s.key != key)
                .cloned()
                .collect();
            guard.sessions.replace(remaining);
            drop(guard);
            self.publish(host);
            return;
        }
        if let Some(client) = self.ctx(host).live_client() {
            let _ = client
                .call(methods::SESSIONS_DELETE, json!({ "sessionKey": key }))
                .await;
            if let Ok(entries) = client.sessions_list().await {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.replace(entries);
                drop(guard);
                self.publish(host);
            }
        }
    }

    async fn handle_tool_output(&self, host: &Handle, from: &str, msg: &Value) {
        let Some(reply_id) = msg.get("id") else {
            return;
        };
        let key = msg
            .get("tool_output")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let page = msg
            .get("page")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let chat_key = self.active_session_key(msg.get("chat").and_then(Value::as_str));

        let result = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .transcripts
                .get(&chat_key)
                .and_then(|t| tool_output_page(t, key, page))
        };
        match result {
            Some((text, more)) => {
                Self::reply_json(
                    host,
                    from,
                    &json!({
                        "reply": reply_id,
                        "ok": true,
                        "text": text,
                        "more": more,
                    }),
                );
            },
            None => {
                Self::reply_json(
                    host,
                    from,
                    &json!({
                        "reply": reply_id,
                        "ok": false,
                        "error": "Tool output is no longer available",
                    }),
                );
            },
        }
    }

    async fn handle_approval(&self, host: &Handle, msg: &Value) {
        let Some(request_id) = msg.get("permission").and_then(Value::as_str) else {
            return;
        };
        if !self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .approvals
            .iter()
            .any(|a| a.request_id == request_id)
        {
            return;
        }
        let decision = match msg.get("option").and_then(Value::as_str) {
            Some("approved") => ApprovalDecision::Approved,
            _ => ApprovalDecision::Denied,
        };
        if self.is_demo() {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.approvals.retain(|a| a.request_id != request_id);
            drop(guard);
            self.publish(host);
            return;
        }
        if let Some(client) = self.ctx(host).live_client()
            && client.resolve_approval(request_id, decision).await.is_ok()
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.approvals.retain(|a| a.request_id != request_id);
            drop(guard);
            self.publish(host);
        }
    }

    fn select_server(&mut self, host: &Handle, id: &str) -> anyhow::Result<()> {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let found = if crate::servers::builtin(id) {
                #[cfg(feature = "local-daemon")]
                {
                    if guard.mode.allows_local_daemon() {
                        ServerProfile::discover(id)
                    } else {
                        None
                    }
                }
                #[cfg(not(feature = "local-daemon"))]
                {
                    None
                }
            } else {
                guard.store.get(id).cloned()
            };
            let profile = found.ok_or_else(|| anyhow::anyhow!("Server is no longer available."))?;
            guard.store.select(&profile.id)?;
            guard.demo = false;
            guard.reset_for_server_switch();
            guard.active = Some(profile);
        }
        self.start_connection(host);
        Ok(())
    }

    #[cfg(feature = "ssh")]
    async fn add_ssh_server(&mut self, spec: &Value) -> anyhow::Result<()> {
        let request: crate::servers::SshRequest = serde_json::from_value(spec.clone())?;
        let path = crate::servers::ServerStore::default_path()
            .ok_or_else(|| anyhow::anyhow!("Desktop config directory unavailable"))?;
        let handoff = request.connect(path, keychain::store_api_key).await?;
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let profile = handoff.apply(&mut guard.store)?;
        guard.reset_for_server_switch();
        guard.active = Some(profile);
        Ok(())
    }

    async fn add_server(&mut self, host: &Handle, from: &str, msg: &Value) {
        let reply_id = msg.get("id").cloned();
        let spec = msg.get("add_server").unwrap_or(msg);
        let kind = spec.get("kind").and_then(Value::as_str).unwrap_or("direct");
        let result = match kind {
            #[cfg(feature = "ssh")]
            "ssh" | "private_ssh" => self.add_ssh_server(spec).await,
            "direct" => self.add_direct_server(spec),
            other => Err(anyhow::anyhow!("unsupported server kind: {other}")),
        };
        match result {
            Ok(()) => {
                self.start_connection(host);
                self.send_ok_reply(host, from, reply_id);
            },
            Err(error) => {
                self.publish(host);
                self.send_err_reply(host, from, reply_id, &error.to_string());
            },
        }
    }

    fn add_direct_server(&mut self, spec: &Value) -> anyhow::Result<()> {
        let url = spec
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let endpoint = Endpoint::parse(url, TlsTrust::System)?;
        let name = spec
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| endpoint.host())
            .to_owned();
        let profile = ServerProfile::direct(name, endpoint);
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.store.add_and_select(&profile)?;
        guard.reset_for_server_switch();
        guard.active = Some(profile);
        Ok(())
    }

    fn remove_server(&mut self, host: &Handle, id: &str) -> anyhow::Result<()> {
        let (was_active, profile) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let profile = guard
                .store
                .get(id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Server is no longer available."))?;
            guard.store.remove(&profile)?;
            let was_active = guard.active.as_ref().is_some_and(|p| p.id == id);
            if was_active {
                guard.reset_for_server_switch();
                guard.active = None;
                guard.phase = ConnectionPhase::Onboarding;
            }
            (was_active, profile)
        };
        let deletion = keychain::delete_api_key(&profile);
        if was_active {
            self.start_connection(host);
        }
        deletion
            .map_err(|_| anyhow::anyhow!("Server removed, but its saved key could not be deleted."))
    }

    fn trust_certificate(
        &mut self,
        host: &Handle,
        fingerprint: &str,
        server_id: &str,
        generation: u64,
    ) {
        let updated = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.certificate_prompt_matches(server_id, generation, fingerprint) {
                return;
            }
            let Some(profile) = guard.active.clone().filter(|p| p.id == server_id) else {
                return;
            };
            match guard.store.trust(&profile, TlsTrust::Fingerprint {
                sha256: moltis_client::tls::normalize_fingerprint(fingerprint),
            }) {
                Ok(updated) => {
                    guard.active = Some(updated);
                    true
                },
                Err(error) => {
                    guard.phase = ConnectionPhase::Failed {
                        reason: error.to_string(),
                    };
                    false
                },
            }
        };
        if updated {
            self.start_connection(host);
        } else {
            self.publish(host);
        }
    }

    fn action_target(state: &ProviderState) -> Target<'_> {
        Target {
            server: if state.demo {
                Some(demo::DEMO_SERVER_ID)
            } else {
                state.active.as_ref().map(|profile| profile.id.as_str())
            },
            generation: state.generation,
            demo: state.demo,
        }
    }

    async fn login_password(&mut self, host: &Handle, password: &str) {
        let (profile, endpoint) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let ConnectionPhase::NeedsLogin { busy, error, .. } = &mut guard.phase {
                *busy = true;
                *error = None;
            }
            (guard.active.clone(), guard.endpoint.clone())
        };
        self.publish(host);

        let (Some(profile), Some(endpoint)) = (profile, endpoint) else {
            return;
        };
        let label = format!("Moltis Desktop ({})", connection::hostname());
        let secret = SecretString::new(password.to_string());
        let result = async {
            let auth = AuthClient::new(endpoint)?;
            let session = auth.login(&secret).await?;
            let key = auth
                .create_api_key(&session, &label, FULL_DESKTOP_SCOPES)
                .await;
            let _ = auth.logout(&session).await;
            key
        }
        .await;

        match result {
            Ok(api_key) => {
                if let Err(error) = keychain::store_api_key(&profile, &api_key) {
                    let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    if let ConnectionPhase::NeedsLogin { busy, error: e, .. } = &mut guard.phase {
                        *busy = false;
                        *e = Some(format!("Could not save key to keychain: {error}"));
                    }
                    drop(guard);
                    self.publish(host);
                    return;
                }
                self.start_connection(host);
            },
            Err(error) => {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if let ConnectionPhase::NeedsLogin { busy, error: e, .. } = &mut guard.phase {
                    *busy = false;
                    *e = Some(error.to_string());
                }
                drop(guard);
                self.publish(host);
            },
        }
    }

    fn login_api_key(&mut self, host: &Handle, api_key: &str) {
        let trimmed = api_key.trim();
        if trimmed.is_empty() {
            return;
        }
        let profile = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.active.clone()
        };
        let Some(profile) = profile else {
            return;
        };
        if let Err(error) = keychain::store_api_key(&profile, &SecretString::new(trimmed.into())) {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let ConnectionPhase::NeedsLogin { error: e, .. } = &mut guard.phase {
                *e = Some(format!("Could not save key to keychain: {error}"));
            }
            drop(guard);
            self.publish(host);
            return;
        }
        self.start_connection(host);
    }

    fn sign_out(&mut self, host: &Handle) {
        let profile = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.active.clone()
        };
        if let Some(profile) = profile {
            let _ = keychain::delete_api_key(&profile);
            self.start_connection(host);
        }
    }

    #[cfg(feature = "local-daemon")]
    async fn handle_local_daemon_action(
        &mut self,
        host: &Handle,
        message: &serde_json::Map<String, Value>,
    ) {
        let (current_action, desktop) = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.mode.allows_local_daemon() {
                return;
            }
            (
                Self::action_target(&state).service(
                    message,
                    state.active.as_ref().is_some_and(ServerProfile::is_local),
                    matches!(state.phase, ConnectionPhase::Onboarding),
                ),
                state
                    .active
                    .as_ref()
                    .is_some_and(|profile| profile.id == crate::servers::DESKTOP_ID),
            )
        };
        let Some(action) = current_action else {
            return;
        };
        let Some(moltis) = connection::find_moltis_binary() else {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.phase = ConnectionPhase::LocalNotRunning {
                moltis_path: None,
                starting: false,
                error: Some(
                    "Could not find the `moltis` binary on this computer. Install moltis or connect to a remote server."
                        .into(),
                ),
            };
            drop(guard);
            self.publish(host);
            return;
        };
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.phase = ConnectionPhase::LocalNotRunning {
                moltis_path: Some(moltis.clone()),
                starting: true,
                error: None,
            };
        }
        self.publish(host);

        let outcome = tokio::task::spawn_blocking(move || match action {
            _ if desktop => crate::local_daemon::desktop_service(action),
            Service::Install => crate::local_daemon::install_service(&moltis),
            Service::Restart => crate::local_daemon::restart_service(&moltis),
            Service::Stop => crate::local_daemon::stop_service(&moltis),
            Service::Start => crate::local_daemon::start_installed_service(&moltis)
                .or_else(|_| crate::local_daemon::install_service(&moltis)),
        })
        .await;

        if !Self::action_target(&self.state.lock().unwrap_or_else(|e| e.into_inner()))
            .matches(message)
        {
            return;
        }
        match outcome {
            Ok(Ok(())) => {
                if action == Service::Stop {
                    self.task = None;
                    if let Some(client) =
                        self.client.lock().unwrap_or_else(|e| e.into_inner()).take()
                    {
                        client.shutdown();
                    }
                    let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.phase = ConnectionPhase::LocalNotRunning {
                        moltis_path: connection::find_moltis_binary(),
                        starting: false,
                        error: None,
                    };
                    drop(guard);
                    self.publish(host);
                    return;
                }
                // Reload local profile and hold a startup grace window while
                // launchd/systemd boots `moltis`, writes `moltis.toml` (random
                // port), and generates `certs/ca.pem`.
                {
                    let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.demo = false;
                    guard.auto_started = true;
                    guard.local_starting_until =
                        Some(std::time::Instant::now() + connection::LOCAL_START_TIMEOUT);
                    let id = if desktop {
                        crate::servers::DESKTOP_ID
                    } else {
                        crate::servers::LOCAL_ID
                    };
                    if let Some(local) = ServerProfile::discover(id) {
                        if let Err(error) = guard.store.select(id) {
                            guard.phase = ConnectionPhase::Failed {
                                reason: error.to_string(),
                            };
                            drop(guard);
                            self.publish(host);
                            return;
                        }
                        guard.active = Some(local);
                    }
                    guard.reinstall = false;
                    guard.outdated = None;
                }
                self.start_connection(host);
            },
            Ok(Err(error)) => {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.phase = ConnectionPhase::LocalNotRunning {
                    moltis_path: connection::find_moltis_binary(),
                    starting: false,
                    error: Some(format!("{error:#}")),
                };
                drop(guard);
                self.publish(host);
            },
            Err(error) => {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.phase = ConnectionPhase::LocalNotRunning {
                    moltis_path: connection::find_moltis_binary(),
                    starting: false,
                    error: Some(error.to_string()),
                };
                drop(guard);
                self.publish(host);
            },
        }
    }

    #[cfg(feature = "mdns")]
    fn scan_nearby(&self, host: &Handle) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.scanning_nearby {
                return;
            }
            guard.scanning_nearby = true;
        }
        self.publish(host);

        let ctx = self.ctx(host);
        tokio::spawn(async move {
            let found = moltis_client::mdns::browse(connection::MDNS_SCAN_DURATION)
                .await
                .unwrap_or_default();
            let nearby: Vec<crate::provider::state::NearbyServer> = found
                .into_iter()
                .filter_map(|d| {
                    let ep = d.endpoint()?;
                    Some(crate::provider::state::NearbyServer {
                        name: d.name,
                        hostname: d.hostname,
                        version: d.version,
                        port: d.port,
                        url: ep.to_string(),
                    })
                })
                .collect();
            {
                let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.nearby = nearby;
                guard.scanning_nearby = false;
            }
            ctx.publish();
        });
    }

    async fn rpc_call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        if self.is_demo() {
            let mut demo = self.demo.lock().unwrap_or_else(|e| e.into_inner());
            return demo
                .handle_rpc(&self.state, method, &params)
                .map_err(|e| anyhow::anyhow!(e));
        }
        let client = self
            .client
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Not connected to a Moltis daemon"))?;
        Ok(client.call(method, params).await?)
    }

    fn handle_generic_rpc(&self, host: &Handle, from: &str, msg: &Value) {
        let Some(reply_id) = msg.get("id").cloned() else {
            return;
        };
        let method = msg
            .get("rpc")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if method.starts_with("guest.") || method == "sessions.switch" {
            self.send_err_reply(
                host,
                from,
                Some(reply_id),
                "Use the session-bound guest controls",
            );
            return;
        }
        let mut params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
        if method == "projects.upsert"
            && let Some(project) = params.as_object_mut()
        {
            let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
            let now = Value::from(i64::try_from(now).unwrap_or_default());
            project.insert("updated_at".into(), now.clone());
            project.entry("created_at").or_insert(now);
        }
        if let Some(text) = msg.get("json_params").and_then(Value::as_str) {
            match serde_json::from_str::<serde_json::Map<String, Value>>(text) {
                Ok(mut fields) => {
                    if let Some(form) = params.as_object() {
                        fields.extend(form.clone());
                    }
                    params = Value::Object(fields);
                },
                Err(error) => {
                    self.send_err_reply(
                        host,
                        from,
                        Some(reply_id),
                        &format!("Invalid connection fields: {error}"),
                    );
                    return;
                },
            }
        }
        // Optional `json_field = { key = "config", text = "{...}" }` lets Luau mods
        // offer an Advanced JSON escape hatch (e.g. Channels, Connectors) with
        // real JSON parsing & validation on the Rust side.
        if let Some(jf) = msg.get("json_field")
            && let Some(key) = jf.get("key").and_then(Value::as_str)
            && let Some(text) = jf.get("text").and_then(Value::as_str)
        {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(parsed) => {
                        if let Some(obj) = params.as_object_mut() {
                            match (obj.get_mut(key), parsed) {
                                (Some(Value::Object(existing)), Value::Object(extra)) => {
                                    for (k, v) in extra {
                                        existing.insert(k, v);
                                    }
                                },
                                (_, parsed) => {
                                    obj.insert(key.to_string(), parsed);
                                },
                            }
                        }
                    },
                    Err(error) => {
                        let payload = json!({
                            "reply": reply_id,
                            "ok": false,
                            "error": format!("Invalid JSON in `{key}`: {error}"),
                        });
                        host.send(from, json_to_data(&payload));
                        return;
                    },
                }
            }
        }
        // Validate the target under the same lock used to capture the client.
        // A deferred settings message must never follow the active profile.
        let state = Arc::clone(&self.state);
        let (generation, epoch, demo, client) = {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(target) = msg.get("knowledge_target")
                && (!guard.is_connected()
                    || guard.demo
                    || !super::knowledge::matches_target(
                        target,
                        guard.generation,
                        guard.data_epoch,
                    ))
            {
                Self::reply_json(
                    host,
                    from,
                    &json!({"reply":reply_id, "ok":false, "error":"Server changed. Review again."}),
                );
                return;
            }
            if matches!(from, "providers" | "onboarding")
                && (!guard.is_connected()
                    || (from == "onboarding" && !guard.local_setup)
                    || !msg.as_object().is_some_and(|obj| {
                        Self::action_target(&guard).provider(obj, guard.data_epoch)
                    }))
            {
                return;
            }
            (
                guard.generation,
                guard.data_epoch,
                guard.demo,
                self.ctx(host).live_client(),
            )
        };
        if demo {
            let result = {
                let mut demo = self.demo.lock().unwrap_or_else(|e| e.into_inner());
                demo.handle_rpc(&self.state, &method, &params)
            };
            if matches!(
                method.as_str(),
                "sessions.patch"
                    | "sessions.organize"
                    | "sessions.fork"
                    | "chat.clear"
                    | "agents.set_session"
            ) {
                self.publish(host);
            }
            let payload = match result {
                Ok(data) => json!({ "reply": reply_id, "ok": true, "data": data }),
                Err(error) => json!({ "reply": reply_id, "ok": false, "error": error }),
            };
            host.send(from, json_to_data(&payload));
            return;
        }
        let host = host.clone();
        let origin = host.origin();
        let to = from.to_string();
        tokio::spawn(async move {
            if matches!(to.as_str(), "providers" | "onboarding") {
                let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.generation != generation
                    || (to == "onboarding" && !guard.local_setup)
                    || guard.data_epoch != epoch
                    || !guard.is_connected()
                {
                    return;
                }
            }
            let payload = match client {
                Some(client) => match client.call(&method, params).await {
                    Ok(data) => json!({ "reply": reply_id, "ok": true, "data": data }),
                    Err(error) => {
                        json!({ "reply": reply_id, "ok": false, "error": error.to_string() })
                    },
                },
                None => json!({
                    "reply": reply_id,
                    "ok": false,
                    "error": "Not connected to a Moltis daemon",
                }),
            };
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation == generation
                && (!matches!(to.as_str(), "providers" | "onboarding") || guard.data_epoch == epoch)
            {
                host.send_to_origin(origin, &to, json_to_data(&payload));
            }
        });
    }

    fn handle_generic_http(&self, host: &Handle, from: &str, msg: &Value) {
        let Some(reply_id) = msg.get("id").cloned() else {
            return;
        };
        let Some(spec) = msg.get("http") else {
            return;
        };
        let method = spec
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_string();
        let path = spec
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("/health")
            .to_string();
        let body = spec.get("body").cloned();
        if self.is_demo() {
            let (status, data) = {
                let mut demo = self.demo.lock().unwrap_or_else(|e| e.into_inner());
                demo.handle_http(&method, &path, body.as_ref())
            };
            let payload = json!({
                "reply": reply_id,
                "ok": (200..300).contains(&status),
                "status": status,
                "data": data,
            });
            host.send(from, json_to_data(&payload));
            return;
        }
        let state = Arc::clone(&self.state);
        let (generation, epoch, endpoint, api_key) = {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if from == "onboarding"
                && (!guard.local_setup
                    || !guard.is_connected()
                    || !msg.as_object().is_some_and(|obj| {
                        Self::action_target(&guard).provider(obj, guard.data_epoch)
                    }))
            {
                return;
            }
            (
                guard.generation,
                guard.data_epoch,
                guard.endpoint.clone(),
                guard.api_key.clone(),
            )
        };
        let host = host.clone();
        let origin = host.origin();
        let to = from.to_string();
        tokio::spawn(async move {
            let payload = match endpoint {
                Some(endpoint) => {
                    match http::request(&endpoint, api_key.as_ref(), &method, &path, body.as_ref())
                        .await
                    {
                        Ok(reply) => json!({
                            "reply": reply_id,
                            "ok": (200..300).contains(&reply.status),
                            "status": reply.status,
                            "data": reply.body,
                        }),
                        Err(error) => {
                            json!({ "reply": reply_id, "ok": false, "error": error.to_string() })
                        },
                    }
                },
                None => json!({
                    "reply": reply_id,
                    "ok": false,
                    "error": "Not connected to a Moltis daemon",
                }),
            };
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation == generation
                && (to != "onboarding" || (guard.local_setup && guard.data_epoch == epoch))
            {
                host.send_to_origin(origin, &to, json_to_data(&payload));
            }
        });
    }

    fn send_ok_reply(&self, host: &Handle, from: &str, reply_id: Option<Value>) {
        if let Some(id) = reply_id {
            Self::reply_json(host, from, &json!({ "reply": id, "ok": true }));
        }
    }

    fn send_err_reply(&self, host: &Handle, from: &str, reply_id: Option<Value>, error: &str) {
        if let Some(id) = reply_id {
            Self::reply_json(
                host,
                from,
                &json!({ "reply": id, "ok": false, "error": error }),
            );
        }
    }

    fn send_rpc_reply(
        &self,
        host: &Handle,
        from: &str,
        reply_id: Option<Value>,
        res: anyhow::Result<Value>,
    ) {
        if let Some(id) = reply_id {
            match res {
                Ok(data) => {
                    Self::reply_json(
                        host,
                        from,
                        &json!({ "reply": id, "ok": true, "data": data }),
                    );
                },
                Err(error) => {
                    Self::reply_json(
                        host,
                        from,
                        &json!({ "reply": id, "ok": false, "error": error.to_string() }),
                    );
                },
            }
        }
    }
}

impl AsyncNative for MoltisProvider {
    async fn start(&mut self, host: &Handle) -> Result<(), String> {
        if demo::demo_env_enabled() {
            self.enter_demo(host);
        } else {
            self.publish(host);
            self.start_connection(host);
        }
        Ok(())
    }

    async fn tick(&mut self, host: &Handle) {
        // Periodic lightweight heartbeat: refresh session list when connected.
        if let Some(client) = self.ctx(host).live_client()
            && let Ok(entries) = client.sessions_list().await
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.sessions.replace(entries);
            drop(guard);
            self.publish(host);
        }
    }

    async fn receive(&mut self, host: &Handle, from: &str, message: Data) {
        let msg = data_to_json(&message);
        let Some(obj) = msg.as_object() else {
            return;
        };

        if let Some(expected) = obj.get("expected_generation").and_then(Value::as_u64) {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != expected
                || obj.get("reply_epoch").is_some_and(|epoch| {
                    epoch.as_u64() != Some(state.data_epoch)
                        || !state.is_connected()
                        || obj.get("chat").and_then(Value::as_str)
                            != Some(state.sessions.selected().unwrap_or(MAIN_SESSION))
                })
            {
                return;
            }
        }
        if from == "chat" && obj.contains_key("knowledge_draft") {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let draft = super::knowledge::draft(&state, msg["knowledge_draft"].as_str());
            Self::reply_json(
                host,
                from,
                &json!({"reply":"knowledge-draft", "draft": draft}),
            );
            return;
        }
        if let Some(source) = msg["knowledge_source"].as_str() {
            let session = {
                let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                super::knowledge::resolve(&state, source)
            };
            if let Some(key) = session {
                self.select_session(host, &key).await;
                host.send("shell", json_to_data(&json!({"page":"chat"})));
            } else {
                Self::reply_json(
                    host,
                    from,
                    &json!({"reply":"missing-source", "ok":false, "error":"Select the original server and check that the conversation still exists."}),
                );
            }
            return;
        }
        if obj.contains_key("knowledge_review") {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let server = state
                .active
                .as_ref()
                .filter(|_| state.is_connected() && !state.demo);
            host.send_to_origin(
                host.origin(),
                from,
                json_to_data(&json!({
                    "reply":"knowledge-review", "server":server.map(|s| &s.name),
                    "generation":state.generation, "epoch":state.data_epoch, "key":new_session_key()
                })),
            );
            return;
        }
        if let Some(prompt) = msg["knowledge_prompt"].as_str() {
            self.handle_generic_rpc(host, from, &super::knowledge::prompt_request(&msg, prompt));
            return;
        }
        if obj.contains_key("voice") {
            let ctx = self.ctx(host);
            self.playback.receive(ctx, from, &msg);
            return;
        }
        if from == "chat"
            && let Some(link) = obj.get("action_link")
        {
            let url = link.get("url").and_then(Value::as_str).unwrap_or_default();
            let valid = link.get("expires").is_none_or(|v| {
                v.as_i64()
                    .is_some_and(|end| end > time::OffsetDateTime::now_utc().unix_timestamp())
            });
            if valid && crate::rich_reply::web_link(url) {
                host.send(from, json_to_data(&json!({"msg":"open-link", "url":url})));
            } else {
                host.send(from, json_to_data(&json!({"msg":"expired-link"})));
            }
            return;
        }
        if let Some(command) = obj.get("guest") {
            if from == "chat" {
                crate::provider::guest::receive(
                    self.ctx(host),
                    command.clone(),
                    Arc::clone(&self.guest_serial),
                );
            }
            return;
        }
        if from == "onboarding" && obj.contains_key("finish_setup") {
            crate::provider::onboarding::finish(self.ctx(host), obj).await;
            return;
        }
        // 1. Agent-chat component messages
        if obj.contains_key("prompt") {
            self.handle_prompt(host, from, &msg).await;
            return;
        }
        if let Some(chat_id) = obj.get("cancel").and_then(Value::as_str) {
            self.handle_abort(host, chat_id).await;
            return;
        }
        if obj.contains_key("tool_output") {
            self.handle_tool_output(host, from, &msg).await;
            return;
        }
        if matches!(from, "providers" | "onboarding")
            && obj.get("refresh_models") == Some(&Value::Bool(true))
        {
            let generation = {
                let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !Self::action_target(&guard).provider(obj, guard.data_epoch) {
                    return;
                }
                guard.generation
            };
            self.ctx(host).refresh_models(generation);
            return;
        }
        if obj.contains_key("answer") && obj.contains_key("permission") {
            self.handle_approval(host, &msg).await;
            return;
        }
        if let (Some(chat), Some(agent)) = (
            obj.get("chat").and_then(Value::as_str),
            obj.get("agent").and_then(Value::as_str),
        ) {
            // The owning chat mod refreshes the session list after a successful switch.
            self.handle_generic_rpc(
                host,
                "chat",
                &json!({
                    "rpc": "agents.set_session",
                    "params": { "session_key": chat, "agent_id": agent },
                    "id": "chat-set-agent",
                }),
            );
            return;
        }
        if let Some(setting) = obj.get("setting").and_then(Value::as_str) {
            if matches!(setting, "model" | "effort")
                && let Some(model) = obj.get("value").and_then(Value::as_str)
            {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.active_model = Some(model.to_string());
                drop(guard);
                self.publish(host);
            }
            return;
        }
        if let Some(auto) = obj.get("auto_accept").and_then(Value::as_bool) {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.auto_accept = auto;
            drop(guard);
            self.publish(host);
            return;
        }
        if let Some(chat_id) = obj.get("focus").and_then(Value::as_str) {
            self.select_session(host, chat_id).await;
            return;
        }

        // 2. Session management
        if let Some(key) = obj.get("select_session").and_then(Value::as_str) {
            self.select_session(host, key).await;
            return;
        }
        if obj.get("new_session").and_then(Value::as_bool) == Some(true) {
            self.create_new_session(host);
            return;
        }
        if let Some(key) = obj.get("delete_session").and_then(Value::as_str) {
            self.delete_session(host, key).await;
            return;
        }
        if obj.get("refresh_sessions").and_then(Value::as_bool) == Some(true) {
            if let Some(client) = self.ctx(host).live_client()
                && let Ok(entries) = client.sessions_list().await
            {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.replace(entries);
                drop(guard);
                self.publish(host);
            }
            return;
        }

        // 3. Server, mode, auth & local daemon management
        if obj.get("enter_demo").and_then(Value::as_bool) == Some(true) {
            self.enter_demo(host);
            return;
        }
        if obj.get("exit_demo").and_then(Value::as_bool) == Some(true) {
            self.exit_demo(host);
            return;
        }
        if obj.get("select_server").and_then(Value::as_str) == Some(crate::servers::DESKTOP_ID) {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            // A new profile must be requested from the classic installation
            // that displayed the setup choice, even when already signed in.
            let setup = (if state.is_connected() {
                from == "servers"
            } else {
                from == "chat"
            }) && state.can_start_desktop()
                && Self::action_target(&state).matches(obj);
            let from_servers =
                from == "servers" && crate::servers::desktop_dir().join("moltis.toml").is_file();
            if !setup && !from_servers {
                return;
            }
        }
        let mutation = if let Some(id) = obj.get("select_server").and_then(Value::as_str) {
            if id == demo::DEMO_SERVER_ID {
                self.enter_demo(host);
                Some(Ok(()))
            } else {
                Some(self.select_server(host, id))
            }
        } else {
            obj.get("remove_server")
                .and_then(Value::as_str)
                .map(|id| self.remove_server(host, id))
        };
        if let Some(result) = mutation {
            if let Err(error) = &result
                && from == "chat"
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if let ConnectionPhase::NeedsLogin { error: problem, .. } = &mut state.phase {
                    *problem = Some(error.to_string());
                }
            }
            self.publish(host);
            let reply_id = obj.get("id").cloned();
            match result {
                Ok(()) => self.send_ok_reply(host, from, reply_id),
                Err(error) => self.send_err_reply(host, from, reply_id, &error.to_string()),
            }
            return;
        }
        if let Some(request) = obj.get("cloud_review") {
            crate::provider::cloud::dispatch(host, from, request.clone(), Arc::clone(&self.state));
            return;
        }
        if obj.contains_key("add_server") {
            self.add_server(host, from, &msg).await;
            return;
        }
        if let Some(fp) = obj.get("trust_certificate").and_then(Value::as_str) {
            if let (Some(id), Some(generation)) = (
                obj.get("server_id").and_then(Value::as_str),
                obj.get("generation").and_then(Value::as_u64),
            ) {
                self.trust_certificate(host, fp, id, generation);
            }
            return;
        }
        if obj.contains_key("login_password") || obj.contains_key("login_api_key") {
            {
                let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if from != "chat"
                    || !matches!(state.phase, ConnectionPhase::NeedsLogin { busy: false, .. })
                    || !Self::action_target(&state).login(obj)
                {
                    return;
                }
            }
            if let Some(password) = obj.get("login_password").and_then(Value::as_str) {
                self.login_password(host, password).await;
            } else if let Some(key) = obj.get("login_api_key").and_then(Value::as_str) {
                self.login_api_key(host, key);
            }
            return;
        }
        if obj.get("sign_out").and_then(Value::as_bool) == Some(true) {
            self.sign_out(host);
            return;
        }
        if obj.get("retry").and_then(Value::as_bool) == Some(true) {
            if let Some(client) = self.ctx(host).live_client()
                && !matches!(
                    self.state.lock().unwrap_or_else(|e| e.into_inner()).phase,
                    ConnectionPhase::NeedsLogin { .. }
                )
            {
                client.reconnect_now();
            } else {
                self.start_connection(host);
            }
            return;
        }

        #[cfg(feature = "local-daemon")]
        if obj.keys().any(|key| key.ends_with("_local_daemon")) {
            self.handle_local_daemon_action(host, obj).await;
            return;
        }

        #[cfg(feature = "mdns")]
        if obj.get("scan_nearby").and_then(Value::as_bool) == Some(true) {
            self.scan_nearby(host);
            return;
        }

        // 4. Generic RPC & REST bridges (used by feature mods across Phases 2–4)
        if obj.contains_key("rpc") {
            self.handle_generic_rpc(host, from, &msg);
            return;
        }
        if obj.contains_key("http") {
            self.handle_generic_http(host, from, &msg);
        }
    }
}

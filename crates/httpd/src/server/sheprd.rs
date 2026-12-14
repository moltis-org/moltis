//! The daemon owns approvals and credentials. A sibling transport process owns
//! the Sheprd keys and encrypted streams. Its only destination is a dedicated
//! listener that accepts exactly one verified relay operator.
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use {
    anyhow::{Context, Result, ensure},
    axum::{
        Extension, Json, Router,
        extract::{ConnectInfo, Query, Request, State},
        http::{HeaderMap, StatusCode, header},
        middleware::{Next, from_fn},
        response::{IntoResponse, Response},
        routing::{get, post},
    },
    base64::{
        Engine,
        engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    },
    moltis_gateway::pairing::relay::{RelayAccess, RelayGrant, RelayPeer, invitation_svg},
    secrecy::{ExposeSecret, Secret},
    serde::{Deserialize, Serialize},
    serde_json::json,
    time::{OffsetDateTime, format_description::well_known::Rfc3339},
    tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
        net::TcpListener,
        process::{Child, ChildStdout, Command},
        sync::{mpsc, watch},
        time::{sleep, timeout},
    },
    uuid::Uuid,
};

use crate::{
    auth_middleware::RequireAdmin,
    relay::Operator,
    server::{AppState, finalize_gateway_app, handlers::ws_upgrade_handler, sheprd_wire::Serve},
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Unavailable,
    AuthRequired,
    Off,
    Starting,
    Inviting,
    Confirm,
    Activating,
    Connecting,
    Online,
    Failed,
}

#[derive(Clone)]
struct Status {
    phase: Phase,
    id: Uuid,
    invitation: Option<Secret<String>>,
    code: Option<String>,
    device: Option<String>,
}

impl Status {
    fn new(phase: Phase) -> Self {
        Self {
            phase,
            id: Uuid::new_v4(),
            invitation: None,
            code: None,
            device: None,
        }
    }

    fn response(&self) -> Response {
        let invitation = self.invitation.as_ref().map(ExposeSecret::expose_secret);
        let qr = invitation
            .and_then(|s| invitation_svg(s))
            .map(|svg| STANDARD.encode(svg));
        let body = json!({
            "phase": self.phase,
            "id": self.id,
            "invitation": invitation,
            "qr": qr,
            "code": self.code,
            "device": self.device,
        });
        ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Pair,
    Approve,
    Cancel,
    Retry,
    Revoke,
}

#[derive(Deserialize)]
struct Change {
    action: Action,
    id: Uuid,
}

#[derive(Clone)]
struct Controller {
    status: watch::Receiver<Status>,
    commands: mpsc::Sender<Change>,
}

#[derive(Deserialize)]
struct Poll {
    #[serde(default)]
    wait: bool,
}

fn local(app: &AppState, addr: SocketAddr, headers: &HeaderMap) -> Result<(), StatusCode> {
    if !moltis_auth::locality::is_local_connection(headers, addr, app.gateway.behind_proxy, false) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

async fn status(
    _: RequireAdmin,
    State(app): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Extension(control): Extension<Controller>,
    Query(query): Query<Poll>,
) -> Result<Response, StatusCode> {
    local(&app, addr, &headers)?;
    if query.wait {
        sleep(Duration::from_secs(1)).await;
    }
    if !ready(&app) {
        return Ok(Status::new(Phase::AuthRequired).response());
    }
    Ok(control.status.borrow().response())
}

fn ready(app: &AppState) -> bool {
    app.gateway
        .credential_store
        .as_ref()
        .is_some_and(|store| !store.is_auth_disabled() && store.is_setup_complete())
        && app.gateway.pairing_store.is_some()
}

fn allowed(status: &Status, change: &Change) -> bool {
    status.id == change.id
        && match change.action {
            Action::Pair => {
                status.device.is_none() && matches!(status.phase, Phase::Off | Phase::Failed)
            },
            Action::Approve => status.phase == Phase::Confirm,
            Action::Cancel => matches!(
                status.phase,
                Phase::Starting | Phase::Inviting | Phase::Confirm
            ),
            Action::Retry => status.device.is_some() && status.phase == Phase::Failed,
            Action::Revoke => status.device.is_some(),
        }
}

async fn change(
    _: RequireAdmin,
    State(app): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Extension(mut control): Extension<Controller>,
    Json(change): Json<Change>,
) -> Result<Response, StatusCode> {
    local(&app, addr, &headers)?;
    if !ready(&app) || !allowed(&control.status.borrow_and_update(), &change) {
        return Err(StatusCode::CONFLICT);
    }
    control
        .commands
        .try_send(change)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    timeout(Duration::from_secs(5), control.status.changed())
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(control.status.borrow().response())
}

pub(crate) async fn attach(
    app: Router<AppState>,
    state: &AppState,
    dir: &Path,
) -> Router<AppState> {
    let helper = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("moltis-relay"));
    let (tx, receiver) = watch::channel(Status::new(Phase::Unavailable));
    let (commands, rx) = mpsc::channel(1);
    if let Some(helper) = helper
        && cfg!(unix)
        && helper.is_file()
    {
        let host = Host {
            app: state.clone(),
            helper,
            identity: dir.join("sheprd-relay.key"),
            tx,
            rx,
        };
        tokio::spawn(host.run());
    }
    app.merge(
        Router::new()
            .route("/api/sheprd-relay/status", get(status).post(change))
            .layer(Extension(Controller {
                status: receiver,
                commands,
            })),
    )
}

struct Host {
    app: AppState,
    helper: PathBuf,
    identity: PathBuf,
    tx: watch::Sender<Status>,
    rx: mpsc::Receiver<Change>,
}

struct Pipe {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Pipe {
    async fn read<T: serde::de::DeserializeOwned>(&mut self) -> Result<T> {
        let line = self.lines.next_line().await?.context("transport ended")?;
        Ok(serde_json::from_str(&line)?)
    }

    async fn write(&mut self, value: impl Serialize) -> Result<()> {
        let input = self.child.stdin.as_mut().context("transport input")?;
        let bytes = Secret::new(serde_json::to_vec(&value)?);
        input.write_all(bytes.expose_secret()).await?;
        input.write_all(b"\n").await?;
        input.flush().await?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Identity {
    fingerprint: [u8; 32],
    x: [u8; 32],
    route: [u8; 32],
}
#[derive(Deserialize)]
struct Confirmation {
    peer: [u8; 32],
    dial: Vec<u8>,
    code: String,
}

// Only report these fixed categories. Neither helper stderr nor error chains
// are safe to emit: they can contain raw protocol fields and private paths.
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
enum Failure {
    #[error("helper_launch")]
    Launch,
    #[error("helper_identity")]
    Identity,
    #[error("grant_store")]
    Store,
    #[error("enrollment")]
    Enrollment,
    #[error("local_listener")]
    Listener,
    #[error("relay_transport")]
    Transport,
}

fn record_failure(error: &anyhow::Error) {
    let cause = error
        .downcast_ref::<Failure>()
        .copied()
        .unwrap_or(Failure::Transport);
    let io_kind = error
        .downcast_ref::<std::io::Error>()
        .map(std::io::Error::kind);
    let timed_out = error.is::<tokio::time::error::Elapsed>();
    tracing::warn!(%cause, ?io_kind, timed_out, "Sheprd relay session failed");
    #[cfg(feature = "metrics")]
    moltis_metrics::counter!("moltis_sheprd_relay_failures_total", "cause" => cause.to_string())
        .increment(1);
}

impl Host {
    fn publish(&self, status: Status) {
        self.tx.send_replace(status);
    }

    async fn next(&mut self) -> Option<Action> {
        while let Some(change) = self.rx.recv().await {
            if ready(&self.app) && allowed(&self.tx.borrow(), &change) {
                return Some(change.action);
            }
        }
        None
    }

    #[tracing::instrument(skip_all, name = "sheprd_relay_host")]
    async fn run(mut self) {
        let mut resume = self.identity.is_file() && ready(&self.app);
        let mut grant = None;
        loop {
            if !resume {
                match self.next_idle(&mut grant).await {
                    Some(Action::Pair | Action::Retry) => {},
                    Some(_) => continue,
                    None => return,
                }
            }
            let result = self.session(resume, &mut grant).await;
            resume = false;
            if self.rx.is_closed() {
                return;
            }
            let mut status = Status::new(if let Err(error) = result {
                record_failure(&error);
                Phase::Failed
            } else {
                Phase::Off
            });
            status.device = grant.as_ref().map(|g| g.peer.device_id());
            self.publish(status);
        }
    }

    async fn next_idle(&mut self, grant: &mut Option<RelayGrant>) -> Option<Action> {
        if self.tx.borrow().phase == Phase::Unavailable {
            self.publish(Status::new(Phase::Off));
        }
        let action = self.next().await?;
        if action == Action::Revoke
            && let Some(active) = grant
        {
            match self.revoke(active).await.context(Failure::Store) {
                Ok(()) => {
                    *grant = None;
                    self.publish(Status::new(Phase::Off));
                },
                Err(error) => {
                    record_failure(&error);
                    self.tx.send_modify(|s| s.phase = Phase::Failed);
                },
            }
        }
        Some(action)
    }

    async fn revoke(&self, grant: &RelayGrant) -> Result<()> {
        let store = self
            .app
            .gateway
            .pairing_store
            .as_ref()
            .context(Failure::Store)?;
        if store
            .recover_relay_grant(grant.peer, &grant.grant_id)
            .await?
            .is_some()
        {
            store.revoke_token(&grant.peer.device_id()).await?;
        }
        Ok(())
    }

    #[tracing::instrument(skip_all, fields(resume = resume))]
    async fn session(&mut self, resume: bool, grant: &mut Option<RelayGrant>) -> Result<()> {
        let mut status = Status::new(Phase::Starting);
        if let Some(active) = grant.as_ref() {
            status.device = Some(active.peer.device_id());
            status.phase = Phase::Connecting;
        }
        self.publish(status);
        let store = self
            .app
            .gateway
            .pairing_store
            .clone()
            .context(Failure::Store)?;
        let mut child = Command::new(&self.helper)
            .arg(&self.identity)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context(Failure::Launch)?;
        let lines = BufReader::new(child.stdout.take().context(Failure::Launch)?).lines();
        let mut pipe = Pipe { child, lines };
        let host: Identity = timeout(Duration::from_secs(4), pipe.read())
            .await
            .context(Failure::Identity)?
            .context(Failure::Identity)?;
        let mut grants = store
            .relay_grants(host.fingerprint)
            .await
            .context(Failure::Store)?;
        ensure!(grants.len() <= 1, Failure::Store);
        *grant = grants.pop();
        if grant.is_none() {
            if resume {
                return Ok(());
            }
            let result = timeout(Duration::from_secs(120), self.enroll(&mut pipe, &host)).await;
            let Ok(result) = result else {
                return Ok(());
            };
            let Some(active) = result? else {
                return Ok(());
            };
            *grant = Some(active);
            pipe.write(&grant.as_ref().context("grant")?.grant_id)
                .await?;
        }
        let active = grant.as_ref().context("grant")?;
        let (_, lease) = store
            .recover_relay_grant(active.peer, &active.grant_id)
            .await
            .context(Failure::Store)?
            .context(Failure::Store)?;
        let key = active.api_key_id;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .context(Failure::Listener)?;
        let port = listener.local_addr().context(Failure::Listener)?.port();
        let router = ingress(self.app.clone(), key);
        let server = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .into_future();
        tokio::pin!(server);
        pipe.write(Serve {
            port: std::num::NonZeroU16::new(port).context("unbound listener")?,
            dial: active.peer.dial_key,
            peer: active.peer.x25519,
        })
        .await?;
        let mut status = Status::new(Phase::Connecting);
        status.device = Some(active.peer.device_id());
        self.publish(status);
        let revoked = lease.revoked();
        tokio::pin!(revoked);
        loop {
            tokio::select! {
                result = &mut server => {
                    result.context(Failure::Listener)?;
                    anyhow::bail!(Failure::Listener);
                },
                result = &mut revoked => {
                    result.context(Failure::Store)?;
                    break;
                },
                online = pipe.read::<bool>() => {
                    let phase = if online? { Phase::Online } else { Phase::Connecting };
                    self.tx.send_modify(|s| s.phase = phase);
                },
                action = self.next() => {
                    if action == Some(Action::Revoke) {
                        self.revoke(active).await.context(Failure::Store)?;
                    }
                    break;
                },
            }
        }
        *grant = None;
        Ok(())
    }

    async fn enroll(&mut self, pipe: &mut Pipe, host: &Identity) -> Result<Option<RelayGrant>> {
        let store = self
            .app
            .gateway
            .pairing_store
            .clone()
            .context(Failure::Store)?;
        let secret = Secret::new(rand::random::<[u8; 32]>());
        let expiry = (OffsetDateTime::now_utc() + time::Duration::minutes(2)).format(&Rfc3339)?;
        pipe.write(secret.expose_secret()).await?;
        tokio::select! {
            online = pipe.read::<bool>() => ensure!(online.context(Failure::Enrollment)?, Failure::Enrollment),
            _ = self.next() => return Ok(None),
        }
        let encode = |value: &[u8]| URL_SAFE_NO_PAD.encode(value);
        let data = json!({
            "v": 1,
            "relays": ["https://sfo3.relay.sheprd.org"],
            "route": encode(&host.route),
            "hostX25519": encode(&host.x),
            "hostFingerprint": encode(&host.fingerprint),
            "secret": encode(secret.expose_secret()),
            "expiresAt": expiry,
        });
        let mut status = Status::new(Phase::Inviting);
        status.invitation = Some(Secret::new(format!(
            "moltis-pair:{}",
            encode(&serde_json::to_vec(&data)?)
        )));
        self.publish(status);
        let confirmation: Confirmation = tokio::select! {
            result = pipe.read() => result.context(Failure::Enrollment)?,
            _ = self.next() => return Ok(None),
        };
        ensure!(
            confirmation.code.len() == 6 && confirmation.code.bytes().all(|b| b.is_ascii_digit())
        );
        let peer = RelayPeer {
            host_fingerprint: host.fingerprint,
            x25519: confirmation.peer,
            dial_key: confirmation
                .dial
                .try_into()
                .map_err(|_| anyhow::anyhow!("invalid dial key"))?,
        };
        let mut status = Status::new(Phase::Confirm);
        status.code = Some(confirmation.code);
        self.publish(status);
        if self.next().await != Some(Action::Approve) {
            return Ok(None);
        }
        self.publish(Status::new(Phase::Activating));
        let pending = store
            .prepare_relay_grant(peer, RelayAccess::Chat)
            .await
            .context(Failure::Store)?;
        pipe.write(json!({
            "grantId": pending.grant_id(),
            "device": peer.device_id(),
            "session": "main",
            "scopes": ["operator.read", "operator.write"],
            "token": pending.device_token().expose_secret(),
            "bearer": pending.operator_key().expose_secret(),
        }))
        .await?;
        let ack: String = pipe.read().await?;
        ensure!(ready(&self.app));
        Ok(Some(
            store
                .activate_relay_grant(peer, &ack, pending)
                .await
                .context(Failure::Store)?,
        ))
    }
}

// Apply the ordinary grant verifier before this inner check. Never splice a
// remote stream to the main gateway, where loopback may bypass authentication.
fn ingress(app: AppState, key: i64) -> Router {
    let router = Router::new()
        .route("/ws", get(ws_upgrade_handler))
        .route("/ws/chat", get(ws_upgrade_handler))
        .route(
            "/api/sessions/{session_key}/upload",
            crate::upload_routes::session_upload_route(),
        );
    #[cfg(feature = "graphql")]
    let router = router.route("/graphql", post(crate::graphql_routes::graphql_handler));
    let router = router.layer(from_fn(move |req: Request, next: Next| async move {
        if req
            .extensions()
            .get::<Operator>()
            .is_some_and(|op| op.key_id == key)
        {
            next.run(req).await
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    }));
    // The browser auth gate normally redirects anonymous GraphQL requests to
    // /login. A paired client must supply a bearer on every request.
    finalize_gateway_app(router, app, false).layer(from_fn(|req: Request, next: Next| async move {
        if crate::auth_middleware::bearer_token(req.headers()).is_none() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        next.run(req).await
    }))
}

#[cfg(test)]
mod tests {
    use crate::server::sheprd::{Action, Change, Phase, Status, allowed};

    #[test]
    fn serve_requires_an_exact_destination_and_keys() -> anyhow::Result<()> {
        let mut config =
            serde_json::json!({"port": 9000, "peer": vec![1u8; 32], "dial": vec![2u8; 33]});
        let parsed: crate::server::sheprd_wire::Serve = serde_json::from_value(config.clone())?;
        assert_eq!(serde_json::to_value(parsed)?, config);
        for (field, value) in [
            ("dial", serde_json::json!(vec![2u8; 32])),
            ("peer", serde_json::json!(vec![1u8; 31])),
            ("port", serde_json::json!(0)),
            ("host", serde_json::json!("example.org")),
        ] {
            let mut invalid = config.clone();
            invalid[field] = value;
            assert!(serde_json::from_value::<crate::server::sheprd_wire::Serve>(invalid).is_err());
        }
        config
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("expected object"))?
            .remove("port");
        assert!(serde_json::from_value::<crate::server::sheprd_wire::Serve>(config).is_err());
        Ok(())
    }

    #[test]
    fn relay_actions_are_bound_to_the_current_phase_and_invitation() {
        let invite = Status::new(Phase::Inviting);
        let confirm = Status::new(Phase::Confirm);
        let approve = Change {
            action: Action::Approve,
            id: confirm.id,
        };
        assert!(allowed(&confirm, &approve));
        assert!(!allowed(&invite, &approve));
        assert!(!allowed(&Status::new(Phase::Confirm), &approve));
        assert!(!allowed(&invite, &Change {
            action: Action::Approve,
            id: invite.id
        }));
        assert!(allowed(&invite, &Change {
            action: Action::Cancel,
            id: invite.id
        }));
        let mut failed = Status::new(Phase::Failed);
        let retry = Change {
            action: Action::Retry,
            id: failed.id,
        };
        let pair = Change {
            action: Action::Pair,
            id: failed.id,
        };
        assert!(allowed(&failed, &pair));
        assert!(!allowed(&failed, &retry));
        failed.device = Some("paired".into());
        assert!(!allowed(&failed, &pair));
        assert!(allowed(&failed, &retry));
        assert!(allowed(&failed, &Change {
            action: Action::Revoke,
            id: failed.id
        }));
    }
}

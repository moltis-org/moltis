//! Real SQLite migrations and the production gateway router, with disposable identities.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "relay_grants/confirmed.rs"]
mod confirmed;
#[cfg(unix)]
#[path = "relay_grants/native.rs"]
mod native;
#[path = "relay_grants/permissions.rs"]
mod permissions;
#[path = "relay_grants/upgrade.rs"]
mod upgrade;

use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use {
    axum::{
        Router,
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{Request, StatusCode, header},
    },
    futures::{SinkExt, StreamExt},
    moltis_auth::{AuthMode, CredentialStore, ResolvedAuth},
    moltis_gateway::{
        methods::MethodRegistry,
        pairing::{
            PairStatus, PairingStore,
            relay::{RelayAccess, RelayCredential, RelayPeer},
        },
        services::GatewayServices,
        state::GatewayState,
    },
    moltis_httpd::server::build_gateway_app,
    secrecy::ExposeSecret,
    serde_json::{Value, json},
    sqlx::{SqlitePool, sqlite::SqliteConnectOptions},
    tokio::{
        net::{TcpListener, TcpStream},
        time::timeout,
    },
    tokio_tungstenite::{
        MaybeTlsStream, WebSocketStream, connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    },
    tower::ServiceExt,
};

// Password setup and reset persist auth settings outside SQLite. Tests using
// this fixture share the config_dir serial group because both paths are global.
struct TestHome(tempfile::TempDir);

impl TestHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        moltis_config::set_config_dir(dir.path().to_owned());
        moltis_config::set_data_dir(dir.path().to_owned());
        Self(dir)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        moltis_config::clear_config_dir();
        moltis_config::clear_data_dir();
    }
}

fn peer() -> RelayPeer {
    RelayPeer {
        host_fingerprint: [1; 32],
        x25519: [2; 32],
        dial_key: [3; 33],
    }
}

struct Stores {
    pool: SqlitePool,
    pairing: Arc<PairingStore>,
    auth: Arc<CredentialStore>,
}

impl Stores {
    async fn pool(dir: &Path) -> SqlitePool {
        SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(dir.join("test.db"))
                .create_if_missing(true),
        )
        .await
        .unwrap()
    }

    async fn open(dir: &Path) -> Self {
        let pool = Self::pool(dir).await;
        moltis_gateway::run_migrations(&pool).await.unwrap();
        let pairing = Arc::new(PairingStore::new(pool.clone()));
        let auth = Arc::new(
            CredentialStore::with_config(pool.clone(), &Default::default())
                .await
                .unwrap(),
        );
        Self {
            pool,
            pairing,
            auth,
        }
    }

    async fn assert_invalid(&self, key: &str, token: &str) {
        assert!(self.auth.verify_api_key(key).await.unwrap().is_none());
        assert!(
            self.pairing
                .verify_device_token(token)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            self.pairing
                .relay_grants(peer().host_fingerprint)
                .await
                .unwrap()
                .is_empty()
        );
    }

    async fn serve(&self) -> (SocketAddr, tokio::task::JoinHandle<()>, Router) {
        let mut state = GatewayState::new(
            ResolvedAuth {
                mode: AuthMode::Token,
                token: None,
                password: None,
            },
            GatewayServices::noop(),
        );
        let gateway = Arc::get_mut(&mut state).unwrap();
        gateway.behind_proxy = true;
        gateway.pairing_store = Some(self.pairing.clone());
        gateway.credential_store = Some(self.auth.clone());
        let app = build_gateway_app(
            state,
            Arc::new(MethodRegistry::new()),
            #[cfg(feature = "push-notifications")]
            None,
            false,
            None,
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let host = app.clone();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        (addr, task, host)
    }
}

#[tokio::test]
async fn interrupted_enrollment_leaves_no_partial_grant_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = Stores::open(dir.path()).await;
    let pending = db
        .pairing
        .prepare_relay_grant(peer(), RelayAccess::Chat)
        .await
        .unwrap();
    let cancelled = pending.operator_key().clone();
    drop(pending);
    assert!(
        db.auth
            .verify_api_key(cancelled.expose_secret())
            .await
            .unwrap()
            .is_none()
    );

    let other = RelayPeer {
        x25519: [9; 32],
        ..peer()
    };
    let pending = db
        .pairing
        .prepare_relay_grant(peer(), RelayAccess::Chat)
        .await
        .unwrap();
    assert!(
        db.pairing
            .activate_relay_grant(other, &pending.grant_id(), pending)
            .await
            .is_err()
    );

    let pending = db
        .pairing
        .prepare_relay_grant(peer(), RelayAccess::Chat)
        .await
        .unwrap();
    let key = pending.operator_key().clone();
    let token = pending.device_token().clone();
    db.assert_invalid(key.expose_secret(), token.expose_secret())
        .await;
    // Fail the last write, after insertion of the device and both verifiers.
    sqlx::query(
        "CREATE TRIGGER interrupt BEFORE INSERT ON relay_grants
                 BEGIN SELECT RAISE(ABORT, 'interrupted grant'); END",
    )
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(
        db.pairing
            .activate_relay_grant(peer(), &pending.grant_id(), pending)
            .await
            .is_err()
    );
    db.pool.close().await;
    drop(db);
    let db = Stores::open(dir.path()).await;
    db.assert_invalid(key.expose_secret(), token.expose_secret())
        .await;
    for table in [
        "api_keys",
        "device_tokens",
        "paired_devices",
        "relay_grants",
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!(count, 0, "{table}");
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn connect(addr: SocketAddr, bearer: Option<&str>, auth: Value, accepted: bool) -> Socket {
    connect_as(addr, bearer, auth, accepted, None).await
}

async fn connect_as(
    addr: SocketAddr,
    bearer: Option<&str>,
    auth: Value,
    accepted: bool,
    mobile: Option<(&str, &[&str])>,
) -> Socket {
    let (path, role) = if auth.get("deviceToken").is_some() {
        ("ws", "node")
    } else if bearer.is_none() {
        ("ws", "operator")
    } else {
        ("ws/chat", "operator")
    };
    let mut req = format!("ws://{addr}/{path}").into_client_request().unwrap();
    if let Some(key) = bearer {
        req.headers_mut()
            .insert("Authorization", format!("Bearer {key}").parse().unwrap());
    }
    let (mut ws, _) = connect_async(req).await.unwrap();
    let mut frame = json!({
        "type": "req", "id": "hello", "method": "connect",
        "params": {"minProtocol": 4, "maxProtocol": 4, "role": role,
            "client": {"id": peer().device_id(), "version": "1", "platform": "ios", "mode": role},
            "auth": auth}
    });
    if bearer.is_none() && role == "operator" {
        let params = frame["params"].as_object_mut().unwrap();
        params.remove("minProtocol");
        params.remove("maxProtocol");
        params.insert("protocol".to_string(), json!({"min":4,"max":4}));
        params.insert("scopes".to_string(), json!(["operator.admin"]));
    }
    if let Some((platform, _)) = mobile {
        frame["params"]["client"]["id"] = json!(platform);
        frame["params"]["client"]["platform"] = json!(platform);
        if platform == "ios" {
            frame["params"]["client"]["displayName"] = json!("Test phone");
            frame["params"]["client"]["instanceId"] = json!(uuid::Uuid::new_v4().to_string());
            frame["params"]["locale"] = json!("en_US");
        }
    }
    ws.send(Message::Text(frame.to_string().into()))
        .await
        .unwrap();
    while let Some(msg) = ws.next().await {
        let msg = msg.unwrap();
        if let Message::Text(text) = msg {
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["id"] == "hello" {
                assert_eq!(frame["ok"], accepted, "unexpected {role} handshake");
                if accepted {
                    assert_eq!(frame["payload"]["auth"]["role"], role);
                    if let Some((_, scopes)) = mobile {
                        assert_eq!(frame["payload"]["auth"]["scopes"], json!(scopes));
                    }
                }
                return ws;
            }
        }
    }
    panic!("no handshake response for {role}")
}

async fn expect_revoked(mut ws: Socket) {
    while let Some(frame) = ws.next().await {
        if let Message::Close(Some(close)) = frame.unwrap() {
            assert_eq!(u16::from(close.code), 4003);
            assert_eq!(close.reason, "device revoked");
            return;
        }
    }
    panic!("missing authenticated revoke signal");
}

#[tokio::test]
#[serial_test::serial(config_dir)]
async fn restart_and_revoke_live_grants_by_device_and_by_key() {
    let _home = TestHome::new();
    timeout(Duration::from_secs(30), lifecycle())
        .await
        .expect("gateway lifecycle timed out");
    if let Some(probe) = std::env::var_os("MOLTIS_TEST_RELAY_PROBE") {
        timeout(
            Duration::from_secs(45),
            confirmed::exercise(Path::new(&probe)),
        )
        .await
        .expect("real relay grant exchange timed out");
    }
}

async fn lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Stores::open(dir.path()).await;
    db.auth
        .set_initial_password(&uuid::Uuid::new_v4().to_string())
        .await
        .unwrap();
    let (_, admin) = db
        .auth
        .create_api_key("host", Some(&["operator.admin".into()]))
        .await
        .unwrap();
    let (_, observer) = db
        .auth
        .create_api_key("control", Some(&["operator.read".into()]))
        .await
        .unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let device = peer().device_id();
    let mut last_id = None;
    for access in [RelayAccess::Chat, RelayAccess::ChatAndApprovals] {
        let pending = db
            .pairing
            .prepare_relay_grant(peer(), access)
            .await
            .unwrap();
        let stale = db
            .pairing
            .prepare_relay_grant(peer(), access)
            .await
            .unwrap();
        let key = pending.operator_key().clone();
        let token = pending.device_token().clone();
        let key = key.expose_secret();
        let token = token.expose_secret();
        let receipt = pending.grant_id();
        let grant = db
            .pairing
            .activate_relay_grant(peer(), &pending.grant_id(), pending)
            .await
            .unwrap();
        assert_ne!(last_id, Some(grant.api_key_id));
        last_id = Some(grant.api_key_id);
        assert!(
            db.pairing
                .prepare_relay_grant(peer(), access)
                .await
                .is_err()
        );
        assert!(db.pairing.rotate_token(&device).await.is_err());
        assert!(db.pairing.pin_public_key(&device, "other").await.is_err());
        let request = db
            .pairing
            .request_pair(&device, None, "ios", None)
            .await
            .unwrap();
        assert!(db.pairing.approve(&request.id).await.is_err());
        assert_eq!(
            db.pairing.get_pair_status(&request.id).await.unwrap(),
            Some(PairStatus::Pending)
        );

        let (addr, server, _) = db.serve().await;
        let mut first = connect(addr, Some(key), json!({}), true).await;
        first.close(None).await.unwrap();
        server.abort();
        let _ = server.await;
        db.pool.close().await;
        drop(db);
        let reopened = Stores::open(dir.path()).await;
        assert!(
            reopened
                .pairing
                .relay_grants([8; 32])
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            reopened
                .pairing
                .relay_grants(peer().host_fingerprint)
                .await
                .unwrap(),
            [grant]
        );
        let wrong_dial = RelayPeer {
            dial_key: [2; 33],
            ..peer()
        };
        assert!(
            reopened
                .pairing
                .recover_relay_grant(wrong_dial, &receipt)
                .await
                .unwrap()
                .is_none()
        );
        let (recovered, lease) = reopened
            .pairing
            .recover_relay_grant(peer(), &receipt)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(recovered.access, access);
        let scopes = reopened
            .auth
            .verify_api_key(key)
            .await
            .unwrap()
            .unwrap()
            .scopes;
        let mut expected = vec!["operator.read", "operator.write"];
        if access == RelayAccess::ChatAndApprovals {
            expected.push("operator.approvals");
        }
        assert_eq!(scopes, expected);
        assert_eq!(
            reopened
                .pairing
                .verify_device_token(token)
                .await
                .unwrap()
                .unwrap()
                .scopes,
            expected
        );
        let (addr, server, host) = reopened.serve().await;
        let header = connect(addr, Some(key), json!({}), true).await;
        let frame = connect(addr, None, json!({"api_key": key}), true).await;
        let node = connect(addr, None, json!({"deviceToken": token}), true).await;
        let mut control = connect(addr, Some(&observer), json!({}), true).await;
        let id = last_id.unwrap();
        let revoke = json!({"method":"device.token.revoke", "params":{"deviceId":device}});
        let url = format!("http://{addr}/api/rpc");
        let denied: Value = http
            .post(&url)
            .bearer_auth(key)
            .json(&revoke)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(denied["ok"], false);
        // Administrative requests stay in the host process. Use the very
        // router serving the live sockets, including its auth middleware.
        let delete_key = |bearer: &str| {
            Request::delete(format!("/api/auth/api-keys/{id}"))
                .extension(ConnectInfo(addr))
                .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
                .body(Body::empty())
                .unwrap()
        };
        for denied in [key, &observer] {
            let response = host.clone().oneshot(delete_key(denied)).await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert!(reopened.auth.verify_api_key(key).await.unwrap().is_some());
        }
        if access == RelayAccess::Chat {
            sqlx::query(
                "CREATE TRIGGER interrupt BEFORE UPDATE OF revoked_at ON api_keys
                         BEGIN SELECT RAISE(ABORT, 'interrupted revoke'); END",
            )
            .execute(&reopened.pool)
            .await
            .unwrap();
            assert!(reopened.pairing.revoke_token(&device).await.is_err());
            assert!(reopened.auth.verify_api_key(key).await.unwrap().is_some());
            assert!(
                reopened
                    .pairing
                    .verify_device_token(token)
                    .await
                    .unwrap()
                    .is_some()
            );
            sqlx::query("DROP TRIGGER interrupt")
                .execute(&reopened.pool)
                .await
                .unwrap();
            let request = Request::post("/api/rpc")
                .extension(ConnectInfo(addr))
                .header(header::AUTHORIZATION, format!("Bearer {admin}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(revoke.to_string()))
                .unwrap();
            let response = host.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let result: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(result["ok"], true);
        } else {
            let response = host.oneshot(delete_key(&admin)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        timeout(Duration::from_secs(3), async {
            lease.revoked().await.unwrap();
            tokio::join!(
                expect_revoked(header),
                expect_revoked(frame),
                expect_revoked(node)
            );
        })
        .await
        .expect("stale live connection");
        assert!(
            reopened
                .pairing
                .activate_relay_grant(peer(), &stale.grant_id(), stale)
                .await
                .is_err()
        );
        reopened.assert_invalid(key, token).await;
        assert!(
            reopened
                .pairing
                .relay_lease(RelayCredential::Operator(id))
                .await
                .is_err()
        );
        assert!(
            reopened
                .pairing
                .relay_lease(RelayCredential::Device(token))
                .await
                .is_err()
        );
        #[cfg(feature = "web-ui")]
        {
            let mut request = format!("ws://{addr}/ws/chat")
                .into_client_request()
                .unwrap();
            request
                .headers_mut()
                .insert("Authorization", format!("Bearer {key}").parse().unwrap());
            assert!(
                matches!(connect_async(request).await, Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status() == 401)
            );
        }
        connect(addr, None, json!({"api_key": key}), false).await;
        connect(addr, None, json!({"deviceToken": token}), false).await;
        control.send(Message::Ping(vec![1].into())).await.unwrap();
        loop {
            if let Message::Pong(_) = control.next().await.unwrap().unwrap() {
                break;
            }
        }
        control.close(None).await.unwrap();
        server.abort();
        let _ = server.await;
        reopened.pool.close().await;
        db = Stores::open(dir.path()).await;
        db.assert_invalid(key, token).await;
    }
}

#[tokio::test]
async fn external_key_deletion_invalidates_old_lease_even_after_reenrollment() {
    let dir = tempfile::tempdir().unwrap();
    let db = Stores::open(dir.path()).await;
    let legacy = db.pairing.create_device_token(None, "linux").await.unwrap();
    let pending = db
        .pairing
        .prepare_relay_grant(peer(), RelayAccess::Chat)
        .await
        .unwrap();
    let key = pending.operator_key().clone();
    let token = pending.device_token().clone();
    let grant = db
        .pairing
        .activate_relay_grant(peer(), &pending.grant_id(), pending)
        .await
        .unwrap();
    let (_, lease) = db
        .pairing
        .recover_relay_grant(peer(), &grant.grant_id)
        .await
        .unwrap()
        .unwrap();

    // Equivalent to the API-key deletion during auth reset on a separate connection.
    // Neither the deletion nor the new enrollment can wake this store's watcher.
    let other = Stores::open(dir.path()).await;
    sqlx::query("DELETE FROM api_keys WHERE id = ?")
        .bind(grant.api_key_id)
        .execute(&other.pool)
        .await
        .unwrap();
    db.assert_invalid(key.expose_secret(), token.expose_secret())
        .await;
    let pending = other
        .pairing
        .prepare_relay_grant(peer(), RelayAccess::Chat)
        .await
        .unwrap();
    let fresh = other
        .pairing
        .activate_relay_grant(peer(), &pending.grant_id(), pending)
        .await
        .unwrap();
    assert_ne!(grant.api_key_id, fresh.api_key_id);
    assert_ne!(grant.grant_id, fresh.grant_id);
    assert!(
        db.pairing
            .recover_relay_grant(peer(), &grant.grant_id)
            .await
            .unwrap()
            .is_none()
    );
    timeout(Duration::from_secs(3), lease.revoked())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        db.pairing
            .relay_grants(peer().host_fingerprint)
            .await
            .unwrap(),
        [fresh]
    );
    assert!(
        db.auth
            .verify_api_key(key.expose_secret())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        db.pairing
            .verify_device_token(token.expose_secret())
            .await
            .unwrap()
            .is_none()
    );
    let rotated = db.pairing.rotate_token(&legacy.device_id).await.unwrap();
    assert!(
        db.pairing
            .verify_device_token(&rotated.token)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        db.pairing
            .relay_lease(RelayCredential::Device(&rotated.token))
            .await
            .unwrap()
            .is_none()
    );
}

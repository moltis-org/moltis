//! The optional paired.py controller talks over a private Unix socket. All
//! operator traffic still crosses the Sheprd relay and production HTTP router.
use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use {
    moltis_gateway::{
        approval::GatewayApprovalBroadcaster,
        pairing::relay::{RelayAccess, RelayPeer},
    },
    moltis_sessions::{metadata::SqliteSessionMetadata, store::SessionStore},
    moltis_tools::{
        approval::{ApprovalDecision, ApprovalManager},
        exec::ApprovalBroadcaster,
    },
    secrecy::ExposeSecret,
    serde_json::{Value, json},
    tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::{TcpListener, UnixStream},
        runtime::Builder,
        time::timeout,
    },
};

use crate::{Stores, permissions};

struct Control(BufReader<UnixStream>);

impl Control {
    async fn send(&mut self, value: Value) {
        self.0
            .get_mut()
            .write_all(format!("{value}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn receive(&mut self, op: &str) -> Value {
        let mut line = String::new();
        self.0.read_line(&mut line).await.unwrap();
        let data: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(data["op"], op);
        data
    }
}

struct Recovery {
    port: u16,
    peer: RelayPeer,
    receipt: String,
}

async fn enroll(db: &Stores, session: &str, port: u16, control: &mut Option<Control>) -> Recovery {
    let peer = if let Some(pipe) = control {
        pipe.send(json!({"port":port})).await;
        let request = pipe.receive("prepare").await;
        let dial: Vec<u8> = serde_json::from_value(request["dial"].clone()).unwrap();
        RelayPeer {
            host_fingerprint: serde_json::from_value(request["fingerprint"].clone()).unwrap(),
            x25519: serde_json::from_value(request["peer"].clone()).unwrap(),
            dial_key: dial.try_into().unwrap(),
        }
    } else {
        crate::peer()
    };
    let pending = db
        .pairing
        .prepare_relay_grant(peer, RelayAccess::ChatAndApprovals)
        .await
        .unwrap();
    let receipt = pending.grant_id();
    if let Some(pipe) = control {
        pipe.send(json!({
            "bearer":pending.operator_key().expose_secret(),
            "token":pending.device_token().expose_secret(),
            "device":peer.device_id(), "session":session, "grantId":receipt,
            "scopes":["operator.read","operator.write","operator.approvals"]
        }))
        .await;
        let ack = pipe.receive("ack").await;
        assert!(ack["peer"] == json!(peer.x25519) && ack["grantId"] == receipt);
    }
    db.pairing
        .activate_relay_grant(peer, &receipt, pending)
        .await
        .unwrap();
    if let Some(pipe) = control {
        pipe.send(json!({"grantId":receipt})).await;
    }
    Recovery {
        port,
        peer,
        receipt,
    }
}

async fn phase(
    root: &Path,
    session: &str,
    socket: Option<&Path>,
    previous: Option<Recovery>,
) -> Option<Recovery> {
    let db = Stores::open(root).await;
    let mut projects = sqlx::migrate!("../projects/migrations");
    projects
        .set_ignore_missing(true)
        .run(&db.pool)
        .await
        .unwrap();
    moltis_sessions::run_migrations(&db.pool).await.unwrap();
    let store = Arc::new(SessionStore::new(root.join("sessions")));
    let meta = Arc::new(SqliteSessionMetadata::new(db.pool.clone()));
    if previous.is_none() {
        db.auth
            .set_initial_password(&uuid::Uuid::new_v4().to_string())
            .await
            .unwrap();
        meta.upsert(session, None).await.unwrap();
        for (role, text) in [
            ("user", "Review this file"),
            ("assistant", "Ready for review"),
        ] {
            store
                .append(
                    session,
                    &json!({"role":role,"content":text,"run_id":"seed"}),
                )
                .await
                .unwrap();
        }
    }
    let rows = store.read(session).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["content"], "Ready for review");
    let manager = Arc::new(ApprovalManager::default());
    let (state, app) = permissions::live_gateway(&db, store.clone(), meta.clone(), manager.clone());
    let model = permissions::install_blocking_hook(&state, store, meta).await;
    let port = previous.as_ref().map_or(0, |last| last.port);
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let mut control = match socket {
        Some(path) => Some(Control(BufReader::new(
            UnixStream::connect(path).await.unwrap(),
        ))),
        None => None,
    };
    let next = if let Some(last) = previous {
        let (_, lease) = db
            .pairing
            .recover_relay_grant(last.peer, &last.receipt)
            .await
            .unwrap()
            .unwrap();
        if let Some(pipe) = &mut control {
            pipe.send(json!({"port":port})).await;
            pipe.receive("revoke").await;
        }
        db.pairing
            .revoke_token(&last.peer.device_id())
            .await
            .unwrap();
        lease.revoked().await.unwrap();
        assert!(
            db.pairing
                .recover_relay_grant(last.peer, &last.receipt)
                .await
                .unwrap()
                .is_none()
        );
        if let Some(pipe) = &mut control {
            pipe.send(json!({"revoked":true})).await;
            pipe.receive("done").await;
        }
        None
    } else {
        let grant = enroll(&db, session, port, &mut control).await;
        if let Some(pipe) = &mut control {
            pipe.receive("approval").await;
            let label = "Review test attachment";
            let (id, decision) = manager.create_request(label, Some(session)).await;
            GatewayApprovalBroadcaster::new(state.clone())
                .broadcast_request(&id, label, Some(session))
                .await
                .unwrap();
            pipe.send(json!({"requested":true})).await;
            pipe.receive("approved").await;
            assert_eq!(
                timeout(Duration::from_secs(5), decision)
                    .await
                    .unwrap()
                    .unwrap(),
                ApprovalDecision::Approved
            );
            pipe.send(json!({"approved":true})).await;
            pipe.receive("restart").await;
        }
        Some(grant)
    };
    assert_eq!(
        model.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    server.abort();
    db.pool.close().await;
    next
}

#[test]
fn native_grant_restart() {
    let root = tempfile::tempdir().unwrap();
    let socket = std::env::var_os("MOLTIS_TEST_PAIRED_SOCKET").map(std::path::PathBuf::from);
    let session = format!("session:{}", uuid::Uuid::new_v4());
    if socket.is_some() {
        moltis_config::set_config_dir(root.path().to_owned());
        moltis_config::set_data_dir(root.path().to_owned());
    }
    // Drop all sockets, tasks and services before reopening the same database.
    let run = |previous| {
        let runtime = Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            timeout(
                Duration::from_secs(210),
                phase(root.path(), &session, socket.as_deref(), previous),
            )
            .await
            .unwrap()
        })
    };
    let saved = run(None).unwrap();
    assert!(run(Some(saved)).is_none());
    if socket.is_some() {
        moltis_config::clear_config_dir();
        moltis_config::clear_data_dir();
    }
}

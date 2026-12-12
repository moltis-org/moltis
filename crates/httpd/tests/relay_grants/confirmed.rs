//! Exercise the real Sheprd probe via private pipes. No test routes on the gateway.
use std::{path::Path, process::Stdio};

use {
    base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD},
    moltis_gateway::pairing::relay::{Error, RelayAccess, RelayPeer},
    secrecy::ExposeSecret,
    serde_json::{Value, json},
    tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
        process::{ChildStdin, ChildStdout, Command},
    },
};

use crate::{Stores, connect_as, expect_revoked};

struct Probe {
    output: Lines<BufReader<ChildStdout>>,
    input: ChildStdin,
}

impl Probe {
    async fn read(&mut self, operation: &str) -> Value {
        let line = self
            .output
            .next_line()
            .await
            .unwrap()
            .expect("probe closed early");
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["op"], operation);
        value
    }

    async fn reply(&mut self, message: Value) {
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn confirm(&mut self) -> (RelayPeer, RelayPeer) {
        let invitation = self.read("fresh").await;
        assert_eq!(invitation["seconds"], 120);
        let route = URL_SAFE_NO_PAD
            .decode(invitation["route"].as_str().unwrap())
            .unwrap();
        assert_eq!(route.len(), 32);
        self.reply(json!({
            "route": route, "hostX25519": invitation["x"],
            "hostFingerprint": invitation["fingerprint"], "secret": invitation["secret"],
        }))
        .await;
        let request = self.read("request").await;
        let code = request["clientCode"].as_str().unwrap();
        assert!(code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()));
        assert!(request["hostCode"] == code);
        self.reply(json!({})).await;
        let confirmed = self.read("confirmed").await;
        let dial: Vec<u8> = serde_json::from_value(confirmed["dial"].clone()).unwrap();
        let peer = RelayPeer {
            host_fingerprint: serde_json::from_value(invitation["fingerprint"].clone()).unwrap(),
            x25519: serde_json::from_value(request["peer"].clone()).unwrap(),
            dial_key: dial.try_into().unwrap(),
        };
        let wrong_host = RelayPeer {
            host_fingerprint: serde_json::from_value(confirmed["otherHost"].clone()).unwrap(),
            ..peer
        };
        assert_ne!(wrong_host.host_fingerprint, peer.host_fingerprint);
        (peer, wrong_host)
    }
}

pub(crate) async fn exercise(binary: &Path) {
    assert!(
        binary.is_absolute(),
        "supply an absolute trusted probe path"
    );
    let dir = tempfile::tempdir().unwrap();
    let mut db = Stores::open(dir.path()).await;
    db.auth
        .set_initial_password(&uuid::Uuid::new_v4().to_string())
        .await
        .unwrap();
    let (addr, mut server, _) = db.serve().await;
    let mut child = Command::new(binary)
        .current_dir(dir.path())
        .env_clear()
        .env("PROOF_GATEWAY_PORT", addr.port().to_string())
        .env("PROOF_PAIRING", "1")
        .env("PROOF_GRANT_AUTHORITY", "1")
        .env("TOKIO_WORKER_THREADS", "2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut probe = Probe {
        output: BufReader::new(child.stdout.take().unwrap()).lines(),
        input: child.stdin.take().unwrap(),
    };

    let mut previous: Option<(RelayPeer, String)> = None;
    for access in [RelayAccess::Chat, RelayAccess::ChatAndApprovals] {
        let (peer, wrong_host) = probe.confirm().await;
        let rejected = db.pairing.prepare_relay_grant(peer, access).await.unwrap();
        let wrong_id = rejected.grant_id();
        assert!(matches!(
            db.pairing
                .activate_relay_grant(wrong_host, &wrong_id, rejected)
                .await,
            Err(Error::InvalidAcknowledgment)
        ));
        let rejected = db.pairing.prepare_relay_grant(peer, access).await.unwrap();
        assert!(matches!(
            db.pairing
                .activate_relay_grant(peer, &wrong_id, rejected)
                .await,
            Err(Error::InvalidAcknowledgment)
        ));

        let pending = db.pairing.prepare_relay_grant(peer, access).await.unwrap();
        let receipt = pending.grant_id();
        assert_eq!(URL_SAFE_NO_PAD.decode(&receipt).unwrap().len(), 32);
        if let Some((old, old_id)) = previous.take() {
            assert_eq!(old.host_fingerprint, peer.host_fingerprint);
            assert_eq!(old.x25519, peer.x25519);
            assert_ne!(old.dial_key, peer.dial_key);
            assert_ne!(old_id, receipt);
        }
        let token = pending.device_token().clone();
        let bearer = pending.operator_key().clone();
        let mut scopes = vec!["operator.read", "operator.write"];
        if access == RelayAccess::ChatAndApprovals {
            scopes.push("operator.approvals");
        }
        let session = format!("session:{}", uuid::Uuid::new_v4());
        probe
            .reply(json!({
                "device": peer.device_id(), "token": token.expose_secret(),
                "bearer": bearer.expose_secret(), "session": session, "scopes": scopes,
                "grantId": receipt,
            }))
            .await;
        let ack = probe.read("ack").await;
        assert!(
            db.auth
                .verify_api_key(bearer.expose_secret())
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
        assert!(
            db.pairing
                .relay_grants(peer.host_fingerprint)
                .await
                .unwrap()
                .is_empty()
        );
        let sender = RelayPeer {
            x25519: serde_json::from_value(ack["peer"].clone()).unwrap(),
            ..peer
        };
        let grant = db
            .pairing
            .activate_relay_grant(sender, ack["grantId"].as_str().unwrap(), pending)
            .await
            .unwrap();
        assert_eq!(grant.grant_id, receipt);
        probe.reply(json!({"grantId":grant.grant_id})).await;

        let request = probe.read("recover").await;
        server.abort();
        let _ = server.await;
        db.pool.close().await;
        drop(db);
        db = Stores::open(dir.path()).await;
        let (addr, next, _) = db.serve().await;
        server = next;
        let expected = request["grantId"].as_str().unwrap();
        assert!(
            db.pairing
                .recover_relay_grant(wrong_host, expected)
                .await
                .unwrap()
                .is_none()
        );
        let (restored, lease) = db
            .pairing
            .recover_relay_grant(peer, expected)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(restored, grant);
        probe
            .reply(
                json!({"port":addr.port(),"dial":restored.peer.dial_key.as_slice(),
            "peer":restored.peer.x25519}),
            )
            .await;
        // lifecycle.py exposes the operator bearer as "token" to the native
        // clients. Never substitute the node's similarly named credential.
        let handoff = probe.read("restart").await;
        let client = &handoff["client"];
        let port: u16 = serde_json::from_value(client["port"].clone()).unwrap();
        let pin: [u8; 32] = serde_json::from_value(client["fingerprint"].clone()).unwrap();
        assert_eq!(
            URL_SAFE_NO_PAD.encode(pin),
            URL_SAFE_NO_PAD.encode(peer.host_fingerprint)
        );
        assert_eq!(client["session"], session);
        let operator = client["bearer"].as_str().unwrap();
        assert!(operator == bearer.expose_secret());
        let proxy = ([127, 0, 0, 1], port).into();
        let auth = json!({"api_key": operator});
        let (mut ios, mut android) = tokio::join!(
            connect_as(
                proxy,
                Some(operator),
                auth.clone(),
                true,
                Some(("ios", &scopes))
            ),
            connect_as(
                proxy,
                Some(operator),
                auth,
                true,
                Some(("android", &scopes))
            ),
        );
        crate::permissions::deny(&mut ios, "channels.senders.list", json!({})).await;
        crate::permissions::deny(&mut android, "nodes.set_session", json!({"key":session})).await;
        assert_eq!(
            crate::permissions::rpc(proxy, operator, "health").await["ok"],
            true
        );
        db.pairing.revoke_token(&peer.device_id()).await.unwrap();
        tokio::join!(expect_revoked(ios), expect_revoked(android));
        lease.revoked().await.unwrap();
        assert!(
            db.pairing
                .recover_relay_grant(peer, expected)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            db.auth
                .verify_api_key(bearer.expose_secret())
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
        previous = Some((peer, receipt));
        probe.reply(json!({})).await;
    }
    assert!(child.wait().await.unwrap().success());
    server.abort();
    let _ = server.await;
    db.pool.close().await;
    eprintln!("Confirmed Sheprd grant ACK, restart, three 4003 closes and fresh enrollment passed");
}

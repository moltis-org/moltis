//! The grant ceiling is enforced by the production router and live services.
//! The provider registry is deliberately empty. An authorized turn reaches
//! model selection and returns UNAVAILABLE without contacting a provider.
use std::{net::SocketAddr, sync::Arc, time::Duration};

use {
    axum::{middleware::from_fn, routing::post},
    futures::{SinkExt, StreamExt},
    moltis_auth::{AuthMode, ResolvedAuth},
    moltis_gateway::{
        approval::LiveExecApprovalService,
        broadcast::{BroadcastOpts, broadcast},
        chat::{GatewayChatRuntime, LiveChatService, LiveModelService},
        methods::MethodRegistry,
        pairing::relay::RelayAccess,
        services::GatewayServices,
        session::LiveSessionService,
        state::GatewayState,
    },
    moltis_httpd::{
        auth_middleware::require_write_middleware,
        server::{build_gateway_base, finalize_gateway_app},
        upload_routes::session_upload,
    },
    moltis_providers::ProviderRegistry,
    moltis_sessions::{metadata::SqliteSessionMetadata, store::SessionStore},
    moltis_tools::approval::{ApprovalDecision, ApprovalManager},
    secrecy::ExposeSecret,
    serde_json::{Value, json},
    tokio::{net::TcpListener, sync::RwLock, time::timeout},
    tokio_tungstenite::tungstenite::Message,
};

use crate::{Socket, Stores, connect, peer};

async fn receive(ws: &mut Socket) -> Value {
    let msg = timeout(Duration::from_secs(5), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}

async fn call(ws: &mut Socket, method: &str, params: Value) -> Value {
    let request = json!({"type":"req", "id":"test", "method":method, "params":params});
    ws.send(Message::Text(request.to_string().into()))
        .await
        .unwrap();
    let result = receive(ws).await;
    assert_eq!(result["id"], "test", "unexpected push during {method}");
    result
}

pub(crate) async fn deny(ws: &mut Socket, method: &str, params: Value) {
    let result = call(ws, method, params).await;
    assert_eq!(result["error"]["code"], "FORBIDDEN", "{method}");
    assert!(result.get("payload").is_none());
}

pub(crate) async fn rpc(addr: SocketAddr, bearer: &str, method: &str) -> Value {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://{addr}/api/rpc"))
        .bearer_auth(bearer)
        .json(&json!({"method":method,"params":{}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn only_selected_private_chats_and_opted_in_approvals_cross_the_grant() {
    let dir = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(dir.path().to_owned());
    moltis_config::set_data_dir(dir.path().to_owned());
    let db = Stores::open(dir.path()).await;
    let mut projects = sqlx::migrate!("../projects/migrations");
    projects
        .set_ignore_missing(true)
        .run(&db.pool)
        .await
        .unwrap();
    moltis_sessions::run_migrations(&db.pool).await.unwrap();
    db.auth
        .set_initial_password(&uuid::Uuid::new_v4().to_string())
        .await
        .unwrap();
    let store = Arc::new(SessionStore::new(dir.path().join("sessions")));
    let meta = Arc::new(SqliteSessionMetadata::new(db.pool.clone()));
    for key in [
        "session:a",
        "session:channel",
        "session:node",
        "cron:restricted",
    ] {
        meta.upsert(key, None).await.unwrap();
    }
    meta.set_channel_binding("session:channel", Some("bound".into()))
        .await;
    meta.set_node_id("session:node", Some("node"))
        .await
        .unwrap();
    store
        .append("session:a", &json!({"role":"user","content":"hello"}))
        .await
        .unwrap();
    store
        .append("session:a", &json!({"role":"tool","content":"private"}))
        .await
        .unwrap();
    let mgr = Arc::new(ApprovalManager::default());
    let providers = Arc::new(RwLock::new(ProviderRegistry::empty()));
    let disabled = Default::default();
    let mut services = GatewayServices::noop()
        .with_session(Arc::new(LiveSessionService::new(
            store.clone(),
            meta.clone(),
        )))
        .with_session_metadata(meta.clone())
        .with_session_store(store.clone());
    services.exec_approval = Arc::new(LiveExecApprovalService::new(mgr.clone()));
    services.model = Arc::new(LiveModelService::new(
        providers.clone(),
        disabled,
        Vec::new(),
    ));
    let mut state = GatewayState::new(
        ResolvedAuth {
            mode: AuthMode::Token,
            token: None,
            password: None,
        },
        services,
    );
    let gateway = Arc::get_mut(&mut state).unwrap();
    gateway.behind_proxy = true;
    gateway.pairing_store = Some(db.pairing.clone());
    gateway.credential_store = Some(db.auth.clone());
    state.set_chat(Arc::new(LiveChatService::new(
        providers,
        Default::default(),
        GatewayChatRuntime::from_state(state.clone()),
        store.clone(),
        meta.clone(),
    )));
    let (router, app) = build_gateway_base(
        state.clone(),
        Arc::new(MethodRegistry::new()),
        #[cfg(feature = "push-notifications")]
        None,
        None,
    );
    let router = router.route(
        "/api/sessions/{session_key}/upload",
        post(session_upload).layer(from_fn(require_write_middleware)),
    );
    let app = finalize_gateway_app(router, app, false);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let (other, mut other_result) = mgr.create_request("sibling", Some("session:other")).await;
    let (global, mut global_result) = mgr.create_request("global", None).await;
    let (id, mut decision) = mgr.create_request("selected", Some("session:a")).await;
    for access in [RelayAccess::Chat, RelayAccess::ChatAndApprovals] {
        let pending = db
            .pairing
            .prepare_relay_grant(peer(), access)
            .await
            .unwrap();
        let key = pending.operator_key().clone();
        let token = pending.device_token().clone();
        let key = key.expose_secret();
        db.pairing
            .activate_relay_grant(peer(), &pending.grant_id(), pending)
            .await
            .unwrap();
        let scopes = db.auth.verify_api_key(key).await.unwrap().unwrap().scopes;
        let (_, ordinary) = db
            .auth
            .create_api_key("desktop", Some(&scopes))
            .await
            .unwrap();
        assert_eq!(rpc(addr, key, "health").await["ok"], true);
        assert_eq!(
            rpc(addr, key, "sessions.list").await["payload"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            rpc(addr, key, "channels.senders.list").await["error"]["code"],
            "FORBIDDEN"
        );
        assert_eq!(
            rpc(addr, key, "chat.send").await["error"]["code"],
            "FORBIDDEN"
        );
        assert_eq!(
            rpc(addr, &ordinary, "sessions.list").await["payload"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        for path in ["/api/auth/api-keys", "/health", "/graphql"] {
            let response = http
                .get(format!("http://{addr}{path}"))
                .bearer_auth(key)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 403, "{path}");
        }
        #[cfg(feature = "graphql")]
        check_graphql(addr, key).await;
        let mut node = connect(
            addr,
            None,
            json!({"deviceToken":token.expose_secret()}),
            true,
        )
        .await;
        deny(&mut node, "sessions.switch", json!({"key":"session:a"})).await;
        deny(&mut node, "node.event", json!({})).await;
        let mut frame = connect(addr, None, json!({"api_key":key}), true).await;
        let mut ws = connect(addr, Some(key), json!({"api_key":key}), true).await;
        for socket in [&mut ws, &mut frame] {
            for method in [
                "channels.senders.list",
                "channels.senders.approve",
                "channels.senders.deny",
                "node.list",
                "nodes.set_session",
                "cron.add",
                "config.get",
                "sessions.patch",
                "sessions.delete",
                "chat.send_sync",
                "subscribe",
                "events.subscribe",
            ] {
                deny(socket, method, json!({"events":["*"]})).await;
            }
        }
        for bad in [
            "session:channel",
            "session:node",
            "cron:restricted",
            "../session:a",
        ] {
            deny(&mut ws, "sessions.switch", json!({"key":bad})).await;
        }
        let upload = |suffix: &str| {
            http.post(format!(
                "http://{addr}/api/sessions/session%3Aa/upload{suffix}"
            ))
            .bearer_auth(key)
            .header("Content-Type", "text/plain")
            .header("X-Filename", format!("{access:?}.txt"))
            .body("hello")
        };
        assert_eq!(upload("").send().await.unwrap().status(), 403);
        let snapshot = call(&mut ws, "sessions.switch", json!({"key":"session:a"})).await;
        assert_eq!(
            snapshot["payload"]["entry"]["key"], "session:a",
            "{snapshot}"
        );
        let current = json!({"sessionKey":"session:a"});
        let history = call(&mut ws, "chat.history", current.clone()).await;
        assert_eq!(history["payload"], snapshot["payload"]["history"]);
        assert_eq!(history["payload"].as_array().unwrap().len(), 1);
        assert_eq!(history["payload"][0]["content"], "hello");
        assert_eq!(
            call(&mut ws, "chat.peek", current.clone()).await["payload"]["active"],
            false
        );
        assert_eq!(
            call(&mut ws, "chat.abort", current.clone()).await["payload"]["aborted"],
            false
        );
        deny(&mut frame, "chat.history", current.clone()).await;
        assert_eq!(
            upload("?transcribe=true").send().await.unwrap().status(),
            403
        );
        let uploaded: Value = upload("").send().await.unwrap().json().await.unwrap();
        assert_eq!(uploaded["size"], 5, "{uploaded}");
        assert_eq!(upload("").send().await.unwrap().status(), 409);
        if access == RelayAccess::ChatAndApprovals {
            deny(&mut ws, "chat.send", json!({"sessionKey":"session:a","text":"read","_document_files":[{"display_name":"a.txt","stored_filename":"Chat.txt","mime_type":"text/plain","size_bytes":5}]})).await;
        }
        for invalid in [
            json!({"sessionKey":"session:other","text":"hello"}),
            json!({"sessionKey":"session:a","text":" /sh ignored"}),
            json!({"sessionKey":"session:a","content":[{"type":"text","text":"/sh ignored"}]}),
            json!({"sessionKey":"session:a","text":"hi","_tool_policy":{"allow":["*"]}}),
            json!({"sessionKey":"session:a","text":"hi","_private_context":true}),
            json!({"sessionKey":"session:a","text":"hi","channel":{}}),
            json!({"sessionKey":"session:a","content":[{"type":"image_url","image_url":{"url":"https://example.invalid/"}}]}),
            json!({"sessionKey":"session:a","text":"hi","_document_files":[{"display_name":"x","stored_filename":"../bad","mime_type":"text/plain","size_bytes":5}]}),
        ] {
            deny(&mut ws, "chat.send", invalid).await;
        }
        for valid in [
            json!({"sessionKey":"session:a","text":"hello"}),
            json!({"sessionKey":"session:a","content":[{"type":"text","text":"look"},{"type":"image_url","image_url":{"url":"data:image/png;base64,iVBORw=="}}]}),
            json!({"sessionKey":"session:a","text":"read","_document_files":[{"display_name":"a.txt","stored_filename":uploaded["filename"],"mime_type":"text/plain","size_bytes":5}]}),
        ] {
            let result = call(&mut ws, "chat.send", valid).await;
            assert_eq!(result["error"]["code"], "UNAVAILABLE", "{result}");
        }
        for wrong in [&other, &global] {
            deny(
                &mut ws,
                "exec.approval.resolve",
                json!({"requestId":wrong,"decision":"approved"}),
            )
            .await;
        }
        deny(
            &mut ws,
            "exec.approval.request",
            json!({"sessionKey":"session:other"}),
        )
        .await;
        let resolve = json!({"requestId":id,"decision":"approved"});
        deny(&mut frame, "exec.approval.resolve", resolve.clone()).await;
        for (name, payload) in [
            ("channel", json!({"sessionKey":"session:a","code":"canary"})),
            (
                "chat",
                json!({"sessionKey":"session:other","state":"delta"}),
            ),
            (
                "chat",
                json!({"sessionKey":"session:a","state":"tool_call_start","input":"canary"}),
            ),
            (
                "exec.approval.requested",
                json!({"sessionKey":"session:other","requestId":other}),
            ),
            (
                "exec.approval.requested",
                json!({"sessionKey":"session:a","requestId":id,"command":"selected"}),
            ),
            (
                "chat",
                json!({"sessionKey":"session:a","state":"delta","text":"visible"}),
            ),
        ] {
            broadcast(&state, name, payload, BroadcastOpts::default()).await;
        }
        if access == RelayAccess::ChatAndApprovals {
            let signal = receive(&mut ws).await;
            assert_eq!(signal["payload"]["requestId"], id);
            assert!(signal["payload"].get("command").is_none());
        }
        assert_eq!(receive(&mut ws).await["payload"]["text"], "visible");
        let list = call(&mut ws, "exec.approval.request", current.clone()).await;
        if access == RelayAccess::Chat {
            assert_eq!(list["error"]["code"], "FORBIDDEN");
            deny(&mut ws, "exec.approval.resolve", resolve).await;
            assert!(decision.try_recv().is_err());
        } else {
            assert_eq!(list["payload"]["pending"], json!([id]));
            assert_eq!(list["payload"]["requests"][0]["command"], "selected");
            meta.set_channel_binding("session:a", Some("bound".into()))
                .await;
            deny(&mut ws, "exec.approval.resolve", resolve.clone()).await;
            deny(&mut ws, "chat.history", current.clone()).await;
            assert_eq!(upload("").send().await.unwrap().status(), 403);
            meta.set_channel_binding("session:a", None).await;
            assert_eq!(
                call(&mut ws, "exec.approval.resolve", resolve.clone()).await["ok"],
                true
            );
            assert_eq!(decision.try_recv().unwrap(), ApprovalDecision::Approved);
            deny(&mut ws, "exec.approval.resolve", resolve).await;
            for new_key in [
                uuid::Uuid::new_v4().to_string(),
                format!("session:{}", uuid::Uuid::new_v4()),
            ] {
                assert_eq!(
                    call(&mut ws, "sessions.switch", json!({"key":new_key})).await["payload"]["entry"]
                        ["key"],
                    new_key
                );
            }
        }
        db.pairing.revoke_token(&peer().device_id()).await.unwrap();
        crate::expect_revoked(ws).await;
        crate::expect_revoked(frame).await;
        crate::expect_revoked(node).await;
        let response = http
            .post(format!("http://{addr}/api/rpc"))
            .bearer_auth(key)
            .json(&json!({"method":"health"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
    }
    assert!(other_result.try_recv().is_err());
    assert!(global_result.try_recv().is_err());
    server.abort();
    moltis_config::clear_config_dir();
    moltis_config::clear_data_dir();
}

#[cfg(feature = "graphql")]
async fn check_graphql(addr: SocketAddr, key: &str) {
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let query = |q: &str| {
        http.post(format!("http://{addr}/graphql"))
            .bearer_auth(key)
            .json(&json!({"query":q}))
    };
    let result: Value = query("query FetchSessions { sessions { list { ...SessionFields } } models { list { id name provider } } } fragment SessionFields on SessionEntry { id key label model preview createdAt updatedAt messageCount lastSeenMessageCount archived __typename }")
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(
        result["data"]["sessions"]["list"][0]["key"], "session:a",
        "{result}"
    );
    assert_eq!(
        result["data"]["sessions"]["list"].as_array().unwrap().len(),
        1
    );
    assert_eq!(result["data"]["models"]["list"], json!([]));
    let found: Value =
        query("query SearchSessions { sessions { search(query: \"session:\") { key } } }")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
    assert_eq!(
        found["data"]["sessions"]["search"],
        json!([{"key":"session:a"}])
    );
    for operation in [
        "query FetchSessions { sessions { list { key } } stolen: config { get } }",
        "query { sessions { list { ...Admin } } } fragment Admin on SessionEntry { key nodeId }",
        "mutation { sessions { delete(key: \"session:a\") } }",
        "subscription { events { event } }",
    ] {
        let denied: Value = query(operation).send().await.unwrap().json().await.unwrap();
        assert!(
            denied["errors"].is_array() && denied["data"].is_null(),
            "{denied}"
        );
    }
}

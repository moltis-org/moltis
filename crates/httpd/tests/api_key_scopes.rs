//! End-to-end regression tests for scoped API-key authorization across
//! `/api/auth/*`, `/api/config*`, `/api/data/*`, `/api/terminal/*`, `/graphql`,
//! `/api/files/*`, `/api/env*`, `/api/ssh/*`, tunnels, sandbox/images, and
//! session upload routes.

#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(feature = "web-ui")]

use std::{net::SocketAddr, sync::Arc};

use {
    moltis_gateway::{
        auth::{self, CredentialStore},
        methods::MethodRegistry,
        services::GatewayServices,
        state::GatewayState,
    },
    moltis_httpd::server::{build_gateway_base, finalize_gateway_app},
    serde_json::json,
    tokio::net::TcpListener,
    tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest},
};

struct TestCluster {
    addr: SocketAddr,
    store: Arc<CredentialStore>,
    read_key: String,
    write_key: String,
    pairing_key: String,
    admin_key: String,
    session_cookie: String,
    _tmp: tempfile::TempDir,
}

async fn start_scoped_test_server() -> TestCluster {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());

    // Write a synthetic provider_keys.json and moltis.toml canary.
    std::fs::write(
        tmp.path().join("provider_keys.json"),
        r#"{"openai":{"apiKey":"sk-canary-secret"}}"#,
    )
    .unwrap();
    std::fs::write(tmp.path().join("moltis.toml"), "[server]\nport = 18789\n").unwrap();

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    let auth_config = moltis_config::AuthConfig::default();
    let store = Arc::new(
        CredentialStore::with_config(pool, &auth_config)
            .await
            .unwrap(),
    );
    store
        .set_initial_password("test-admin-password-123456")
        .await
        .unwrap();

    let (_, read_key) = store
        .create_api_key("readonly", Some(&["operator.read".to_string()]))
        .await
        .unwrap();
    let (_, write_key) = store
        .create_api_key("writeonly", Some(&["operator.write".to_string()]))
        .await
        .unwrap();
    let (_, pairing_key) = store
        .create_api_key("pairingonly", Some(&["operator.pairing".to_string()]))
        .await
        .unwrap();
    let (_, admin_key) = store
        .create_api_key("admin", Some(&["operator.admin".to_string()]))
        .await
        .unwrap();
    let token = store.create_session().await.unwrap();
    let session_cookie = format!("moltis_session={token}");

    let resolved_auth = auth::resolve_auth(None, None);
    let services = GatewayServices::noop();
    let state = GatewayState::with_options(
        resolved_auth,
        services,
        moltis_config::MoltisConfig::default(),
        None,
        Some(Arc::clone(&store)),
        None,
        false, // localhost_only
        true,  // behind_proxy (treat as remote so full auth is enforced)
        false,
        false,
        None,
        None,
        Arc::new(moltis_code_index::CodeIndex::config_only(
            moltis_code_index::CodeIndexConfig::default(),
        )),
        18789,
        false,
        None,
        None,
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "vault")]
        None,
    );
    let methods = Arc::new(MethodRegistry::new());
    #[cfg(feature = "push-notifications")]
    let (router, app_state) = build_gateway_base(state, methods, None, None);
    #[cfg(not(feature = "push-notifications"))]
    let (router, app_state) = build_gateway_base(state, methods, None);

    let router = router.merge(moltis_web::web_routes());
    #[cfg(feature = "ngrok")]
    let router = router.nest("/api/ngrok", moltis_httpd::ngrok_routes::ngrok_router());
    #[cfg(feature = "cloudflare-tunnel")]
    let router = router.nest(
        "/api/cloudflare-tunnel",
        moltis_httpd::cloudflare_tunnel_routes::cloudflare_tunnel_router(),
    );
    #[cfg(feature = "tailscale")]
    let router = router.nest(
        "/api/tailscale",
        moltis_httpd::tailscale_routes::tailscale_router(),
    );
    #[cfg(feature = "netbird")]
    let router = router.nest(
        "/api/netbird",
        moltis_httpd::netbird_routes::netbird_router(),
    );
    let app = finalize_gateway_app(router, app_state, false);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    TestCluster {
        addr,
        store,
        read_key,
        write_key,
        pairing_key,
        admin_key,
        session_cookie,
        _tmp: tmp,
    }
}

#[tokio::test]
#[serial_test::serial(config_dir)]
async fn scoped_non_admin_keys_cannot_access_auth_credential_management_routes() {
    let cluster = start_scoped_test_server().await;
    let client = reqwest::Client::new();
    let base = format!("http://{}", cluster.addr);

    for (label, key) in [
        ("operator.read", &cluster.read_key),
        ("operator.write", &cluster.write_key),
        ("operator.pairing", &cluster.pairing_key),
    ] {
        // Attempt to mint an operator.admin key with a non-admin key.
        let resp = client
            .post(format!("{base}/api/auth/api-keys"))
            .bearer_auth(key)
            .json(&json!({ "label": "escalated", "scopes": ["operator.admin"] }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            403,
            "{label} must not mint operator.admin key"
        );

        // Attempt to mint an unscoped (full access) key.
        let resp = client
            .post(format!("{base}/api/auth/api-keys"))
            .bearer_auth(key)
            .json(&json!({ "label": "unscoped" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not mint unscoped key");

        // Attempt to list or revoke API keys.
        let resp = client
            .get(format!("{base}/api/auth/api-keys"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not list API keys");

        let resp = client
            .delete(format!("{base}/api/auth/api-keys/1"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not revoke API keys");

        // Attempt password change, auth reset, and passkey management.
        let resp = client
            .post(format!("{base}/api/auth/password/change"))
            .bearer_auth(key)
            .json(&json!({ "current_password": "wrong", "new_password": "new-password-123456" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not change password");

        let resp = client
            .post(format!("{base}/api/auth/reset"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not reset auth");

        let resp = client
            .get(format!("{base}/api/auth/passkeys"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not list passkeys");

        let resp = client
            .delete(format!("{base}/api/auth/passkeys/1"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not remove passkeys");

        let resp = client
            .patch(format!("{base}/api/auth/passkeys/1"))
            .bearer_auth(key)
            .json(&json!({ "name": "hacked" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not rename passkeys");

        let resp = client
            .post(format!("{base}/api/auth/passkey/register/begin"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "{label} must not register passkeys");

        #[cfg(feature = "vault")]
        {
            for (path, payload) in [
                ("/api/auth/vault/initialize", json!({ "password": "test" })),
                ("/api/auth/vault/unlock", json!({ "password": "test" })),
                (
                    "/api/auth/vault/recovery",
                    json!({ "recovery_key": "test" }),
                ),
                ("/api/auth/vault/disable", json!({})),
            ] {
                let resp = client
                    .post(format!("{base}{path}"))
                    .bearer_auth(key)
                    .json(&payload)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 403, "{label} must not call {path}");
            }
        }
    }

    // Valid browser session and operator.admin API key can manage API keys.
    let session_mint = client
        .post(format!("{base}/api/auth/api-keys"))
        .header("Cookie", &cluster.session_cookie)
        .json(&json!({ "label": "from-session", "scopes": ["operator.read"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(session_mint.status(), 200);

    let admin_mint = client
        .post(format!("{base}/api/auth/api-keys"))
        .bearer_auth(&cluster.admin_key)
        .json(&json!({ "label": "from-admin-key", "scopes": ["operator.read"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(admin_mint.status(), 200);
    let minted_id = admin_mint.json::<serde_json::Value>().await.unwrap()["id"]
        .as_i64()
        .unwrap();

    let admin_revoke = client
        .delete(format!("{base}/api/auth/api-keys/{minted_id}"))
        .bearer_auth(&cluster.admin_key)
        .send()
        .await
        .unwrap();
    assert_eq!(admin_revoke.status(), 200);
    assert!(cluster.store.is_setup_complete());
}

#[tokio::test]
#[serial_test::serial(config_dir)]
async fn config_and_data_routes_require_admin_scope() {
    let cluster = start_scoped_test_server().await;
    let client = reqwest::Client::new();
    let base = format!("http://{}", cluster.addr);

    for (label, key) in [
        ("operator.read", &cluster.read_key),
        ("operator.write", &cluster.write_key),
    ] {
        // GET /api/config and sibling config endpoints require operator.admin.
        for path in [
            "/api/config",
            "/api/config/template",
            "/api/config/provenance",
        ] {
            let resp = client
                .get(format!("{base}{path}"))
                .bearer_auth(key)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 403, "{label} must be denied GET {path}");
        }

        for (path, payload) in [
            ("/api/config", json!({ "toml": "" })),
            ("/api/config/validate", json!({ "toml": "" })),
            ("/api/restart", json!({})),
            ("/api/system/update", json!({})),
        ] {
            let resp = client
                .post(format!("{base}{path}"))
                .bearer_auth(key)
                .json(&payload)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 403, "{label} must be denied POST {path}");
        }

        // /api/data/export, /api/data/import, and /api/data/import/preview require operator.admin.
        let export = client
            .get(format!("{base}/api/data/export"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(export.status(), 403, "{label} must be denied data export");

        let import = client
            .post(format!("{base}/api/data/import?conflict=overwrite"))
            .bearer_auth(key)
            .body(vec![1u8, 2, 3])
            .send()
            .await
            .unwrap();
        assert_eq!(import.status(), 403, "{label} must be denied data import");

        let preview = client
            .post(format!("{base}/api/data/import/preview"))
            .bearer_auth(key)
            .body(vec![1u8, 2, 3])
            .send()
            .await
            .unwrap();
        assert_eq!(
            preview.status(),
            403,
            "{label} must be denied data import preview"
        );
    }

    // Valid operator.admin key and browser session still succeed.
    let admin_cfg = client
        .get(format!("{base}/api/config"))
        .bearer_auth(&cluster.admin_key)
        .send()
        .await
        .unwrap();
    assert_eq!(admin_cfg.status(), 200);

    let session_cfg = client
        .get(format!("{base}/api/config"))
        .header("Cookie", &cluster.session_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(session_cfg.status(), 200);

    let admin_export = client
        .get(format!("{base}/api/data/export"))
        .bearer_auth(&cluster.admin_key)
        .send()
        .await
        .unwrap();
    assert_eq!(admin_export.status(), 200);
}

#[tokio::test]
#[serial_test::serial(config_dir)]
async fn host_terminal_http_and_websocket_require_admin_scope() {
    let cluster = start_scoped_test_server().await;
    let client = reqwest::Client::new();
    let base = format!("http://{}", cluster.addr);

    for (label, key) in [
        ("operator.read", &cluster.read_key),
        ("operator.write", &cluster.write_key),
    ] {
        // Terminal window list and create endpoints require admin.
        let list = client
            .get(format!("{base}/api/terminal/windows"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(
            list.status(),
            403,
            "{label} must be denied GET /api/terminal/windows"
        );

        let create = client
            .post(format!("{base}/api/terminal/windows"))
            .bearer_auth(key)
            .json(&json!({ "name": "pwn" }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            create.status(),
            403,
            "{label} must be denied POST /api/terminal/windows"
        );

        // Host terminal WebSocket upgrade must return 403 for non-admin keys.
        let mut req = format!("ws://{}/api/terminal/ws", cluster.addr)
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("Authorization", format!("Bearer {key}").parse().unwrap());
        let ws_err = connect_async(req)
            .await
            .expect_err("non-admin key must not upgrade terminal WebSocket");
        match ws_err {
            tokio_tungstenite::tungstenite::Error::Http(resp) => {
                assert_eq!(
                    resp.status(),
                    403,
                    "{label} should receive 403 on terminal WS upgrade"
                );
            },
            other => panic!("expected HTTP 403 error for {label}, got: {other:?}"),
        }
    }

    // Invalid key returns 401 on terminal WS upgrade.
    let mut bad_req = format!("ws://{}/api/terminal/ws", cluster.addr)
        .into_client_request()
        .unwrap();
    bad_req
        .headers_mut()
        .insert("Authorization", "Bearer mk_invalid".parse().unwrap());
    let ws_err = connect_async(bad_req)
        .await
        .expect_err("invalid key must not upgrade terminal WebSocket");
    match ws_err {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            assert_eq!(resp.status(), 401);
        },
        other => panic!("expected HTTP 401 error, got: {other:?}"),
    }

    // Admin API key can access terminal windows endpoint.
    let admin_list = client
        .get(format!("{base}/api/terminal/windows"))
        .bearer_auth(&cluster.admin_key)
        .send()
        .await
        .unwrap();
    assert_eq!(admin_list.status(), 200);
}

#[cfg(feature = "graphql")]
#[tokio::test]
#[serial_test::serial(config_dir)]
async fn graphql_enforces_api_key_scopes_end_to_end() {
    let cluster = start_scoped_test_server().await;
    let client = reqwest::Client::new();
    let url = format!("http://{}/graphql", cluster.addr);

    // Read-only key cannot run heartbeat.update mutation.
    let resp: serde_json::Value = client
        .post(&url)
        .bearer_auth(&cluster.read_key)
        .json(&json!({ "query": r#"mutation { heartbeat { update(input: "{}") { ok } } }"# }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(resp["data"].is_null());
    assert!(
        resp["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("missing scope 'operator.write'")
    );
    assert_eq!(resp["errors"][0]["extensions"]["code"], "FORBIDDEN");

    // Read-only key cannot enter mcp.remove resolver (requires operator.admin).
    let resp: serde_json::Value = client
        .post(&url)
        .bearer_auth(&cluster.read_key)
        .json(&json!({
            "query": r#"mutation { mcp { remove(name: "zzz-nonexistent") { ok } } }"#
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(resp["data"].is_null());
    assert!(
        resp["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("missing scope 'operator.admin'")
    );

    // Read-only key cannot query sensitive config.get.
    let resp: serde_json::Value = client
        .post(&url)
        .bearer_auth(&cluster.read_key)
        .json(&json!({ "query": r#"query { config { get } }"# }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(resp["data"].is_null());
    assert!(
        resp["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("missing scope 'operator.admin'")
    );

    // Read-only key CAN run legitimate read queries.
    let resp: serde_json::Value = client
        .post(&url)
        .bearer_auth(&cluster.read_key)
        .json(&json!({ "query": r#"query { health { ok } }"# }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["data"]["health"]["ok"], true);
    assert!(resp.get("errors").is_none());

    // Write key can run write mutations, but not admin config mutations.
    let resp: serde_json::Value = client
        .post(&url)
        .bearer_auth(&cluster.write_key)
        .json(&json!({ "query": r#"mutation { heartbeat { update(input: "{}") { ok } } }"# }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["data"]["heartbeat"]["update"]["ok"], true);

    let resp: serde_json::Value = client
        .post(&url)
        .bearer_auth(&cluster.write_key)
        .json(&json!({ "query": r#"mutation { config { set(path: "a", value: "1") { ok } } }"# }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        resp["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("missing scope 'operator.admin'")
    );

    // Admin key and browser session can execute admin mutations.
    for (header_name, header_val) in [
        ("Authorization", format!("Bearer {}", cluster.admin_key)),
        ("Cookie", cluster.session_cookie.clone()),
    ] {
        let resp: serde_json::Value = client
            .post(&url)
            .header(header_name, header_val)
            .json(&json!({
                "query": r#"mutation { system { event(event: "ok") { ok } } }"#
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resp["data"]["system"]["event"]["ok"], true);
    }
}

#[tokio::test]
#[serial_test::serial(config_dir)]
async fn sibling_rest_routes_enforce_scopes() {
    let cluster = start_scoped_test_server().await;
    let client = reqwest::Client::new();
    let base = format!("http://{}", cluster.addr);

    // operator.read must be denied on env, ssh, sandbox mutations, tunnels, uploads, and file writes.
    let forbidden_gets = ["/api/env", "/api/ssh", "/api/ssh/doctor"];
    for path in forbidden_gets {
        let resp = client
            .get(format!("{base}{path}"))
            .bearer_auth(&cluster.read_key)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            403,
            "operator.read must be denied GET {path}"
        );
    }

    let forbidden_posts: &[(&str, serde_json::Value)] = &[
        ("/api/env", json!({ "key": "FOO", "value": "bar" })),
        ("/api/ssh/keys/generate", json!({ "name": "k" })),
        ("/api/ssh/host-key/scan", json!({ "target": "example.com" })),
        ("/api/ssh/doctor/test-active", json!({})),
        ("/api/sandbox/containers/clean", json!({})),
        ("/api/sandbox/containers/moltis-test/stop", json!({})),
        ("/api/sandbox/daemon/restart", json!({})),
        (
            "/api/images/build",
            json!({ "name": "x", "packages": ["curl"] }),
        ),
        (
            "/api/images/check-packages",
            json!({ "packages": ["curl"] }),
        ),
        ("/api/files/directories", json!({ "path": "dir" })),
        (
            "/api/files/move",
            json!({ "source": "a", "destination": "b" }),
        ),
    ];
    for (path, body) in forbidden_posts {
        let resp = client
            .post(format!("{base}{path}"))
            .bearer_auth(&cluster.read_key)
            .json(body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            403,
            "operator.read must be denied POST {path}"
        );
    }

    #[cfg(feature = "ngrok")]
    {
        let resp = client
            .post(format!("{base}/api/ngrok/config"))
            .bearer_auth(&cluster.read_key)
            .json(&json!({ "enabled": false }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403);
    }
    #[cfg(feature = "cloudflare-tunnel")]
    {
        let resp = client
            .post(format!("{base}/api/cloudflare-tunnel/config"))
            .bearer_auth(&cluster.read_key)
            .json(&json!({ "enabled": false }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403);
    }
    #[cfg(feature = "tailscale")]
    {
        let resp = client
            .post(format!("{base}/api/tailscale/configure"))
            .bearer_auth(&cluster.read_key)
            .json(&json!({ "mode": "off" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403);
    }
    #[cfg(feature = "netbird")]
    {
        let resp = client
            .post(format!("{base}/api/netbird/configure"))
            .bearer_auth(&cluster.read_key)
            .json(&json!({ "mode": "off" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403);
    }

    let forbidden_puts: &[(&str, serde_json::Value)] = &[
        ("/api/images/default", json!({ "image": "ubuntu:latest" })),
        (
            "/api/sandbox/shared-home",
            json!({ "enabled": false, "path": null }),
        ),
        (
            "/api/sandbox/remote-backends",
            json!({ "backend": "vercel", "config": {} }),
        ),
    ];
    for (path, body) in forbidden_puts {
        let resp = client
            .put(format!("{base}{path}"))
            .bearer_auth(&cluster.read_key)
            .json(body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            403,
            "operator.read must be denied PUT {path}"
        );
    }

    for path in [
        "/api/env/1",
        "/api/ssh/keys/1",
        "/api/ssh/targets/1",
        "/api/images/cached",
        "/api/images/cached/tag",
        "/api/sandbox/containers/moltis-test",
    ] {
        let resp = client
            .delete(format!("{base}{path}"))
            .bearer_auth(&cluster.read_key)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            403,
            "operator.read must be denied DELETE {path}"
        );
    }

    // Session upload requires operator.write.
    let upload = client
        .post(format!("{base}/api/sessions/main/upload"))
        .bearer_auth(&cluster.read_key)
        .body(vec![1u8, 2, 3])
        .send()
        .await
        .unwrap();
    assert_eq!(upload.status(), 403);

    // Legitimate read endpoints still work for operator.read.
    for path in [
        "/api/bootstrap",
        "/api/sessions",
        "/api/mcp",
        "/api/hooks",
        "/api/images/default",
        "/api/sandbox/shared-home",
    ] {
        let resp = client
            .get(format!("{base}{path}"))
            .bearer_auth(&cluster.read_key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "operator.read should allow GET {path}");
    }

    // operator.pairing-only key cannot access read endpoints.
    for path in ["/api/bootstrap", "/api/sessions", "/api/logs/download"] {
        let resp = client
            .get(format!("{base}{path}"))
            .bearer_auth(&cluster.pairing_key)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            403,
            "operator.pairing must be denied GET {path}"
        );
    }
}

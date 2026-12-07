use super::*;

fn json_passkey_finish_body(setup_code: Option<&str>) -> String {
    let mut payload = serde_json::json!({
        "challenge_id": "test-challenge",
        "name": "Test Passkey",
        "credential": {
            "id": "Y3JlZC1pZA",
            "rawId": "Y3JlZC1pZA",
            "type": "public-key",
            "response": {
                "attestationObject": "o2NmbXRkbm9uZWdhdHRTdG10oGhhdXRoRGF0YVk",
                "clientDataJSON": "eyJ0eXBlIjoid2ViYXV0aG4uY3JlYXRlIn0"
            },
            "extensions": {}
        }
    });
    if let Some(code) = setup_code {
        payload["setup_code"] = serde_json::Value::String(code.to_owned());
    }
    payload.to_string()
}

/// Start a test server backed by a persistent SQLite file on disk, optionally
/// running the real startup setup-code initialization.
#[cfg(feature = "web-ui")]
async fn start_file_backed_auth_server(
    db_path: &std::path::Path,
    localhost_only: bool,
    behind_proxy: bool,
    run_startup_setup_code: bool,
) -> (
    SocketAddr,
    Arc<CredentialStore>,
    Arc<GatewayState>,
    Option<String>,
) {
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());
    let pool = sqlx::SqlitePool::connect(&db_url).await.unwrap();
    let auth_config = moltis_config::AuthConfig::default();
    let cred_store = Arc::new(
        CredentialStore::with_config(pool, &auth_config)
            .await
            .unwrap(),
    );

    let resolved_auth = auth::resolve_auth(None, None);
    let services = GatewayServices::noop();
    let state = GatewayState::with_options(
        resolved_auth,
        services,
        moltis_config::MoltisConfig::default(),
        None,
        Some(Arc::clone(&cred_store)),
        None,
        localhost_only,
        behind_proxy,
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

    let startup_code = if run_startup_setup_code {
        auth::ensure_startup_setup_code(&state, &cred_store, None).await
    } else {
        None
    };

    let state_clone = Arc::clone(&state);
    let methods = Arc::new(MethodRegistry::new());
    #[cfg(feature = "push-notifications")]
    let (router, app_state) = build_gateway_base(state, methods, None, None);
    #[cfg(not(feature = "push-notifications"))]
    let (router, app_state) = build_gateway_base(state, methods, None);

    let router = router.merge(moltis_web::web_routes());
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
    (addr, cred_store, state_clone, startup_code)
}

/// Regression test: after `POST /api/auth/reset` and a gateway restart behind
/// a proxy, startup must mint a fresh setup code and remote setup must reject
/// attempts without (or with the stale pre-restart) setup code, succeeding only
/// when the newly generated setup code is presented.
#[cfg(feature = "web-ui")]
#[tokio::test]
pub(super) async fn reset_and_restart_behind_proxy_requires_new_setup_code() {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    let db_path = tmp.path().join("moltis.db");

    // 1. Initial boot, configure password, then reset auth via HTTP API.
    let (addr1, store1, state1, _initial_code) =
        start_file_backed_auth_server(&db_path, false, true, true).await;
    set_initial_test_password(&store1).await;
    let token = store1.create_session().await.unwrap();

    let client = reqwest::Client::new();
    let reset_resp = client
        .post(format!("http://{addr1}/api/auth/reset"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(reset_resp.status(), 200);

    let pre_restart_code = state1
        .inner
        .read()
        .await
        .setup_code
        .as_ref()
        .expect("reset should generate an in-memory setup code")
        .expose_secret()
        .clone();

    // 2. Simulate full gateway restart on the same persisted SQLite DB.
    let (addr2, store2, state2, restarted_code) =
        start_file_backed_auth_server(&db_path, false, true, true).await;
    assert!(
        store2.is_auth_disabled(),
        "auth_disabled must still be persisted across restart"
    );
    assert!(!store2.is_setup_complete());
    let new_code = restarted_code.expect("restart after auth reset must mint a fresh setup code");
    assert_eq!(new_code.len(), 8);

    // Status must advertise setup_required and setup_code_required.
    let status_resp = client
        .get(format!("http://{addr2}/api/auth/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(status_resp.status(), 200);
    let status: serde_json::Value = status_resp.json().await.unwrap();
    assert_eq!(status["authenticated"], false);
    assert_eq!(status["setup_required"], true);
    assert_eq!(status["auth_disabled"], true);
    assert_eq!(status["setup_code_required"], true);

    let attacker_password = generated_password();

    // 3. Remote setup WITHOUT a setup code must fail with 403.
    let no_code_resp = client
        .post(format!("http://{addr2}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password(&attacker_password))
        .send()
        .await
        .unwrap();
    assert_eq!(no_code_resp.status(), 403);
    assert!(!store2.is_setup_complete());
    assert!(!store2.has_password().await.unwrap());

    // 4. Remote setup with a stale/wrong setup code must fail with 403.
    let wrong_code = if pre_restart_code != new_code {
        pre_restart_code
    } else {
        different_setup_code(&new_code)
    };
    let stale_code_resp = client
        .post(format!("http://{addr2}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(
            &attacker_password,
            &wrong_code,
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(stale_code_resp.status(), 403);
    assert!(!store2.is_setup_complete());

    // 5. Remote passkey setup (both begin and finish) WITHOUT or WITH wrong setup
    // code must fail with 403; providing the valid setup code passes setup-code
    // validation (reaching 501 passkeys-not-configured on this test server).
    let passkey_resp = client
        .post(format!(
            "http://{addr2}/api/auth/setup/passkey/register/begin"
        ))
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(passkey_resp.status(), 403);

    let passkey_finish_missing = client
        .post(format!(
            "http://{addr2}/api/auth/setup/passkey/register/finish"
        ))
        .header("Content-Type", "application/json")
        .body(json_passkey_finish_body(None))
        .send()
        .await
        .unwrap();
    assert_eq!(passkey_finish_missing.status(), 403);

    let passkey_finish_wrong = client
        .post(format!(
            "http://{addr2}/api/auth/setup/passkey/register/finish"
        ))
        .header("Content-Type", "application/json")
        .body(json_passkey_finish_body(Some(&wrong_code)))
        .send()
        .await
        .unwrap();
    assert_eq!(passkey_finish_wrong.status(), 403);

    let passkey_finish_valid = client
        .post(format!(
            "http://{addr2}/api/auth/setup/passkey/register/finish"
        ))
        .header("Content-Type", "application/json")
        .body(json_passkey_finish_body(Some(&new_code)))
        .send()
        .await
        .unwrap();
    assert_eq!(
        passkey_finish_valid.status(),
        501,
        "valid setup code on passkey finish should pass setup-code gate and reach WebAuthn check"
    );

    // 6. Remote setup WITH the post-restart setup code succeeds.
    let operator_password = generated_password();
    let ok_resp = client
        .post(format!("http://{addr2}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&operator_password, &new_code))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), 200);
    let set_cookie = ok_resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(set_cookie.contains("moltis_session="));

    assert!(store2.is_setup_complete());
    assert!(!store2.is_auth_disabled());
    assert!(store2.verify_password(&operator_password).await.unwrap());
    assert!(state2.inner.read().await.setup_code.is_none());
    assert!(state2.inner.read().await.setup_code_created_at.is_none());

    std::mem::forget(tmp);
}

/// Regression test for `--bind 0.0.0.0` (non-loopback bind, `behind_proxy = false`)
/// where remote clients arrive with an external `Host` header or proxy header:
/// after reset + restart, remote setup requires the newly minted setup code.
#[cfg(feature = "web-ui")]
#[tokio::test]
pub(super) async fn reset_and_restart_non_loopback_bind_requires_setup_code() {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    let db_path = tmp.path().join("moltis.db");

    // Boot server 1 (non-localhost bind, not behind proxy), configure auth, reset.
    let (addr1, store1, _state1, _) =
        start_file_backed_auth_server(&db_path, false, false, true).await;
    set_initial_test_password(&store1).await;
    let token = store1.create_session().await.unwrap();

    let client = reqwest::Client::new();
    let reset_resp = client
        .post(format!("http://{addr1}/api/auth/reset"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(reset_resp.status(), 200);

    // Restart server 2 on same DB.
    let (addr2, store2, _state2, restarted_code) =
        start_file_backed_auth_server(&db_path, false, false, true).await;
    let new_code = restarted_code.expect("restart must generate a new setup code");

    // External Host header classifies the connection as remote (matches --bind 0.0.0.0).
    let status_resp = client
        .get(format!("http://{addr2}/api/auth/status"))
        .header("Host", "moltis.example.com:13131")
        .send()
        .await
        .unwrap();
    assert_eq!(status_resp.status(), 200);
    let status: serde_json::Value = status_resp.json().await.unwrap();
    assert_eq!(status["localhost_only"], false);
    assert_eq!(status["authenticated"], false);
    assert_eq!(status["setup_required"], true);
    assert_eq!(status["setup_code_required"], true);

    let password = generated_password();

    // Unauthenticated remote setup attempt without setup code is rejected.
    let unauth_resp = client
        .post(format!("http://{addr2}/api/auth/setup"))
        .header("Host", "moltis.example.com:13131")
        .header("Content-Type", "application/json")
        .body(json_password(&password))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_resp.status(), 403);
    assert!(!store2.is_setup_complete());

    // Providing the new setup code succeeds.
    let ok_resp = client
        .post(format!("http://{addr2}/api/auth/setup"))
        .header("Host", "moltis.example.com:13131")
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&password, &new_code))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), 200);
    assert!(store2.is_setup_complete());
    assert!(store2.verify_password(&password).await.unwrap());

    std::mem::forget(tmp);
}

/// Defense-in-depth fail-closed test: even if no setup code is present in
/// memory (`inner.setup_code` is `None`), remote setup MUST be refused and
/// `/api/auth/status` must still report `setup_code_required: true`.
#[cfg(feature = "web-ui")]
#[tokio::test]
pub(super) async fn remote_setup_refused_when_no_setup_code_is_active() {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    let db_path = tmp.path().join("moltis.db");

    // Persist an auth-reset DB state, then boot WITHOUT generating a setup code.
    let (_addr1, store1, _state1, _) =
        start_file_backed_auth_server(&db_path, false, true, false).await;
    set_initial_test_password(&store1).await;
    store1.reset_all().await.unwrap();

    let (addr2, store2, state2, startup_code) =
        start_file_backed_auth_server(&db_path, false, true, false).await;
    assert!(startup_code.is_none());
    assert!(state2.inner.read().await.setup_code.is_none());
    assert!(store2.is_auth_disabled());
    assert!(!store2.is_setup_complete());

    let client = reqwest::Client::new();

    // Status must never report setup_code_required: false for remote clients.
    let status_resp = client
        .get(format!("http://{addr2}/api/auth/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(status_resp.status(), 200);
    let status: serde_json::Value = status_resp.json().await.unwrap();
    assert_eq!(status["setup_required"], true);
    assert_eq!(status["setup_code_required"], true);

    let password = generated_password();

    // Remote password setup without a setup code is refused.
    let resp_no_code = client
        .post(format!("http://{addr2}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password(&password))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_no_code.status(), 403);
    assert!(!store2.is_setup_complete());
    assert!(!store2.has_password().await.unwrap());

    // Remote password setup with a guessed setup code is also refused.
    let resp_guessed = client
        .post(format!("http://{addr2}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&password, "12345678"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_guessed.status(), 403);
    assert!(!store2.is_setup_complete());

    // Remote passkey setup begin and finish are also refused when no code is active.
    let resp_passkey = client
        .post(format!(
            "http://{addr2}/api/auth/setup/passkey/register/begin"
        ))
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(resp_passkey.status(), 403);

    let resp_passkey_finish_missing = client
        .post(format!(
            "http://{addr2}/api/auth/setup/passkey/register/finish"
        ))
        .header("Content-Type", "application/json")
        .body(json_passkey_finish_body(None))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_passkey_finish_missing.status(), 403);

    let resp_passkey_finish_guessed = client
        .post(format!(
            "http://{addr2}/api/auth/setup/passkey/register/finish"
        ))
        .header("Content-Type", "application/json")
        .body(json_passkey_finish_body(Some("12345678")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_passkey_finish_guessed.status(), 403);

    std::mem::forget(tmp);
}

/// Removing the last passkey (when no password exists) flips `setup_complete`
/// back to false; the handler must mint a fresh setup code so remote setup
/// cannot proceed unauthenticated.
#[cfg(feature = "web-ui")]
#[tokio::test]
pub(super) async fn removing_last_passkey_mints_setup_code_for_remote_resetup() {
    let (addr, store, state) = start_proxied_server().await;
    let passkey_id = store
        .store_passkey(b"only-cred-id", "Only Key", b"serialized-passkey")
        .await
        .unwrap();
    assert!(store.is_setup_complete());
    assert!(state.inner.read().await.setup_code.is_none());

    let token = store.create_session().await.unwrap();
    let client = reqwest::Client::new();
    let delete_resp = client
        .delete(format!("http://{addr}/api/auth/passkeys/{passkey_id}"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(delete_resp.status(), 200);
    assert!(!store.is_setup_complete());

    let minted_code = state
        .inner
        .read()
        .await
        .setup_code
        .as_ref()
        .expect("removing last passkey must mint a fresh setup code")
        .expose_secret()
        .clone();

    let new_password = generated_password();
    let no_code_resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password(&new_password))
        .send()
        .await
        .unwrap();
    assert_eq!(no_code_resp.status(), 403);

    let with_code_resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&new_password, &minted_code))
        .send()
        .await
        .unwrap();
    assert_eq!(with_code_resp.status(), 200);
    assert!(store.verify_password(&new_password).await.unwrap());
}

/// Expired setup codes must be rejected with 410 Gone on both password and
/// passkey setup endpoints.
#[cfg(feature = "web-ui")]
#[tokio::test]
pub(super) async fn expired_setup_code_rejected_with_410_on_password_and_passkey_setup() {
    let (addr, store, state) = start_proxied_server().await;
    let code = generated_setup_code();
    {
        let mut inner = state.inner.write().await;
        inner.setup_code = Some(secrecy::Secret::new(code.clone()));
        inner.setup_code_created_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(31 * 60));
    }

    let client = reqwest::Client::new();
    let pw_resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&generated_password(), &code))
        .send()
        .await
        .unwrap();
    assert_eq!(pw_resp.status(), 410);
    assert!(!store.is_setup_complete());

    let pk_resp = client
        .post(format!(
            "http://{addr}/api/auth/setup/passkey/register/begin"
        ))
        .header("Content-Type", "application/json")
        .body(serde_json::json!({ "setup_code": code }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(pk_resp.status(), 410);

    let pk_finish_resp = client
        .post(format!(
            "http://{addr}/api/auth/setup/passkey/register/finish"
        ))
        .header("Content-Type", "application/json")
        .body(json_passkey_finish_body(Some(&code)))
        .send()
        .await
        .unwrap();
    assert_eq!(pk_finish_resp.status(), 410);
}

/// Non-regression: on a localhost-only server after reset + restart, direct
/// local loopback connections still retain Tier-2 access and can re-enable
/// password auth via Settings (`/api/auth/password/change`), which clears the
/// active setup code.
#[cfg(feature = "web-ui")]
#[tokio::test]
pub(super) async fn localhost_reset_and_restart_preserves_local_recovery_flow() {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    let db_path = tmp.path().join("moltis.db");

    let (_addr1, store1, _state1, _) =
        start_file_backed_auth_server(&db_path, true, false, true).await;
    set_initial_test_password(&store1).await;
    store1.reset_all().await.unwrap();

    let (addr2, store2, state2, restarted_code) =
        start_file_backed_auth_server(&db_path, true, false, true).await;
    assert!(restarted_code.is_some());

    let client = reqwest::Client::new();
    let status_resp = client
        .get(format!("http://{addr2}/api/auth/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(status_resp.status(), 200);
    let status: serde_json::Value = status_resp.json().await.unwrap();
    assert_eq!(status["authenticated"], true);
    assert_eq!(status["auth_disabled"], true);
    assert_eq!(status["setup_required"], false);
    assert_eq!(status["setup_code_required"], true);

    // Local user can re-enable auth via Settings (/api/auth/password/change).
    let new_password = generated_password();
    let change_resp = client
        .post(format!("http://{addr2}/api/auth/password/change"))
        .header("Content-Type", "application/json")
        .body(json_new_password(&new_password))
        .send()
        .await
        .unwrap();
    assert_eq!(change_resp.status(), 200);
    assert!(store2.is_setup_complete());
    assert!(!store2.is_auth_disabled());
    assert!(store2.verify_password(&new_password).await.unwrap());
    assert!(state2.inner.read().await.setup_code.is_none());

    std::mem::forget(tmp);
}

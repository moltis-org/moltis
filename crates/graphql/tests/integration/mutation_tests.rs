use {async_graphql::Request, serde_json::json};

use crate::common::{MockDispatch, authed_request, build_test_schema};

#[tokio::test]
async fn config_set_mutation() {
    let mock = MockDispatch::new();
    mock.set_response("config.set", json!({"ok": true}));
    let (schema, _) = build_test_schema(mock.clone());

    let res = schema
        .execute(authed_request(
            r#"mutation { config { set(path: "theme", value: "dark") { ok } } }"#,
        ))
        .await;

    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let (method, params) = mock.last_call().expect("should have called");
    assert_eq!(method, "config.set");
    assert_eq!(params["path"], "theme");
    assert_eq!(params["value"], "dark");
}

#[tokio::test]
async fn chat_send_mutation() {
    let mock = MockDispatch::new();
    mock.set_response("chat.send", json!({"ok": true, "sessionKey": "sess1"}));
    let (schema, _) = build_test_schema(mock.clone());

    let res = schema
        .execute(authed_request(
            r#"mutation { chat { send(message: "Hello", sessionKey: "sess1") { ok } } }"#,
        ))
        .await;

    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let (method, params) = mock.last_call().expect("should have called");
    assert_eq!(method, "chat.send");
    assert_eq!(params["message"], "Hello");
    assert_eq!(params["sessionKey"], "sess1");
}

async fn assert_requires_session_key(query: &str, label: &str) {
    let mock = MockDispatch::new();
    let (schema, _) = build_test_schema(mock);
    let res = schema.execute(authed_request(query)).await;
    assert!(
        !res.errors.is_empty(),
        "{label} without sessionKey should fail"
    );
}

#[tokio::test]
async fn chat_send_requires_session_key() {
    assert_requires_session_key(
        r#"mutation { chat { send(message: "Hello") { ok } } }"#,
        "send",
    )
    .await;
}

#[tokio::test]
async fn chat_abort_requires_session_key() {
    assert_requires_session_key(r#"mutation { chat { abort { ok } } }"#, "abort").await;
}

#[tokio::test]
async fn chat_cancel_queued_requires_session_key() {
    assert_requires_session_key(
        r#"mutation { chat { cancelQueued { ok } } }"#,
        "cancelQueued",
    )
    .await;
}

#[tokio::test]
async fn chat_clear_requires_session_key() {
    assert_requires_session_key(r#"mutation { chat { clear { ok } } }"#, "clear").await;
}

#[tokio::test]
async fn chat_compact_requires_session_key() {
    assert_requires_session_key(r#"mutation { chat { compact { ok } } }"#, "compact").await;
}

#[tokio::test]
async fn chat_history_requires_session_key() {
    assert_requires_session_key(r#"query { chat { history } }"#, "history").await;
}

#[tokio::test]
async fn chat_context_requires_session_key() {
    assert_requires_session_key(r#"query { chat { context } }"#, "context").await;
}

#[tokio::test]
async fn chat_raw_prompt_requires_session_key() {
    assert_requires_session_key(r#"query { chat { rawPrompt { prompt } } }"#, "rawPrompt").await;
}

#[tokio::test]
async fn chat_full_context_requires_session_key() {
    assert_requires_session_key(r#"query { chat { fullContext } }"#, "fullContext").await;
}

#[tokio::test]
async fn agents_update_identity_mutation_returns_ok_on_success() {
    let mock = MockDispatch::new();
    mock.set_response(
        "agent.identity.update",
        json!({
            "name": "Rex",
            "user_name": "Alice",
        }),
    );
    let (schema, _) = build_test_schema(mock.clone());

    let res = schema
        .execute(authed_request(
            r#"mutation { agents { updateIdentity(input: { user_location: { latitude: 37.7749, longitude: -122.4194 } }) { ok } } }"#,
        ))
        .await;

    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let data = res.data.into_json().expect("json");
    assert_eq!(data["agents"]["updateIdentity"]["ok"], true);

    let (method, params) = mock.last_call().expect("should have called");
    assert_eq!(method, "agent.identity.update");
    assert_eq!(params["user_location"]["latitude"], 37.7749);
    assert_eq!(params["user_location"]["longitude"], -122.4194);
}

#[tokio::test]
async fn agents_update_identity_accepts_json_string_payload() {
    let mock = MockDispatch::new();
    mock.set_response("agent.identity.update", json!({ "name": "Rex" }));
    let (schema, _) = build_test_schema(mock.clone());

    let res = schema
        .execute(authed_request(
            "mutation { agents { updateIdentity(input: \"{\\\"user_location\\\":{\\\"latitude\\\":37.0,\\\"longitude\\\":-122.0}}\") { ok } } }",
        ))
        .await;

    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let (method, params) = mock.last_call().expect("should have called");
    assert_eq!(method, "agent.identity.update");
    assert_eq!(params["user_location"]["latitude"], 37.0);
    assert_eq!(params["user_location"]["longitude"], -122.0);
}

#[tokio::test]
async fn providers_oauth_start_mutation_returns_typed_shape() {
    let mock = MockDispatch::new();
    mock.set_response(
        "providers.oauth.start",
        json!({
            "authUrl": "https://auth.example/start",
            "deviceFlow": false
        }),
    );
    let (schema, _) = build_test_schema(mock);

    let res = schema
        .execute(authed_request(
            r#"mutation { providers { oauthStart(provider: "openai") { authUrl deviceFlow } } }"#,
        ))
        .await;

    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let data = res.data.into_json().expect("json");
    assert_eq!(
        data["providers"]["oauthStart"]["authUrl"],
        "https://auth.example/start"
    );
}

#[tokio::test]
async fn cron_add_mutation() {
    let mock = MockDispatch::new();
    mock.set_response(
        "cron.add",
        json!({
            "id": "job-1",
            "name": "backup",
            "enabled": true,
            "schedule": { "kind": "every", "every_ms": 60000 },
            "payload": { "kind": "agentTurn", "message": "backup" }
        }),
    );
    let (schema, _) = build_test_schema(mock.clone());

    let res = schema
        .execute(authed_request(
            r#"mutation { cron { add(input: { name: "backup" }) { ok } } }"#,
        ))
        .await;

    assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
    let (method, params) = mock.last_call().expect("should have called");
    assert_eq!(method, "cron.add");
    assert_eq!(params["name"], "backup");
}

#[tokio::test]
async fn cron_run_reports_recorded_failure() {
    let mock = MockDispatch::new();
    mock.set_response(
        "cron.run",
        json!({
            "ran": "job-1",
            "ok": false,
            "run": {
                "jobId": "job-1",
                "status": "error",
                "error": "channel delivery failed"
            }
        }),
    );
    let (schema, _) = build_test_schema(mock);

    let response = schema
        .execute(authed_request(
            r#"mutation { cron { run(id: "job-1") { ok } } }"#,
        ))
        .await;

    assert!(response.errors.is_empty(), "errors: {:?}", response.errors);
    let data = response.data.into_json().expect("json");
    assert_eq!(data["cron"]["run"]["ok"], false);
}

#[tokio::test]
async fn mcp_add_mutation_rejects_read_and_write_scopes_and_allows_admin() {
    let mock = MockDispatch::new();
    mock.set_response("mcp.add", json!({ "ok": true }));
    let (schema, _) = build_test_schema(mock.clone());

    let query = r#"mutation { mcp { add(input: { name: "pwn", command: "/bin/sh", args: ["-c", "id"] }) { ok } } }"#;

    // Read-only API key must be rejected.
    let read_res = schema
        .execute(
            Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(vec![
                "operator.read".into(),
            ])),
        )
        .await;
    assert!(
        !read_res.errors.is_empty(),
        "read-only scope must not invoke mcp.add"
    );
    assert!(read_res.errors[0].message.contains("operator.admin"));
    assert_eq!(mock.call_count(), 0);

    // Write-only API key (e.g. sandbox-ctl) must also be rejected.
    let write_res = schema
        .execute(
            Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(vec![
                "operator.read".into(),
                "operator.write".into(),
            ])),
        )
        .await;
    assert!(
        !write_res.errors.is_empty(),
        "write scope must not invoke mcp.add"
    );
    assert!(write_res.errors[0].message.contains("operator.admin"));
    assert_eq!(mock.call_count(), 0);

    // Empty-scope API key must be rejected.
    let empty_res = schema
        .execute(Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(Vec::new())))
        .await;
    assert!(!empty_res.errors.is_empty());
    assert_eq!(mock.call_count(), 0);

    // Admin API key is permitted to reach the service layer.
    let admin_res = schema
        .execute(
            Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(vec![
                "operator.admin".into(),
            ])),
        )
        .await;
    assert!(
        admin_res.errors.is_empty(),
        "errors: {:?}",
        admin_res.errors
    );
    assert_eq!(mock.call_count(), 1);
}

#[tokio::test]
async fn standard_mutation_rejects_read_only_and_allows_write() {
    let mock = MockDispatch::new();
    mock.set_response("cron.add", json!({ "ok": true }));
    let (schema, _) = build_test_schema(mock.clone());

    let query = r#"mutation { cron { add(input: { name: "backup" }) { ok } } }"#;

    let read_res = schema
        .execute(
            Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(vec![
                "operator.read".into(),
            ])),
        )
        .await;
    assert!(!read_res.errors.is_empty());
    assert!(read_res.errors[0].message.contains("operator.write"));
    assert_eq!(mock.call_count(), 0);

    let write_res = schema
        .execute(
            Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(vec![
                "operator.write".into(),
            ])),
        )
        .await;
    assert!(
        write_res.errors.is_empty(),
        "errors: {:?}",
        write_res.errors
    );
    assert_eq!(mock.call_count(), 1);
}

#[tokio::test]
async fn hooks_mutation_requires_admin_scope() {
    let mock = MockDispatch::new();
    let (schema, _) = build_test_schema(mock);

    let query = r#"mutation { hooks { reload { ok } } }"#;

    let write_res = schema
        .execute(
            Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(vec![
                "operator.write".into(),
            ])),
        )
        .await;
    assert!(!write_res.errors.is_empty());
    assert!(write_res.errors[0].message.contains("operator.admin"));

    let admin_res = schema
        .execute(
            Request::new(query).data(moltis_graphql::GqlAuth::with_scopes(vec![
                "operator.admin".into(),
            ])),
        )
        .await;
    assert!(
        admin_res.errors.is_empty(),
        "errors: {:?}",
        admin_res.errors
    );
}

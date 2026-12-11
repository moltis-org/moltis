use super::{super::*, *};

pub(super) fn tool(endpoint: String) -> WebSearchTool {
    WebSearchTool::from_config(&WebSearchConfig {
        provider: ConfigSearchProvider::Context,
        api_key: Some(Secret::new("context-test-key".into())),
        ..Default::default()
    })
    .expect("configured Context tool")
    .with_context_endpoint(endpoint)
}

#[tokio::test]
async fn context_public_tool_requests_highlights_and_maps_results() {
    let mut server = mockito::Server::new_async().await;
    let request = server.mock("POST", "/v1/web/search")
        .match_header("authorization", "Bearer context-test-key")
        .match_body(mockito::Matcher::Json(serde_json::json!({
            "query": "rust async", "numResults": 2,
            "highlightsOptions": {"enabled": true}
        })))
        .with_header("content-type", "application/json")
        .with_body(r#"{"results":[{"title":"Rust","url":"https://rust-lang.org","description":"snippet","highlights":{"code":"SUCCESS","highlights":["First passage","Second passage"]}},{"title":"Docs","url":"https://docs.rs","description":"original","highlights":{"code":"TIMEOUT","highlights":["must not use"]}},{"title":"Extra","url":"https://example.com"}]}"#)
        .expect(1).create_async().await;
    let tool = tool(format!("{}/v1/web/search", server.url()));
    let result = tool
        .execute(serde_json::json!({"query":"rust async","count":2}))
        .await
        .unwrap();
    assert_eq!(result["provider"], "context");
    assert_eq!(result["results"].as_array().unwrap().len(), 2);
    assert_eq!(
        result["results"][0]["description"],
        "First passage\nSecond passage"
    );
    assert_eq!(result["results"][1]["description"], "original");
    request.assert_async().await;
}

#[tokio::test]
async fn context_empty_and_partial_results_remain_usable() {
    let mut server = mockito::Server::new_async().await;
    for (body, expected, partial) in [
        (r#"{"results":[]}"#, serde_json::json!([]), false),
        (
            r#"{"partial":true,"results":[{"title":"","url":"https://invalid.example"},{"title":"No URL"},{"title":"Valid","url":"https://example.com","description":"fallback","highlights":{"code":"SUCCESS","highlights":[]}}]}"#,
            serde_json::json!([{"title":"Valid","url":"https://example.com","description":"fallback"}]),
            true,
        ),
    ] {
        let request = server
            .mock("POST", "/v1/web/search")
            .with_status(200)
            .with_body(body)
            .expect(if partial {
                2
            } else {
                1
            })
            .create_async()
            .await;
        let tool = tool(format!("{}/v1/web/search", server.url()));
        for _ in 0..2 {
            let result = tool
                .execute(serde_json::json!({"query":"query"}))
                .await
                .unwrap();
            assert_eq!(result["results"], expected);
            assert_eq!(
                result
                    .get("partial")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                partial
            );
        }
        request.assert_async().await;
    }
}

#[tokio::test]
async fn context_errors_do_not_include_provider_payloads_or_causes() {
    let mut server = mockito::Server::new_async().await;
    for (status, body) in [
        (401, "context-test-key"),
        (402, "context-test-key"),
        (429, "context-test-key"),
        (500, "context-test-key"),
        (200, "not json context-test-key"),
        (200, r#"{"error":"context-test-key"}"#),
    ] {
        let request = server
            .mock("POST", "/v1/web/search")
            .with_status(status)
            .with_body(body)
            .expect(1)
            .create_async()
            .await;
        let error = tool(format!("{}/v1/web/search", server.url()))
            .execute(serde_json::json!({"query":"query"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("Context"));
        assert!(!format!("{error:?}").contains("context-test-key"));
        assert!(error.chain().nth(1).is_none());
        request.assert_async().await;
    }
}

#[tokio::test]
async fn context_rejects_redirects_and_invalid_queries() {
    let mut server = mockito::Server::new_async().await;
    let target = server.mock("POST", "/leak").expect(0).create_async().await;
    let redirect = server
        .mock("POST", "/v1/web/search")
        .with_status(307)
        .with_header("location", &format!("{}/leak", server.url()))
        .expect(1)
        .create_async()
        .await;
    let tool = tool(format!("{}/v1/web/search", server.url()));
    assert!(
        tool.execute(serde_json::json!({"query":"query"}))
            .await
            .is_err()
    );
    for query in [String::new(), " ".into(), "x".repeat(501)] {
        assert!(
            tool.execute(serde_json::json!({"query":query}))
                .await
                .is_err()
        );
    }
    redirect.assert_async().await;
    target.assert_async().await;
}

#[tokio::test]
async fn context_transport_error_is_sanitized() {
    let error = tool("http://127.0.0.1:1/v1/web/search".into())
        .execute(serde_json::json!({"query":"query"}))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Context search request failed");
    assert!(error.chain().nth(1).is_none());
}

#[tokio::test]
async fn context_missing_key_returns_setup_hint() {
    let mut tool = tool("http://127.0.0.1:1/v1/web/search".into());
    tool.configured_api_key = Secret::new(String::new());
    let result = search(&tool, "query", 5, "").await.unwrap();
    assert!(
        result["hint"]
            .as_str()
            .unwrap()
            .contains("CONTEXT_DEV_API_KEY")
    );
}

#[test]
fn context_config_resolves_environment_overrides_without_changing_default() {
    assert_eq!(
        WebSearchConfig::default().provider,
        ConfigSearchProvider::Brave
    );
    let config = WebSearchConfig {
        provider: ConfigSearchProvider::Context,
        ..Default::default()
    };
    let tool = WebSearchTool::from_config_with_env_overrides(
        &config,
        &HashMap::from([("CONTEXT_DEV_API_KEY".into(), "override-key".into())]),
    )
    .unwrap();
    assert_eq!(tool.configured_api_key.expose_secret(), "override-key");
    let disabled = WebSearchConfig {
        enabled: false,
        ..config
    };
    assert!(WebSearchTool::from_config(&disabled).is_none());
}

#[tokio::test]
async fn context_count_is_clamped_through_public_tool() {
    let mut server = mockito::Server::new_async().await;
    for (count, expected) in [(0, 1), (50, 10)] {
        let request = server
            .mock("POST", "/v1/web/search")
            .match_body(mockito::Matcher::PartialJson(
                serde_json::json!({"numResults":expected}),
            ))
            .with_body(r#"{"results":[]}"#)
            .expect(1)
            .create_async()
            .await;
        tool(format!("{}/v1/web/search", server.url()))
            .execute(serde_json::json!({"query":"query","count":count}))
            .await
            .unwrap();
        request.assert_async().await;
    }
}

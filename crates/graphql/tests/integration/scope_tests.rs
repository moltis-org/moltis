//! Scope authorization tests for GraphQL queries, mutations, and subscriptions.

use std::sync::Arc;

use {
    moltis_graphql::{GqlAuth, context::scopes},
    tokio_stream::StreamExt,
};

use crate::common::{MockDispatch, build_test_schema};

#[tokio::test]
async fn schema_enforces_scopes_on_queries_mutations_and_subscriptions() {
    let mock = Arc::new(MockDispatch::new());
    let (schema, _tx) = build_test_schema(Arc::clone(&mock));

    // Read-only key cannot run management mutations or sensitive queries, and
    // the underlying service must NEVER be invoked.
    let read_ctx = GqlAuth::with_scopes(vec![scopes::READ.to_string()]);
    for (query, expected_scope) in [
        (
            r#"mutation { heartbeat { update(input: "{}") { ok } } }"#,
            scopes::WRITE,
        ),
        (
            r#"mutation { mcp { remove(name: "zzz-nonexistent") { ok } } }"#,
            scopes::ADMIN,
        ),
        (r#"mutation { hooks { reload { ok } } }"#, scopes::ADMIN),
        (
            r#"mutation { config { set(path: "a", value: "1") { ok } } }"#,
            scopes::ADMIN,
        ),
        (
            r#"mutation { execApprovals { resolve(input: "{}") { ok } } }"#,
            scopes::APPROVALS,
        ),
        (
            r#"mutation { node { invoke(input: "{}") } }"#,
            scopes::ADMIN,
        ),
        (
            r#"mutation { node { pairApprove(requestId: "r1") { ok } } }"#,
            scopes::PAIRING,
        ),
        (r#"query { config { get } }"#, scopes::ADMIN),
        (r#"query { execApprovals { get { mode } } }"#, scopes::ADMIN),
        (r#"query { device { pairRequests } }"#, scopes::PAIRING),
        (r#"query { node { pairRequests } }"#, scopes::PAIRING),
        (
            r#"query { sessions { resolve(key: "k") { key } } }"#,
            scopes::WRITE,
        ),
        (r#"query { skills { bins } }"#, scopes::ADMIN),
    ] {
        let req = async_graphql::Request::new(query).data(read_ctx.clone());
        let resp = schema.execute(req).await;
        assert!(
            !resp.errors.is_empty(),
            "read-only key should be denied for: {query}"
        );
        assert!(
            resp.errors[0]
                .message
                .contains(&format!("missing scope '{expected_scope}'")),
            "unexpected error for {query}: {:?}",
            resp.errors[0].message
        );
        assert_eq!(
            resp.errors[0]
                .extensions
                .as_ref()
                .and_then(|e| e.get("code")),
            Some(&async_graphql::Value::String("FORBIDDEN".into()))
        );
    }

    // Write key can run write mutations, but not admin/approvals/pairing mutations.
    let write_ctx = GqlAuth::with_scopes(vec![scopes::WRITE.to_string()]);
    let ok_resp = schema
        .execute(
            async_graphql::Request::new(r#"mutation { heartbeat { update(input: "{}") { ok } } }"#)
                .data(write_ctx.clone()),
        )
        .await;
    assert!(ok_resp.errors.is_empty(), "{:?}", ok_resp.errors);

    for (query, expected_scope) in [
        (
            r#"mutation { config { set(path: "a", value: "1") { ok } } }"#,
            scopes::ADMIN,
        ),
        (
            r#"mutation { mcp { remove(name: "zzz-nonexistent") { ok } } }"#,
            scopes::ADMIN,
        ),
        (r#"mutation { hooks { reload { ok } } }"#, scopes::ADMIN),
        (r#"mutation { system { updateRun { ok } } }"#, scopes::ADMIN),
        (
            r#"mutation { execApprovals { resolve(input: "{}") { ok } } }"#,
            scopes::APPROVALS,
        ),
        (
            r#"mutation { node { invoke(input: "{}") } }"#,
            scopes::ADMIN,
        ),
        (
            r#"mutation { node { pairApprove(requestId: "r1") { ok } } }"#,
            scopes::PAIRING,
        ),
        (r#"query { config { get } }"#, scopes::ADMIN),
    ] {
        let resp = schema
            .execute(async_graphql::Request::new(query).data(write_ctx.clone()))
            .await;
        assert!(
            !resp.errors.is_empty(),
            "write-only key should be denied for: {query}"
        );
        assert!(
            resp.errors[0]
                .message
                .contains(&format!("missing scope '{expected_scope}'")),
            "unexpected error for {query}: {:?}",
            resp.errors[0].message
        );
    }

    // Admin key and unrestricted context succeed on admin mutations.
    for ctx in [
        GqlAuth::with_scopes(vec![scopes::ADMIN.to_string()]),
        GqlAuth::unrestricted(),
    ] {
        let resp = schema
            .execute(
                async_graphql::Request::new(
                    r#"mutation { system { event(event: "ping") { ok } } }"#,
                )
                .data(ctx),
            )
            .await;
        assert!(resp.errors.is_empty(), "{:?}", resp.errors);
    }

    // Subscriptions enforce scopes too: read-only key cannot subscribe to allEvents,
    // configChanged, or approvalEvent.
    for (sub_query, expected_scope) in [
        ("subscription { allEvents { data } }", scopes::ADMIN),
        ("subscription { configChanged { data } }", scopes::ADMIN),
        ("subscription { approvalEvent { data } }", scopes::APPROVALS),
    ] {
        let mut stream =
            schema.execute_stream(async_graphql::Request::new(sub_query).data(read_ctx.clone()));
        let resp = stream
            .next()
            .await
            .expect("expected error response for subscription");
        assert!(
            !resp.errors.is_empty(),
            "read-only key should be denied for subscription: {sub_query}"
        );
        assert!(
            resp.errors[0]
                .message
                .contains(&format!("missing scope '{expected_scope}'")),
            "unexpected error for {sub_query}: {:?}",
            resp.errors[0].message
        );
    }
}

#[tokio::test]
async fn missing_auth_context_fails_closed() {
    let mock = Arc::new(MockDispatch::new());
    let (schema, _tx) = build_test_schema(Arc::clone(&mock));

    for query in [
        r#"query { health { ok } }"#,
        r#"query { config { get } }"#,
        r#"mutation { config { set(path: "a", value: "1") { ok } } }"#,
        r#"mutation { heartbeat { update(input: "{}") { ok } } }"#,
    ] {
        let resp = schema.execute(async_graphql::Request::new(query)).await;
        assert!(
            !resp.errors.is_empty(),
            "missing GqlAuth must fail closed for: {query}"
        );
        assert!(
            resp.errors[0]
                .message
                .contains("missing authentication context"),
            "unexpected error for {query}: {:?}",
            resp.errors[0].message
        );
        assert_eq!(
            resp.errors[0]
                .extensions
                .as_ref()
                .and_then(|e| e.get("code")),
            Some(&async_graphql::Value::String("UNAUTHORIZED".into()))
        );
    }

    let mut stream = schema.execute_stream(async_graphql::Request::new(
        "subscription { allEvents { data } }",
    ));
    let sub_resp = stream
        .next()
        .await
        .expect("expected error response for unauthenticated subscription");
    assert!(!sub_resp.errors.is_empty());
    assert!(
        sub_resp.errors[0]
            .message
            .contains("missing authentication context")
    );
    assert_eq!(mock.call_count(), 0);
}

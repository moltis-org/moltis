//! Reopen an actual successful tool turn on disk using a fresh registry,
//! client and HTTP destination with the same provider name and model.
use super::*;

pub(super) async fn same_client(
    gateway: &Gateway,
    posted: &mut mpsc::UnboundedReceiver<endpoint::Request>,
) -> Result<()> {
    let params = json!({"text":"Repeat the outcome.", "_session_key": SESSION,
        "model":format!("{PROVIDER}::{MODEL}"), "active_tools":["exec"]});
    let response = gateway.rpc(scopes::WRITE, "chat.send_sync", params).await;
    ensure!(response.ok, "same client failed: {:?}", response.error);
    let body = posted.try_recv()?.body;
    assert!(!body.to_string().contains("_moltis_history_scope"));
    assert!(body.to_string().contains("private-signature"));
    let rows = body["messages"].as_array().context("missing history")?;
    assert!(rows.iter().any(|m| m["tool_calls"][0]["id"] == "fixture-1"));
    assert!(rows.iter().any(|m| m["tool_call_id"] == "fixture-1"));
    assert!(posted.try_recv().is_err());
    Ok(())
}

pub(super) async fn verify(root: &std::path::Path) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let backup = TcpListener::bind("127.0.0.1:0").await?;
    let (observed, _hooks) = mpsc::unbounded_channel();
    let mut gateway = Gateway::new(
        &listener,
        &backup,
        Policy {
            decision: Case::Allow,
            observed,
        },
        root,
    )
    .await?;
    let stored = gateway.store.read(SESSION).await?;
    let call = stored
        .iter()
        .find(|m| m["tool_calls"][0]["id"] == "fixture-1")
        .context("missing persisted call")?;
    let result = stored
        .iter()
        .find(|m| m["tool_call_id"] == "fixture-1")
        .context("missing persisted result")?;
    assert!(call.to_string().contains("private-signature"));
    let scope = &call["_moltis_history_scope"];
    assert!(scope.is_string());
    assert_eq!(scope, &result["_moltis_history_scope"]);
    assert_eq!(
        scope,
        &stored.last().context("missing final reply")?["_moltis_history_scope"]
    );
    let _writer = client(&gateway.state, scopes::WRITE).await?;
    let (requests, mut posted) = mpsc::unbounded_channel::<endpoint::Request>();
    let drive = async {
        for stream_only in [false, true] {
            let params = json!({"text":"Repeat the outcome.", "_session_key": SESSION,
                "model":format!("{PROVIDER}::{MODEL}"), "active_tools":["exec"], "stream_only":stream_only});
            let response = gateway.rpc(scopes::WRITE, "chat.send_sync", params).await;
            ensure!(response.ok, "replacement failed: {:?}", response.error);
            assert_eq!(
                response.payload.context("missing response")?["text"],
                endpoint::FINAL
            );
            let body = posted.try_recv()?.body;
            let wire = body.to_string();
            for private in [
                "fixture-1",
                "private-signature",
                "_moltis_history_scope",
                scope.as_str().context("scope")?,
            ] {
                assert!(!wire.contains(private), "replayed private field {private}");
            }
            let rows = body["messages"].as_array().context("missing history")?;
            let call = rows
                .iter()
                .find(|row| row["tool_calls"].is_array())
                .context("missing portable call")?;
            let result = rows
                .iter()
                .find(|row| row["role"] == "tool")
                .context("missing portable result")?;
            assert!(call["tool_calls"][0]["id"].is_string());
            assert_eq!(call["tool_calls"][0]["id"], result["tool_call_id"]);
            assert!(result["content"].to_string().contains("gateway-approved"));
            assert!(posted.try_recv().is_err());
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result = axum::serve(listener,endpoint::router(Case::Allow, false, requests)).into_future() => anyhow::bail!("fixture stopped: {result:?}"),
        result = drive => result?,
    }
    assert!(gateway.completed.try_recv().is_err());
    assert!(gateway.approvals.pending_ids().await.is_empty());
    Case::Allow.check_effect(root, true)?;
    let after = gateway.store.read(SESSION).await?;
    let new_scope = &after.last().context("missing replacement reply")?["_moltis_history_scope"];
    assert!(new_scope.is_string());
    assert_ne!(scope, new_scope);
    Ok(())
}

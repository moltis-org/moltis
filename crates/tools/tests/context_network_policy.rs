use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use {
    moltis_agents::tool_registry::AgentTool,
    moltis_config::schema::{SearchProvider, WebSearchConfig},
    moltis_tools::web_search::WebSearchTool,
    secrecy::Secret,
    tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    },
};

async fn rejecting_proxy() -> anyhow::Result<(String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>)>
{
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let requests = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&requests);
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            observed.fetch_add(1, Ordering::SeqCst);
            let mut headers = Vec::new();
            let mut byte = [0];
            while headers.len() < 8192 && !headers.ends_with(b"\r\n\r\n") {
                if stream.read_exact(&mut byte).await.is_err() {
                    break;
                }
                headers.push(byte[0]);
            }
            let _ = stream
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
    });
    Ok((url, requests, task))
}

#[tokio::test]
async fn context_obeys_effective_tools_proxy_instead_of_user_upstream() -> anyhow::Result<()> {
    let (upstream, upstream_requests, upstream_task) = rejecting_proxy().await?;
    let (tools_proxy, tools_requests, tools_task) = rejecting_proxy().await?;
    moltis_common::http_client::set_upstream_proxy(&upstream);
    moltis_tools::init_shared_http_client(Some(&tools_proxy));
    let tool = WebSearchTool::from_config(&WebSearchConfig {
        provider: SearchProvider::Context,
        api_key: Some(Secret::new("context-policy-test-key".into())),
        timeout_seconds: 3,
        ..Default::default()
    })
    .ok_or_else(|| anyhow::anyhow!("Context tool not registered"))?;
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        tool.execute(serde_json::json!({"query":"public policy probe"})),
    )
    .await?;
    upstream_task.abort();
    tools_task.abort();
    let error = result
        .err()
        .ok_or_else(|| anyhow::anyhow!("denied proxy must block search"))?;
    assert_eq!(error.to_string(), "Context search request failed");
    assert!(!format!("{error:?}").contains("context-policy-test-key"));
    assert!(error.chain().nth(1).is_none());
    assert_eq!(
        tools_requests.load(Ordering::SeqCst),
        1,
        "Context must traverse the effective tools policy proxy"
    );
    assert_eq!(
        upstream_requests.load(Ordering::SeqCst),
        0,
        "Context must not bypass tools policy for the user upstream proxy"
    );
    Ok(())
}

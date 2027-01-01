use {
    super::{super::*, tests::tool},
    std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    },
};

const LIMIT: usize = 2_000_000;

fn body(size: usize) -> Vec<u8> {
    let prefix = r#"{"results":[{"title":"Fixture","url":"https://example.com","description":""#;
    let suffix = "\"}]}";
    let mut bytes = prefix.as_bytes().to_vec();
    bytes.resize(size - suffix.len(), b'x');
    bytes.extend_from_slice(suffix.as_bytes());
    bytes
}

async fn server(
    bytes: Vec<u8>,
    framing: &str,
    stall: bool,
) -> (String, Arc<AtomicUsize>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1/web/search", listener.local_addr().unwrap());
    let sent = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&sent);
    let header = match framing {
        "chunked" => "Transfer-Encoding: chunked\r\n".into(),
        "declared" => format!("Content-Length: {}\r\n", bytes.len()),
        "truncated" => format!("Content-Length: {}\r\n", bytes.len() + 1),
        _ => String::new(),
    };
    let chunked = framing == "chunked";
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 4096];
        while !request.windows(4).any(|part| part == b"\r\n\r\n") {
            let n = socket.read(&mut buffer).await.unwrap();
            if n == 0 {
                return;
            }
            request.extend_from_slice(&buffer[..n]);
        }
        let end = request
            .windows(4)
            .position(|part| part == b"\r\n\r\n")
            .unwrap()
            + 4;
        let length = String::from_utf8_lossy(&request[..end])
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        while request.len() < end + length {
            let n = socket.read(&mut buffer).await.unwrap();
            if n == 0 {
                return;
            }
            request.extend_from_slice(&buffer[..n]);
        }
        if socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n{header}\r\n").as_bytes()).await.is_err() { return; }
        for chunk in bytes.chunks(8192) {
            if chunked
                && socket
                    .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                    .await
                    .is_err()
            {
                return;
            }
            if socket.write_all(chunk).await.is_err() {
                return;
            }
            observed.fetch_add(chunk.len(), Ordering::SeqCst);
            if chunked && socket.write_all(b"\r\n").await.is_err() {
                return;
            }
            if stall {
                let mut buffer = [0; 1];
                let _ =
                    tokio::time::timeout(Duration::from_secs(3), socket.read(&mut buffer)).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        if chunked {
            let _ = socket.write_all(b"0\r\n\r\n").await;
        }
    });
    (endpoint, sent, task)
}

fn safe_error(error: &anyhow::Error) {
    assert!(error.chain().nth(1).is_none());
    assert!(!format!("{error:?}").contains("context-test-key"));
    assert!(!format!("{error:?}").contains("payload-secret"));
}

#[tokio::test]
async fn context_body_limit_accepts_exact_and_under_limit() {
    for size in [LIMIT - 1, LIMIT] {
        let bytes = body(size);
        assert_eq!(bytes.len(), size);
        let expected: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let (endpoint, sent, task) = server(bytes, "chunked", false).await;
        let result = tool(endpoint)
            .execute(serde_json::json!({"query":"boundary"}))
            .await
            .unwrap();
        assert_eq!(
            result["results"][0]["description"],
            expected["results"][0]["description"]
        );
        task.await.unwrap();
        assert_eq!(sent.load(Ordering::SeqCst), size);
    }
}

#[tokio::test]
async fn context_body_limit_rejects_declared_oversize() {
    oversized("declared", LIMIT + 1).await;
}

#[tokio::test]
async fn context_body_limit_stops_chunked_oversize() {
    oversized("chunked", LIMIT * 4).await;
}

#[tokio::test]
async fn context_body_limit_stops_unknown_length_oversize() {
    oversized("unknown", LIMIT * 4).await;
}

async fn oversized(framing: &str, size: usize) {
    let (endpoint, sent, task) = server(body(size), framing, false).await;
    let result = tool(endpoint)
        .execute(serde_json::json!({"query":"oversized"}))
        .await;
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    let delivered = sent.load(Ordering::SeqCst);
    eprintln!(
        "BODY_LIMIT_EVIDENCE framing={framing} offered={size} delivered={delivered} rejected={}",
        result.is_err()
    );
    let error = result.expect_err("oversized provider response must be rejected");
    assert_eq!(
        error.to_string(),
        "Context search response exceeds size limit"
    );
    safe_error(&error);
    if framing != "declared" {
        assert!(
            delivered < size / 2,
            "must stop before reading entire oversized stream"
        );
    }
}

#[tokio::test]
async fn context_body_limit_keeps_malformed_and_truncated_errors_safe() {
    for (bytes, framing) in [
        (b"payload-secret'\\\" not json".to_vec(), "declared"),
        (body(1024), "truncated"),
    ] {
        let (endpoint, _, task) = server(bytes, framing, false).await;
        let error = tool(endpoint)
            .execute(serde_json::json!({"query":"bad body"}))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Context search returned an invalid response"
        );
        safe_error(&error);
        task.await.unwrap();
    }
}

#[tokio::test]
async fn context_body_limit_keeps_body_timeout_safe() {
    let (endpoint, _, task) = server(body(16_384), "chunked", true).await;
    let mut tool = tool(endpoint);
    tool.timeout = Duration::from_millis(100);
    let error = tool
        .execute(serde_json::json!({"query":"timeout"}))
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Context search returned an invalid response"
    );
    safe_error(&error);
    tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn context_body_limit_cancellation_drops_stream() {
    let (endpoint, sent, server_task) = server(body(LIMIT * 4), "chunked", true).await;
    let tool = tool(endpoint);
    let request =
        tokio::spawn(async move { tool.execute(serde_json::json!({"query":"cancel"})).await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while sent.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(1), server_task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sent.load(Ordering::SeqCst), 8192);
}

#[tokio::test]
async fn context_body_limit_trace_is_sanitized() {
    struct Capture(Arc<Mutex<Vec<String>>>);
    struct Visitor<'a>(&'a mut Vec<String>);
    impl tracing::field::Visit for Visitor<'_> {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0.push(format!("{field}={value:?}"));
        }
    }
    impl tracing::Subscriber for Capture {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            attrs.record(&mut Visitor(&mut self.0.lock().unwrap()));
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, fields: &tracing::span::Record<'_>) {
            fields.record(&mut Visitor(&mut self.0.lock().unwrap()));
        }

        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            event.record(&mut Visitor(&mut self.0.lock().unwrap()));
        }

        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, _: &tracing::span::Id) {}
    }
    let captured = Arc::new(Mutex::new(Vec::new()));
    let _guard = tracing::subscriber::set_default(Capture(Arc::clone(&captured)));
    let mut payload = body(LIMIT + 1);
    let marker = b"context-test-key payload-secret!!";
    payload[..marker.len()].copy_from_slice(marker);
    let (endpoint, _, task) = server(payload, "chunked", false).await;
    let error = tool(endpoint)
        .execute(serde_json::json!({"query":"trace"}))
        .await
        .unwrap_err();
    safe_error(&error);
    assert_eq!(
        error.to_string(),
        "Context search response exceeds size limit"
    );
    task.await.unwrap();
    let logs = format!("{:?}", captured.lock().unwrap());
    assert!(!logs.contains("context-test-key"));
    assert!(!logs.contains("payload-secret"));
}

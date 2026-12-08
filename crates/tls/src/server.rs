use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Arc,
};

use {
    axum::{Router, extract::State, response::IntoResponse, routing::get},
    rustls::ServerConfig,
    tokio::{
        io::AsyncWriteExt,
        net::{TcpListener, TcpStream},
    },
    tracing::{debug, info},
};

use super::{Context, Result};

// ── Plain-HTTP redirect server ──────────────────────────────────────────────

#[derive(Clone)]
struct HttpRedirectState {
    https_port: u16,
    ca_pem: Arc<Vec<u8>>,
    localhost_mode: bool,
    bind_host: String,
}

fn is_localhost_name(name: &str) -> bool {
    matches!(name, "localhost" | "127.0.0.1" | "::1") || name.ends_with(".localhost")
}

fn host_from_headers(headers: &axum::http::HeaderMap) -> Option<String> {
    use axum::http::uri::Authority;

    let raw = headers.get(axum::http::header::HOST)?.to_str().ok()?;
    let authority: Authority = raw.parse().ok()?;
    Some(authority.host().to_string())
}

fn format_url_host(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// Start a plain-HTTP server that serves the CA cert and redirects to HTTPS.
pub async fn start_http_redirect_server(
    bind: &str,
    http_port: u16,
    https_port: u16,
    ca_cert_path: &Path,
) -> Result<()> {
    let ca_pem = std::fs::read(ca_cert_path).context("read CA cert")?;
    let localhost_mode = is_localhost_name(bind);
    let state = HttpRedirectState {
        https_port,
        ca_pem: Arc::new(ca_pem),
        localhost_mode,
        bind_host: bind.to_string(),
    };

    let app = Router::new()
        .route("/certs/ca.pem", get(serve_ca_cert))
        .fallback(redirect_to_https)
        .with_state(state);

    let ip: IpAddr = bind
        .parse()
        .with_context(|| format!("invalid bind address '{bind}'"))?;
    let addr = SocketAddr::new(ip, http_port);
    let listener = TcpListener::bind(addr).await?;
    let display_host = if localhost_mode {
        "localhost"
    } else {
        bind
    };
    info!(
        "HTTP redirect server listening http://{}:{http_port}/certs/ca.pem",
        display_host
    );
    axum::serve(listener, app).await?;
    Ok(())
}

async fn serve_ca_cert(State(state): State<HttpRedirectState>) -> impl IntoResponse {
    (
        [
            ("content-type", "application/x-pem-file"),
            (
                "content-disposition",
                "attachment; filename=\"moltis-ca.pem\"",
            ),
        ],
        state.ca_pem.as_ref().clone(),
    )
}

async fn redirect_to_https(
    State(state): State<HttpRedirectState>,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
) -> impl IntoResponse {
    let host = if state.localhost_mode {
        "localhost".to_string()
    } else {
        host_from_headers(&headers).unwrap_or_else(|| state.bind_host.clone())
    };
    let path_and_query = uri.path_and_query().map_or("/", |pq| pq.as_str());
    let target = format!(
        "https://{}:{}{}",
        format_url_host(&host),
        state.https_port,
        path_and_query
    );
    axum::response::Redirect::temporary(&target)
}

// ── TLS server with HTTP redirect ───────────────────────────────────────────

/// Serve an axum app over TLS on a single port, with automatic HTTP-to-HTTPS
/// redirect for plain HTTP requests.
///
/// When a client connects with plain HTTP instead of TLS, a 301 redirect is
/// sent pointing to the HTTPS URL. This prevents the "broken page" that users
/// see when accidentally navigating to `http://host:port/` instead of `https://`.
pub async fn serve_tls_with_http_redirect(
    listener: TcpListener,
    tls_config: Arc<ServerConfig>,
    app: Router,
    port: u16,
    bind_host: &str,
) -> Result<()> {
    let acceptor = tokio_rustls::TlsAcceptor::from(tls_config);
    let localhost_mode = is_localhost_name(bind_host);
    let bind_host = bind_host.to_string();

    // Create the make_service so ConnectInfo<SocketAddr> works in handlers.
    let mut make_service = app.into_make_service_with_connect_info::<SocketAddr>();

    loop {
        let (stream, addr) = match listener.accept().await {
            Ok(conn) => conn,
            Err(e) => {
                if is_accept_error(&e) {
                    continue;
                }
                tracing::error!("accept error: {e}");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            },
        };

        // Peek at the first byte to distinguish TLS from plain HTTP.
        // TLS ClientHello always starts with 0x16 (ContentType::Handshake).
        let mut peek_buf = [0u8; 1];
        match stream.peek(&mut peek_buf).await {
            Ok(1) if peek_buf[0] == 0x16 => {
                // TLS — hand off to a per-connection task.
                let acceptor = acceptor.clone();
                let service = <_ as tower::Service<SocketAddr>>::call(&mut make_service, addr)
                    .await
                    .unwrap_or_else(|e| match e {});
                tokio::spawn(async move {
                    let Ok(tls_stream) = acceptor.accept(stream).await.inspect_err(|e| {
                        debug!("TLS handshake failed from {addr}: {e}");
                    }) else {
                        return;
                    };
                    let io = hyper_util::rt::TokioIo::new(tls_stream);
                    let hyper_service = hyper_util::service::TowerToHyperService::new(service);
                    if let Err(e) = hyper_util::server::conn::auto::Builder::new(
                        hyper_util::rt::TokioExecutor::new(),
                    )
                    .serve_connection_with_upgrades(io, hyper_service)
                    .await
                    {
                        debug!("connection error from {addr}: {e}");
                    }
                });
            },
            Ok(_) => {
                // Plain HTTP — send redirect in a background task.
                let redirect_host = bind_host.clone();
                tokio::spawn(async move {
                    if let Err(e) =
                        send_http_redirect(stream, port, &redirect_host, localhost_mode).await
                    {
                        debug!("HTTP redirect to {addr} failed: {e}");
                    }
                });
            },
            Err(e) => {
                debug!("peek failed from {addr}: {e}");
            },
        }
    }
}

fn is_accept_error(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
    )
}

/// Read a plain HTTP request from a TCP stream and send a 301 redirect to HTTPS.
async fn send_http_redirect(
    mut stream: TcpStream,
    https_port: u16,
    bind_host: &str,
    localhost_mode: bool,
) -> Result<()> {
    // Read enough to parse the request line and Host header.
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(std::time::Duration::from_secs(5), stream.peek(&mut buf))
        .await
        .context("timeout reading HTTP request")?
        .context("reading HTTP request")?;

    let raw = String::from_utf8_lossy(&buf[..n]);

    // Parse request path from first line: "GET /path HTTP/1.x"
    let path = raw
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");

    // Parse Host header, stripping port if present.
    let host = if localhost_mode {
        "localhost".to_string()
    } else {
        raw.lines()
            .find_map(|line| {
                if line.get(..5)?.eq_ignore_ascii_case("host:") {
                    let value = line[5..].trim();
                    // Use Authority parser to correctly handle IPv6, ports, etc.
                    if let Ok(authority) = value.parse::<axum::http::uri::Authority>() {
                        Some(authority.host().to_string())
                    } else {
                        Some(value.to_string())
                    }
                } else {
                    None
                }
            })
            .unwrap_or_else(|| bind_host.to_string())
    };

    let location = format!("https://{}:{}{}", format_url_host(&host), https_port, path);
    let body =
        format!("<html><body>Redirecting to <a href=\"{location}\">{location}</a></body></html>");
    let response = format!(
        "HTTP/1.1 301 Moved Permanently\r\n\
         Location: {location}\r\n\
         Content-Type: text/html\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {body}",
        body.len()
    );

    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {super::*, axum::response::IntoResponse, tokio::io::AsyncReadExt as _};

    #[test]
    fn host_from_headers_strips_port() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            "example.com:8080".parse().unwrap(),
        );
        assert_eq!(host_from_headers(&headers).as_deref(), Some("example.com"));
    }

    #[test]
    fn host_from_headers_extracts_ipv6() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(axum::http::header::HOST, "[::1]:8080".parse().unwrap());
        assert_eq!(host_from_headers(&headers).as_deref(), Some("[::1]"));
    }

    #[tokio::test]
    async fn redirect_uses_localhost_for_loopback_mode() {
        let state = HttpRedirectState {
            https_port: 3443,
            ca_pem: Arc::new(Vec::new()),
            localhost_mode: true,
            bind_host: "127.0.0.1".to_string(),
        };
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            "moltis.localhost:18080".parse().unwrap(),
        );
        let uri: axum::http::Uri = "/foo?bar=baz".parse().unwrap();
        let response = redirect_to_https(State(state), headers, uri)
            .await
            .into_response();

        let location = response
            .headers()
            .get(axum::http::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap();
        assert_eq!(location, "https://localhost:3443/foo?bar=baz");
    }

    #[tokio::test]
    async fn redirect_uses_request_host_for_non_loopback_mode() {
        let state = HttpRedirectState {
            https_port: 3443,
            ca_pem: Arc::new(Vec::new()),
            localhost_mode: false,
            bind_host: "0.0.0.0".to_string(),
        };
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::HOST,
            "gateway.example.com:8080".parse().unwrap(),
        );
        let uri: axum::http::Uri = "/foo".parse().unwrap();
        let response = redirect_to_https(State(state), headers, uri)
            .await
            .into_response();

        let location = response
            .headers()
            .get(axum::http::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap();
        assert_eq!(location, "https://gateway.example.com:3443/foo");
    }

    #[tokio::test]
    async fn send_http_redirect_sends_301_with_correct_location() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            send_http_redirect(stream, 13131, "0.0.0.0", false)
                .await
                .unwrap();
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        // Send a minimal HTTP request.
        AsyncWriteExt::write_all(
            &mut client,
            b"GET /setup?token=abc HTTP/1.1\r\nHost: 192.168.1.50:13131\r\n\r\n",
        )
        .await
        .unwrap();

        let mut buf = vec![0u8; 4096];
        let n = client.read(&mut buf).await.unwrap();
        let response = String::from_utf8_lossy(&buf[..n]);

        assert!(response.starts_with("HTTP/1.1 301"));
        assert!(response.contains("Location: https://192.168.1.50:13131/setup?token=abc"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn send_http_redirect_uses_localhost_in_localhost_mode() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            send_http_redirect(stream, 13131, "127.0.0.1", true)
                .await
                .unwrap();
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        AsyncWriteExt::write_all(
            &mut client,
            b"GET / HTTP/1.1\r\nHost: 192.168.1.50:13131\r\n\r\n",
        )
        .await
        .unwrap();

        let mut buf = vec![0u8; 4096];
        let n = client.read(&mut buf).await.unwrap();
        let response = String::from_utf8_lossy(&buf[..n]);

        assert!(response.contains("Location: https://localhost:13131/"));
        server.await.unwrap();
    }

    #[test]
    fn is_accept_error_matches_connection_errors() {
        assert!(is_accept_error(&std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "reset"
        )));
        assert!(is_accept_error(&std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            "aborted"
        )));
        assert!(!is_accept_error(&std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "in use"
        )));
    }

    struct TestTlsServer {
        addr: SocketAddr,
        ca_path: std::path::PathBuf,
        handle: tokio::task::JoinHandle<()>,
        _tmp: tempfile::TempDir,
    }

    impl Drop for TestTlsServer {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    async fn start_test_tls_server() -> TestTlsServer {
        use {
            crate::CertManager as _,
            axum::extract::ws::{Message, WebSocketUpgrade},
        };

        let tmp = tempfile::tempdir().unwrap();
        let mgr = crate::FsCertManager::with_dir(tmp.path().to_path_buf());
        let (ca_path, cert_path, key_path) = mgr.ensure_certs(&[]).unwrap();
        let tls_config = Arc::new(mgr.build_rustls_config(&cert_path, &key_path).unwrap());

        let app = Router::new()
            .route("/health", get(|| async { "ok" }))
            .route(
                "/events",
                get(|| async {
                    (
                        [
                            (axum::http::header::CONTENT_TYPE, "text/event-stream"),
                            (axum::http::header::CACHE_CONTROL, "no-cache"),
                        ],
                        "data: ping\n\n",
                    )
                }),
            )
            .route(
                "/ws",
                get(|ws: WebSocketUpgrade| async move {
                    ws.on_upgrade(|mut socket| async move {
                        let _ = socket.send(Message::Text("hello-ws".into())).await;
                        let _ = socket.send(Message::Close(None)).await;
                    })
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ =
                serve_tls_with_http_redirect(listener, tls_config, app, addr.port(), "127.0.0.1")
                    .await;
        });

        TestTlsServer {
            addr,
            ca_path,
            handle,
            _tmp: tmp,
        }
    }

    fn tls_client_config(
        ca_path: &Path,
        alpn_protocols: Vec<Vec<u8>>,
    ) -> Arc<rustls::ClientConfig> {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let ca_bytes = std::fs::read(ca_path).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        for der in rustls_pemfile::certs(&mut std::io::BufReader::new(ca_bytes.as_slice())) {
            roots.add(der.unwrap()).unwrap();
        }
        let mut config = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = alpn_protocols;
        Arc::new(config)
    }

    async fn read_http_head<S>(stream: &mut S) -> (String, Vec<u8>)
    where
        S: tokio::io::AsyncRead + Unpin,
    {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let remainder = buf.split_off(pos + 4);
                let head = String::from_utf8(buf).unwrap();
                return (head, remainder);
            }
            let n =
                tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut chunk))
                    .await
                    .expect("timed out reading HTTP response head")
                    .unwrap();
            assert!(n > 0, "EOF before HTTP response head completed");
            buf.extend_from_slice(&chunk[..n]);
        }
    }

    async fn read_exact_buffered<S>(stream: &mut S, buf: &mut Vec<u8>, target_len: usize)
    where
        S: tokio::io::AsyncRead + Unpin,
    {
        let mut chunk = [0u8; 1024];
        while buf.len() < target_len {
            let n =
                tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut chunk))
                    .await
                    .expect("timed out reading TLS stream payload")
                    .unwrap();
            assert!(
                n > 0,
                "EOF after {} bytes while expecting {target_len}",
                buf.len()
            );
            buf.extend_from_slice(&chunk[..n]);
        }
    }

    #[tokio::test]
    async fn tls_alpn_negotiates_http11_and_upgrades_websocket() {
        let server = start_test_tls_server().await;
        // Simulate a fresh browser connection offering h2 first, then http/1.1.
        let connector = tokio_rustls::TlsConnector::from(tls_client_config(&server.ca_path, vec![
            b"h2".to_vec(),
            b"http/1.1".to_vec(),
        ]));
        let tcp = TcpStream::connect(server.addr).await.unwrap();
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut tls = connector.connect(server_name, tcp).await.unwrap();

        assert_eq!(
            tls.get_ref().1.alpn_protocol(),
            Some(b"http/1.1".as_slice()),
            "server must negotiate http/1.1 rather than h2"
        );

        let upgrade_req = format!(
            "GET /ws HTTP/1.1\r\n\
             Host: localhost:{}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n",
            server.addr.port()
        );
        tls.write_all(upgrade_req.as_bytes()).await.unwrap();
        tls.flush().await.unwrap();

        let (head, mut body) = read_http_head(&mut tls).await;
        assert!(
            head.starts_with("HTTP/1.1 101 "),
            "expected 101 Switching Protocols, got:\n{head}"
        );
        let accept = head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("sec-websocket-accept")
                .then(|| value.trim().to_string())
        });
        assert_eq!(accept.as_deref(), Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

        // Verify the upgraded WebSocket stream delivers the server's text frame.
        read_exact_buffered(&mut tls, &mut body, 2 + "hello-ws".len()).await;
        assert_eq!(body[0], 0x81, "expected FIN + text WebSocket frame");
        assert_eq!(body[1], 8, "expected unmasked 8-byte payload");
        assert_eq!(&body[2..10], b"hello-ws");
    }

    #[tokio::test]
    async fn tls_alpn_serves_http_and_sse_over_http11() {
        let server = start_test_tls_server().await;
        let connector = tokio_rustls::TlsConnector::from(tls_client_config(&server.ca_path, vec![
            b"h2".to_vec(),
            b"http/1.1".to_vec(),
        ]));

        // Regular HTTP endpoint.
        let tcp = TcpStream::connect(server.addr).await.unwrap();
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut tls = connector.connect(server_name, tcp).await.unwrap();
        assert_eq!(
            tls.get_ref().1.alpn_protocol(),
            Some(b"http/1.1".as_slice())
        );

        let req = format!(
            "GET /health HTTP/1.1\r\nHost: localhost:{}\r\nConnection: close\r\n\r\n",
            server.addr.port()
        );
        tls.write_all(req.as_bytes()).await.unwrap();
        tls.flush().await.unwrap();
        let (head, mut body) = read_http_head(&mut tls).await;
        assert!(head.starts_with("HTTP/1.1 200 "), "got:\n{head}");
        read_exact_buffered(&mut tls, &mut body, 2).await;
        assert_eq!(&body[..2], b"ok");

        // SSE endpoint.
        let tcp = TcpStream::connect(server.addr).await.unwrap();
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut tls = connector.connect(server_name, tcp).await.unwrap();
        assert_eq!(
            tls.get_ref().1.alpn_protocol(),
            Some(b"http/1.1".as_slice())
        );

        let req = format!(
            "GET /events HTTP/1.1\r\nHost: localhost:{}\r\nConnection: close\r\n\r\n",
            server.addr.port()
        );
        tls.write_all(req.as_bytes()).await.unwrap();
        tls.flush().await.unwrap();
        let (head, mut body) = read_http_head(&mut tls).await;
        assert!(head.starts_with("HTTP/1.1 200 "), "got:\n{head}");
        assert!(
            head.to_ascii_lowercase()
                .contains("content-type: text/event-stream"),
            "expected text/event-stream header, got:\n{head}"
        );
        read_exact_buffered(&mut tls, &mut body, "data: ping\n\n".len()).await;
        assert_eq!(&body[.."data: ping\n\n".len()], b"data: ping\n\n");
    }

    #[tokio::test]
    async fn tls_rejects_h2_only_alpn_client() {
        let server = start_test_tls_server().await;
        let connector = tokio_rustls::TlsConnector::from(tls_client_config(&server.ca_path, vec![
            b"h2".to_vec(),
        ]));
        let tcp = TcpStream::connect(server.addr).await.unwrap();
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let err = connector
            .connect(server_name, tcp)
            .await
            .expect_err("server must not negotiate h2 when client only offers h2");
        assert!(
            err.to_string().to_ascii_lowercase().contains("protocol")
                || err.kind() == std::io::ErrorKind::InvalidData
                || err.kind() == std::io::ErrorKind::UnexpectedEof,
            "unexpected TLS handshake error: {err:?}"
        );
    }

    #[tokio::test]
    async fn tls_without_client_alpn_still_upgrades_websocket() {
        let server = start_test_tls_server().await;
        let connector =
            tokio_rustls::TlsConnector::from(tls_client_config(&server.ca_path, Vec::new()));
        let tcp = TcpStream::connect(server.addr).await.unwrap();
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut tls = connector.connect(server_name, tcp).await.unwrap();

        assert_eq!(tls.get_ref().1.alpn_protocol(), None);

        let upgrade_req = format!(
            "GET /ws HTTP/1.1\r\n\
             Host: localhost:{}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n",
            server.addr.port()
        );
        tls.write_all(upgrade_req.as_bytes()).await.unwrap();
        tls.flush().await.unwrap();

        let (head, mut body) = read_http_head(&mut tls).await;
        assert!(head.starts_with("HTTP/1.1 101 "), "got:\n{head}");
        read_exact_buffered(&mut tls, &mut body, 2 + "hello-ws".len()).await;
        assert_eq!(body[0], 0x81);
        assert_eq!(body[1], 8);
        assert_eq!(&body[2..10], b"hello-ws");
    }
}

//! HTTP CONNECT proxy server with domain filtering.
//!
//! Handles both `CONNECT host:port` (HTTPS) and plain HTTP forward requests.
//! Connections from non-private IPs are rejected for security.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};

use {
    tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
        net::{TcpListener, TcpStream},
    },
    tracing::{debug, info, instrument, warn},
};

#[cfg(feature = "metrics")]
use moltis_metrics::{counter, gauge, histogram};

use crate::{
    ApprovalSource, AuditSender, DomainDecision, FilterAction, FilterOutcome, NetworkAuditEntry,
    NetworkProtocol, Result,
    domain_approval::DomainApprovalManager,
    upstream_proxy::{
        RequestBodyFraming, UpstreamProxyConfig, connect_and_write_http_request, connect_tunnel,
        copy_single_chunked_body, is_valid_http_token, parse_single_request_body_framing,
    },
};

// Re-export for convenience; canonical definition is in `types.rs`.
pub use crate::DEFAULT_PROXY_PORT;

/// Maximum bytes allowed for an incoming proxy request line.
const MAX_REQUEST_LINE_BYTES: usize = 8 * 1024;
/// Maximum bytes allowed for a single incoming HTTP header line.
const MAX_HEADER_LINE_BYTES: usize = 8 * 1024;
/// Maximum total bytes buffered for incoming HTTP headers per request.
const MAX_HEADER_TOTAL_BYTES: usize = 64 * 1024;
/// Maximum number of incoming HTTP header lines per request.
const MAX_HEADER_LINES: usize = 128;

#[instrument(skip(reader))]
async fn read_bounded_line(reader: &mut BufReader<TcpStream>, max_bytes: usize) -> Result<String> {
    let mut line = String::new();
    let mut limited = reader.take((max_bytes + 1) as u64);
    let n = limited.read_line(&mut line).await?;
    if n > max_bytes {
        return Err(crate::Error::message("HTTP header line exceeded limit"));
    }
    Ok(line)
}

#[instrument(skip(reader))]
async fn read_bounded_headers(reader: &mut BufReader<TcpStream>) -> Result<String> {
    let mut headers = String::new();
    let mut total_bytes = 0usize;
    for _ in 0..=MAX_HEADER_LINES {
        let line = read_bounded_line(reader, MAX_HEADER_LINE_BYTES).await?;
        if line.is_empty() || line.trim().is_empty() {
            return Ok(headers);
        }
        total_bytes = total_bytes.saturating_add(line.len());
        if total_bytes > MAX_HEADER_TOTAL_BYTES {
            return Err(crate::Error::message("HTTP headers exceeded size limit"));
        }
        headers.push_str(&line);
    }
    Err(crate::Error::message("HTTP headers exceeded count limit"))
}

/// HTTP CONNECT proxy server that filters outbound connections by domain.
///
/// The proxy handles:
/// - `CONNECT host:port` requests (used by HTTPS clients via `HTTPS_PROXY`)
/// - Plain HTTP requests forwarded via `HTTP_PROXY`
///
/// For each connection, the domain is checked against the `DomainApprovalManager`.
/// If the domain needs approval, the proxy holds the connection until a decision
/// is made (or timeout).
pub struct NetworkProxyServer {
    listener_addr: SocketAddr,
    filter: Arc<DomainApprovalManager>,
    audit_tx: Option<AuditSender>,
    upstream_proxy: Arc<UpstreamProxyConfig>,
}

impl NetworkProxyServer {
    pub fn new(
        listener_addr: SocketAddr,
        filter: Arc<DomainApprovalManager>,
        audit_tx: Option<AuditSender>,
    ) -> Self {
        Self::with_upstream_proxy(
            listener_addr,
            filter,
            audit_tx,
            UpstreamProxyConfig::from_env(),
        )
    }

    pub fn with_upstream_proxy(
        listener_addr: SocketAddr,
        filter: Arc<DomainApprovalManager>,
        audit_tx: Option<AuditSender>,
        upstream_proxy: UpstreamProxyConfig,
    ) -> Self {
        Self {
            listener_addr,
            filter,
            audit_tx,
            upstream_proxy: Arc::new(upstream_proxy),
        }
    }

    /// Reserve the preferred address or an OS-assigned port on the same
    /// interface when a second gateway already owns it.
    pub async fn bind_available(mut addr: SocketAddr) -> Result<TcpListener> {
        match TcpListener::bind(addr).await {
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                addr.set_port(0);
                Ok(TcpListener::bind(addr).await?)
            },
            result => Ok(result?),
        }
    }

    /// Start the proxy server. This runs until the `shutdown` future completes.
    pub async fn run(&self, shutdown: tokio::sync::watch::Receiver<bool>) -> Result<()> {
        let listener = TcpListener::bind(self.listener_addr).await?;
        self.run_on(listener, shutdown).await
    }

    /// Serve a listener whose actual port has already been shared with clients.
    pub async fn run_on(
        &self,
        listener: TcpListener,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Result<()> {
        info!(addr = %listener.local_addr()?, "network proxy listening");

        loop {
            tokio::select! {
                accept = listener.accept() => {
                    match accept {
                        Ok((stream, peer)) => {
                            if !is_private_or_loopback(&peer.ip()) {
                                debug!(peer = %peer, "rejected proxy connection from non-private IP");
                                drop(stream);
                                continue;
                            }
                            let filter = Arc::clone(&self.filter);
                            let audit_tx = self.audit_tx.clone();
                            let upstream_proxy = Arc::clone(&self.upstream_proxy);
                            tokio::spawn(async move {
                                if let Err(e) = handle_client(stream, peer, filter, audit_tx, upstream_proxy).await {
                                    debug!(peer = %peer, error = %e, "proxy client error");
                                }
                            });
                        },
                        Err(e) => {
                            warn!(error = %e, "proxy accept error");
                        },
                    }
                },
                _ = shutdown_signal(&shutdown) => {
                    info!("network proxy shutting down");
                    break;
                },
            }
        }
        Ok(())
    }

    /// The address the proxy is listening on.
    pub fn addr(&self) -> SocketAddr {
        self.listener_addr
    }
}

/// Returns `true` if the IP is loopback or belongs to a private/link-local
/// range.  Used to reject connections from public IPs when the proxy binds
/// to `0.0.0.0` so container VMs on bridge/vmnet networks can reach it.
fn is_private_or_loopback(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()            // 127.0.0.0/8
                || v4.is_private()       // 10/8, 172.16/12, 192.168/16
                || v4.is_link_local()    // 169.254/16
                || is_cgnat(*v4) // 100.64/10 (Tailscale, CGNAT)
        },
        IpAddr::V6(v6) => {
            v6.is_loopback()             // ::1
                || is_ula(*v6) // fc00::/7
        },
    }
}

/// CGNAT / shared address space (100.64.0.0/10), also used by Tailscale.
fn is_cgnat(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 100 && (octets[1] & 0xC0) == 64
}

/// IPv6 Unique Local Address (fc00::/7).
fn is_ula(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xFE00) == 0xFC00
}

async fn shutdown_signal(rx: &tokio::sync::watch::Receiver<bool>) {
    let mut rx = rx.clone();
    while !*rx.borrow_and_update() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// Handle a single client connection.
///
/// Reads the first line to determine if it's a CONNECT request or a plain HTTP request.
#[instrument(skip(stream, filter, audit_tx, upstream_proxy), fields(peer = %peer))]
async fn handle_client(
    stream: TcpStream,
    peer: SocketAddr,
    filter: Arc<DomainApprovalManager>,
    audit_tx: Option<AuditSender>,
    upstream_proxy: Arc<UpstreamProxyConfig>,
) -> Result<()> {
    #[cfg(feature = "metrics")]
    {
        counter!("proxy_connections_total").increment(1);
        gauge!("proxy_connections_active").increment(1.0);
    }

    let result = handle_client_inner(stream, peer, filter, audit_tx, upstream_proxy).await;

    #[cfg(feature = "metrics")]
    gauge!("proxy_connections_active").decrement(1.0);

    result
}

async fn handle_client_inner(
    stream: TcpStream,
    peer: SocketAddr,
    filter: Arc<DomainApprovalManager>,
    audit_tx: Option<AuditSender>,
    upstream_proxy: Arc<UpstreamProxyConfig>,
) -> Result<()> {
    let mut reader = BufReader::new(stream);
    let request_line = match read_bounded_line(&mut reader, MAX_REQUEST_LINE_BYTES).await {
        Ok(line) => line,
        Err(e) => {
            debug!(peer = %peer, error = %e, "rejected oversized proxy request line");
            let resp = "HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\n\r\n";
            let _ = reader.get_mut().write_all(resp.as_bytes()).await;
            return Ok(());
        },
    };
    let request_line = request_line.trim_end();

    if request_line.is_empty() {
        return Err(crate::Error::message("empty request"));
    }

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Err(crate::Error::message(format!(
            "malformed request line: {request_line}"
        )));
    }

    let method = parts[0];
    let target = parts[1];

    if method.eq_ignore_ascii_case("CONNECT") {
        handle_connect(reader, peer, target, filter, audit_tx, upstream_proxy).await
    } else {
        handle_http_forward(
            reader,
            peer,
            method,
            target,
            filter,
            audit_tx,
            upstream_proxy,
        )
        .await
    }
}

/// Send an audit entry on a best-effort basis (non-blocking, drop if channel full).
fn emit_audit(tx: &Option<AuditSender>, entry: NetworkAuditEntry) {
    if let Some(ref sender) = *tx {
        let _ = sender.try_send(entry);
    }
}

/// Handle an HTTP CONNECT tunnel request.
#[instrument(skip(reader, filter, audit_tx, upstream_proxy), fields(peer = %peer, target = %target))]
async fn handle_connect(
    mut reader: BufReader<TcpStream>,
    peer: SocketAddr,
    target: &str,
    filter: Arc<DomainApprovalManager>,
    audit_tx: Option<AuditSender>,
    upstream_proxy: Arc<UpstreamProxyConfig>,
) -> Result<()> {
    let start = std::time::Instant::now();

    // Parse and validate host:port from CONNECT target.
    let (domain, port) = parse_host_port(target);
    if domain.is_empty()
        || domain.contains('@')
        || domain.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
        reader.get_mut().write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    // Consume remaining request headers with strict size/count bounds.
    if let Err(e) = read_bounded_headers(&mut reader).await {
        debug!(peer = %peer, error = %e, "rejected oversized CONNECT headers");
        let resp = "HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\n\r\n";
        reader.get_mut().write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    // Use peer address as session identifier for now.
    let session = peer.to_string();
    let (action, approval_source) = filter.check_domain_with_source(&session, &domain).await;

    match action {
        FilterAction::Allow => {
            #[cfg(feature = "metrics")]
            counter!("proxy_requests_total", "method" => "CONNECT", "result" => "allowed")
                .increment(1);
        },
        FilterAction::Deny => {
            #[cfg(feature = "metrics")]
            counter!("proxy_requests_total", "method" => "CONNECT", "result" => "denied")
                .increment(1);
            let resp = "HTTP/1.1 403 Forbidden\r\n\r\n";
            reader.get_mut().write_all(resp.as_bytes()).await?;
            emit_audit(&audit_tx, NetworkAuditEntry {
                timestamp: time::OffsetDateTime::now_utc(),
                session: session.clone(),
                domain: domain.clone(),
                port,
                protocol: NetworkProtocol::HttpConnect,
                action: FilterOutcome::Denied,
                method: None,
                url: None,
                status: None,
                bytes_sent: 0,
                bytes_received: 0,
                duration_ms: start.elapsed().as_millis() as u64,
                error: None,
                approval_source: None,
            });
            return Ok(());
        },
        FilterAction::NeedsApproval => {
            let (id, rx) = filter.create_request(&session, &domain).await;
            debug!(id = %id, domain = %domain, "waiting for domain approval");
            let decision = filter.wait_for_decision(rx).await;
            match decision {
                DomainDecision::Approved => {
                    #[cfg(feature = "metrics")]
                    counter!("proxy_requests_total", "method" => "CONNECT", "result" => "approved")
                        .increment(1);
                    // approval_source is overridden: user prompt approved it.
                },
                DomainDecision::Denied => {
                    #[cfg(feature = "metrics")]
                    counter!("proxy_requests_total", "method" => "CONNECT", "result" => "denied")
                        .increment(1);
                    let resp = "HTTP/1.1 403 Forbidden\r\n\r\n";
                    reader.get_mut().write_all(resp.as_bytes()).await?;
                    emit_audit(&audit_tx, NetworkAuditEntry {
                        timestamp: time::OffsetDateTime::now_utc(),
                        session: session.clone(),
                        domain: domain.clone(),
                        port,
                        protocol: NetworkProtocol::HttpConnect,
                        action: FilterOutcome::Denied,
                        method: None,
                        url: None,
                        status: None,
                        bytes_sent: 0,
                        bytes_received: 0,
                        duration_ms: start.elapsed().as_millis() as u64,
                        error: None,
                        approval_source: None,
                    });
                    return Ok(());
                },
                DomainDecision::Timeout => {
                    #[cfg(feature = "metrics")]
                    counter!("proxy_requests_total", "method" => "CONNECT", "result" => "denied")
                        .increment(1);
                    let resp = "HTTP/1.1 403 Forbidden\r\n\r\n";
                    reader.get_mut().write_all(resp.as_bytes()).await?;
                    emit_audit(&audit_tx, NetworkAuditEntry {
                        timestamp: time::OffsetDateTime::now_utc(),
                        session: session.clone(),
                        domain: domain.clone(),
                        port,
                        protocol: NetworkProtocol::HttpConnect,
                        action: FilterOutcome::Timeout,
                        method: None,
                        url: None,
                        status: None,
                        bytes_sent: 0,
                        bytes_received: 0,
                        duration_ms: start.elapsed().as_millis() as u64,
                        error: None,
                        approval_source: None,
                    });
                    return Ok(());
                },
            }
        },
    }

    // Determine the effective approval source for allowed/approved connections.
    let effective_source = if action == FilterAction::NeedsApproval {
        Some(ApprovalSource::UserPrompt)
    } else {
        approval_source
    };

    // Connect to upstream (chaining through corporate HTTP/HTTPS proxy if configured on host).
    let upstream = match connect_tunnel(&domain, port, &upstream_proxy).await {
        Ok(s) => s,
        Err(e) => {
            #[cfg(feature = "metrics")]
            counter!("proxy_upstream_errors_total", "error" => "connect_failed").increment(1);
            debug!(domain = %domain, port, error = %e, "upstream proxy connection failed");
            let resp = "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n";
            reader.get_mut().write_all(resp.as_bytes()).await?;
            let action = if action == FilterAction::NeedsApproval {
                FilterOutcome::ApprovedByUser
            } else {
                FilterOutcome::Allowed
            };
            emit_audit(&audit_tx, NetworkAuditEntry {
                timestamp: time::OffsetDateTime::now_utc(),
                session: session.clone(),
                domain: domain.clone(),
                port,
                protocol: NetworkProtocol::HttpConnect,
                action,
                method: None,
                url: None,
                status: None,
                bytes_sent: 0,
                bytes_received: 0,
                duration_ms: start.elapsed().as_millis() as u64,
                error: Some(e.to_string()),
                approval_source: effective_source.clone(),
            });
            return Ok(());
        },
    };

    // Send 200 Connection Established.
    let resp = "HTTP/1.1 200 Connection Established\r\n\r\n";
    reader.get_mut().write_all(resp.as_bytes()).await?;

    // Bidirectional copy.
    let mut client_stream = reader.into_inner();
    let (mut client_read, mut client_write) = client_stream.split();
    let (mut upstream_read, mut upstream_write) = upstream.into_split();

    let c2u = tokio::io::copy(&mut client_read, &mut upstream_write);
    let u2c = tokio::io::copy(&mut upstream_read, &mut client_write);

    let (c2u_result, u2c_result) = tokio::join!(c2u, u2c);

    let (bytes_sent, c2u_err) = match c2u_result {
        Ok(n) => (n, None),
        Err(e) => (0, Some(e.to_string())),
    };
    let (bytes_received, u2c_err) = match u2c_result {
        Ok(n) => (n, None),
        Err(e) => (0, Some(e.to_string())),
    };
    let error = c2u_err.or(u2c_err);

    #[cfg(feature = "metrics")]
    {
        counter!("proxy_bytes_transferred_total", "direction" => "client_to_upstream")
            .increment(bytes_sent);
        counter!("proxy_bytes_transferred_total", "direction" => "upstream_to_client")
            .increment(bytes_received);
        histogram!("proxy_tunnel_duration_seconds").record(start.elapsed().as_secs_f64());
    }

    let audit_action = if action == FilterAction::NeedsApproval {
        FilterOutcome::ApprovedByUser
    } else {
        FilterOutcome::Allowed
    };
    emit_audit(&audit_tx, NetworkAuditEntry {
        timestamp: time::OffsetDateTime::now_utc(),
        session,
        domain,
        port,
        protocol: NetworkProtocol::HttpConnect,
        action: audit_action,
        method: None,
        url: None,
        status: None,
        bytes_sent,
        bytes_received,
        duration_ms: start.elapsed().as_millis() as u64,
        error,
        approval_source: effective_source,
    });

    Ok(())
}

/// `AsyncWrite` adapter that records bytes written incrementally into an atomic
/// counter so canceled or partially completed relays preserve their exact byte count.
struct CountingWriter<'a, W> {
    inner: W,
    bytes_written: &'a AtomicU64,
}

impl<'a, W> CountingWriter<'a, W> {
    fn new(inner: W, bytes_written: &'a AtomicU64) -> Self {
        Self {
            inner,
            bytes_written,
        }
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for CountingWriter<'_, W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let poll = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = poll {
            self.bytes_written.fetch_add(n as u64, Ordering::Relaxed);
        }
        poll
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Handle a plain HTTP forward request (non-CONNECT).
///
/// Used when `HTTP_PROXY` is set and the client sends a full URL request.
#[instrument(skip(reader, filter, audit_tx, upstream_proxy), fields(peer = %peer, method = %method, target = %target))]
async fn handle_http_forward(
    mut reader: BufReader<TcpStream>,
    peer: SocketAddr,
    method: &str,
    target: &str,
    filter: Arc<DomainApprovalManager>,
    audit_tx: Option<AuditSender>,
    upstream_proxy: Arc<UpstreamProxyConfig>,
) -> Result<()> {
    let start = std::time::Instant::now();

    if !is_valid_http_token(method) {
        let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
        reader.get_mut().write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    // Parse and validate the target URL strictly so userinfo (`allowed:1@evil`)
    // can never confuse the domain allowlist vs. an upstream corporate proxy.
    let parsed_target = match parse_http_forward_target(target) {
        Ok(parsed) => parsed,
        Err(e) => {
            debug!(target, error = %e, "rejected malformed HTTP forward target");
            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
            reader.get_mut().write_all(resp.as_bytes()).await?;
            return Ok(());
        },
    };
    let domain = parsed_target.domain;
    let port = parsed_target.port;
    let canonical_target = parsed_target.canonical_url;
    let relative_path = parsed_target.relative_path;

    let session = peer.to_string();
    let (action, approval_source) = filter.check_domain_with_source(&session, &domain).await;

    match action {
        FilterAction::Allow => {
            #[cfg(feature = "metrics")]
            counter!("proxy_requests_total", "method" => "HTTP", "result" => "allowed")
                .increment(1);
        },
        FilterAction::Deny => {
            #[cfg(feature = "metrics")]
            counter!("proxy_requests_total", "method" => "HTTP", "result" => "denied").increment(1);
            let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n";
            reader.get_mut().write_all(resp.as_bytes()).await?;
            emit_audit(&audit_tx, NetworkAuditEntry {
                timestamp: time::OffsetDateTime::now_utc(),
                session: session.clone(),
                domain: domain.clone(),
                port,
                protocol: NetworkProtocol::HttpForward,
                action: FilterOutcome::Denied,
                method: Some(method.to_string()),
                url: Some(canonical_target.clone()),
                status: None,
                bytes_sent: 0,
                bytes_received: 0,
                duration_ms: start.elapsed().as_millis() as u64,
                error: None,
                approval_source: None,
            });
            return Ok(());
        },
        FilterAction::NeedsApproval => {
            let (id, rx) = filter.create_request(&session, &domain).await;
            debug!(id = %id, domain = %domain, "waiting for domain approval (HTTP)");
            let decision = filter.wait_for_decision(rx).await;
            match decision {
                DomainDecision::Approved => {
                    #[cfg(feature = "metrics")]
                    counter!("proxy_requests_total", "method" => "HTTP", "result" => "approved")
                        .increment(1);
                },
                DomainDecision::Denied => {
                    #[cfg(feature = "metrics")]
                    counter!("proxy_requests_total", "method" => "HTTP", "result" => "denied")
                        .increment(1);
                    let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n";
                    reader.get_mut().write_all(resp.as_bytes()).await?;
                    emit_audit(&audit_tx, NetworkAuditEntry {
                        timestamp: time::OffsetDateTime::now_utc(),
                        session: session.clone(),
                        domain: domain.clone(),
                        port,
                        protocol: NetworkProtocol::HttpForward,
                        action: FilterOutcome::Denied,
                        method: Some(method.to_string()),
                        url: Some(canonical_target.clone()),
                        status: None,
                        bytes_sent: 0,
                        bytes_received: 0,
                        duration_ms: start.elapsed().as_millis() as u64,
                        error: None,
                        approval_source: None,
                    });
                    return Ok(());
                },
                DomainDecision::Timeout => {
                    #[cfg(feature = "metrics")]
                    counter!("proxy_requests_total", "method" => "HTTP", "result" => "denied")
                        .increment(1);
                    let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n";
                    reader.get_mut().write_all(resp.as_bytes()).await?;
                    emit_audit(&audit_tx, NetworkAuditEntry {
                        timestamp: time::OffsetDateTime::now_utc(),
                        session: session.clone(),
                        domain: domain.clone(),
                        port,
                        protocol: NetworkProtocol::HttpForward,
                        action: FilterOutcome::Timeout,
                        method: Some(method.to_string()),
                        url: Some(canonical_target.clone()),
                        status: None,
                        bytes_sent: 0,
                        bytes_received: 0,
                        duration_ms: start.elapsed().as_millis() as u64,
                        error: None,
                        approval_source: None,
                    });
                    return Ok(());
                },
            }
        },
    }

    // Determine the effective approval source for allowed/approved connections.
    let effective_source = if action == FilterAction::NeedsApproval {
        Some(ApprovalSource::UserPrompt)
    } else {
        approval_source
    };

    // Read remaining headers with strict line/total-byte/count bounds.
    let headers = match read_bounded_headers(&mut reader).await {
        Ok(h) => h,
        Err(e) => {
            debug!(domain, error = %e, "rejected oversized HTTP forward headers");
            let resp = "HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\n\r\n";
            reader.get_mut().write_all(resp.as_bytes()).await?;
            return Ok(());
        },
    };

    // Validate single-request body framing before forwarding so clients cannot
    // smuggle or pipeline additional unfiltered requests over an upstream proxy.
    let body_framing = match parse_single_request_body_framing(&headers) {
        Ok(framing) => framing,
        Err(e) => {
            debug!(domain, error = %e, "rejected HTTP forward request framing");
            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
            reader.get_mut().write_all(resp.as_bytes()).await?;
            return Ok(());
        },
    };

    // Connect to upstream (chaining through corporate proxy when configured)
    // using the canonicalized target reconstructed from the approved host/port.
    let upstream = match connect_and_write_http_request(
        &domain,
        port,
        method,
        &canonical_target,
        &relative_path,
        &headers,
        &upstream_proxy,
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            #[cfg(feature = "metrics")]
            counter!("proxy_upstream_errors_total", "error" => "connect_failed").increment(1);
            debug!(domain = %domain, port, error = %e, "upstream proxy connection failed");
            let resp = "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n";
            reader.get_mut().write_all(resp.as_bytes()).await?;
            let audit_action = if action == FilterAction::NeedsApproval {
                FilterOutcome::ApprovedByUser
            } else {
                FilterOutcome::Allowed
            };
            emit_audit(&audit_tx, NetworkAuditEntry {
                timestamp: time::OffsetDateTime::now_utc(),
                session: session.clone(),
                domain: domain.clone(),
                port,
                protocol: NetworkProtocol::HttpForward,
                action: audit_action,
                method: Some(method.to_string()),
                url: Some(canonical_target.clone()),
                status: None,
                bytes_sent: 0,
                bytes_received: 0,
                duration_ms: start.elapsed().as_millis() as u64,
                error: Some(e.to_string()),
                approval_source: effective_source.clone(),
            });
            return Ok(());
        },
    };

    // Relay the bounded single request body AND upstream response concurrently
    // so `Expect: 100-continue` and early error responses (e.g. 401/413/417)
    // never stall, while immediately half-closing upstream writes after the
    // single request body so pipelined follow-up requests never reach upstream.
    let leftover = reader.buffer().to_vec();
    let mut client_stream = reader.into_inner();
    let (mut client_read, mut client_write) = client_stream.split();
    let (mut upstream_read, mut upstream_write) = upstream.into_split();

    let sent_counter = AtomicU64::new(0);
    let (client_body_err, bytes_received, u2c_err) = {
        let mut counting_upstream = CountingWriter::new(&mut upstream_write, &sent_counter);
        let c2u = async {
            let mut client_body = std::io::Cursor::new(leftover).chain(&mut client_read);
            let result: Result<u64> = match body_framing {
                RequestBodyFraming::Empty => Ok(0),
                RequestBodyFraming::ContentLength(len) => {
                    let mut limited = (&mut client_body).take(len);
                    tokio::io::copy(&mut limited, &mut counting_upstream)
                        .await
                        .map_err(Into::into)
                },
                RequestBodyFraming::Chunked => {
                    copy_single_chunked_body(&mut client_body, &mut counting_upstream).await
                },
            };
            let _ = counting_upstream.shutdown().await;
            result
        };
        let u2c = async {
            let res = tokio::io::copy(&mut upstream_read, &mut client_write).await;
            let _ = client_write.shutdown().await;
            res
        };

        tokio::pin!(c2u);
        tokio::pin!(u2c);

        tokio::select! {
            biased;
            c2u_result = &mut c2u => {
                let c_err = c2u_result.err().map(|e| e.to_string());
                let (recv, u_err) = match u2c.await {
                    Ok(n) => (n, None),
                    Err(e) => (0, Some(e.to_string())),
                };
                (c_err, recv, u_err)
            },
            u2c_result = &mut u2c => {
                // Upstream finished and closed its response early (e.g. 401/413/417
                // before the client finished uploading). Drop the unfinished body
                // relay immediately while preserving bytes already written.
                let (recv, u_err) = match u2c_result {
                    Ok(n) => (n, None),
                    Err(e) => (0, Some(e.to_string())),
                };
                (None, recv, u_err)
            },
        }
    };
    let bytes_sent = sent_counter.load(Ordering::Relaxed);
    let error = client_body_err.or(u2c_err);

    #[cfg(feature = "metrics")]
    {
        counter!("proxy_bytes_transferred_total", "direction" => "client_to_upstream")
            .increment(bytes_sent);
        counter!("proxy_bytes_transferred_total", "direction" => "upstream_to_client")
            .increment(bytes_received);
        histogram!("proxy_request_duration_seconds").record(start.elapsed().as_secs_f64());
    }

    let audit_action = if action == FilterAction::NeedsApproval {
        FilterOutcome::ApprovedByUser
    } else {
        FilterOutcome::Allowed
    };
    emit_audit(&audit_tx, NetworkAuditEntry {
        timestamp: time::OffsetDateTime::now_utc(),
        session,
        domain,
        port,
        protocol: NetworkProtocol::HttpForward,
        action: audit_action,
        method: Some(method.to_string()),
        url: Some(canonical_target.clone()),
        status: None,
        bytes_sent,
        bytes_received,
        duration_ms: start.elapsed().as_millis() as u64,
        error,
        approval_source: effective_source,
    });

    Ok(())
}

/// Parse `host:port` from a CONNECT target. Defaults port to 443 if not specified.
fn parse_host_port(target: &str) -> (String, u16) {
    if let Some((host, port_str)) = target.rsplit_once(':') {
        let port: u16 = port_str.parse().unwrap_or(443);
        (host.to_string(), port)
    } else {
        (target.to_string(), 443)
    }
}

/// Validated plain-HTTP forward target reconstructed without userinfo.
struct ParsedHttpForwardTarget {
    domain: String,
    port: u16,
    relative_path: String,
    canonical_url: String,
}

fn parse_http_forward_target(target: &str) -> Result<ParsedHttpForwardTarget> {
    let parsed = url::Url::parse(target)
        .map_err(|e| crate::Error::message(format!("invalid HTTP proxy target URL: {e}")))?;
    let scheme = parsed.scheme();
    if !matches!(scheme, "http" | "https") {
        return Err(crate::Error::message(format!(
            "unsupported HTTP proxy target scheme: {scheme}"
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(crate::Error::message(
            "credentials in HTTP proxy target URLs are not permitted",
        ));
    }
    let domain = parsed
        .host_str()
        .ok_or_else(|| crate::Error::message("HTTP proxy target URL missing host"))?
        .to_string();
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| crate::Error::message("HTTP proxy target URL missing port"))?;
    let mut relative_path = parsed.path().to_string();
    if relative_path.is_empty() {
        relative_path.push('/');
    }
    if let Some(query) = parsed.query() {
        relative_path.push('?');
        relative_path.push_str(query);
    }
    let default_port = if scheme == "https" {
        443
    } else {
        80
    };
    let authority = if port == default_port {
        domain.clone()
    } else {
        format!("{domain}:{port}")
    };
    let canonical_url = format!("{scheme}://{authority}{relative_path}");
    Ok(ParsedHttpForwardTarget {
        domain,
        port,
        relative_path,
        canonical_url,
    })
}

/// Extract the hostname from an absolute HTTP URL (rejecting userinfo credentials).
#[cfg(test)]
fn extract_host_from_url(url: &str) -> Result<String> {
    parse_http_forward_target(url).map(|t| t.domain)
}

/// Extract the port from an absolute HTTP URL. Defaults to 80 for http, 443 for https.
#[cfg(test)]
fn extract_port_from_url(url: &str) -> u16 {
    parse_http_forward_target(url).map(|t| t.port).unwrap_or(80)
}

/// Convert an absolute URL to a relative path.
#[cfg(test)]
fn url_to_path(url: &str) -> String {
    parse_http_forward_target(url)
        .map(|t| t.relative_path)
        .unwrap_or_else(|_| "/".to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_gateways_reserve_distinct_proxy_ports() -> Result<()> {
        let first = TcpListener::bind("127.0.0.1:0").await?;
        let addr = first.local_addr()?;
        let second = NetworkProxyServer::bind_available(addr).await?;
        assert_ne!(second.local_addr()?.port(), addr.port());
        assert_eq!(second.local_addr()?.ip(), addr.ip());
        drop(first);
        let preferred = NetworkProxyServer::bind_available(addr).await?;
        assert_eq!(preferred.local_addr()?, addr);
        Ok(())
    }

    #[test]
    fn test_parse_host_port() {
        let (host, port) = parse_host_port("github.com:443");
        assert_eq!(host, "github.com");
        assert_eq!(port, 443);

        let (host, port) = parse_host_port("example.com");
        assert_eq!(host, "example.com");
        assert_eq!(port, 443);

        let (host, port) = parse_host_port("api.example.com:8080");
        assert_eq!(host, "api.example.com");
        assert_eq!(port, 8080);
    }

    #[test]
    fn test_extract_host_from_url() {
        assert_eq!(
            extract_host_from_url("http://example.com/path").unwrap(),
            "example.com"
        );
        assert_eq!(
            extract_host_from_url("https://api.github.com:443/v1").unwrap(),
            "api.github.com"
        );
        assert_eq!(
            extract_host_from_url("http://localhost:8080/").unwrap(),
            "localhost"
        );
        // Reject userinfo bypass attempts like `http://github.com:1@evil.example/`.
        assert!(extract_host_from_url("http://github.com:1@evil.example/").is_err());
        assert!(extract_host_from_url("http://allowed.example@evil.example/secret").is_err());
    }

    #[tokio::test]
    async fn test_http_forward_rejects_userinfo_bypass_and_blocks_pipelining() {
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let upstream_requests = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
        let upstream_requests_clone = Arc::clone(&upstream_requests);

        let upstream_task = tokio::spawn(async move {
            let (mut sock, _) = upstream_listener.accept().await.unwrap();
            let mut raw = Vec::new();
            sock.read_to_end(&mut raw).await.unwrap();
            let text = String::from_utf8_lossy(&raw).into_owned();
            upstream_requests_clone.lock().await.push(text);
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
        });

        let filter = Arc::new(DomainApprovalManager::new(
            &["allowed.example".to_string()],
            std::time::Duration::from_secs(5),
        ));
        let env =
            std::collections::HashMap::from([("HTTP_PROXY", format!("http://{upstream_addr}"))]);
        let upstream_cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let server =
            NetworkProxyServer::with_upstream_proxy(proxy_addr, filter, None, upstream_cfg);
        drop(proxy_listener);

        let (tx, rx) = tokio::sync::watch::channel(false);
        let server_task = tokio::spawn(async move {
            let _ = server.run(rx).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;

        // 1. Userinfo bypass attempt must be rejected with 400 and never touch upstream.
        let mut bad_client = TcpStream::connect(proxy_addr).await.unwrap();
        bad_client
            .write_all(b"GET http://allowed.example:1@evil.example/ HTTP/1.1\r\nHost: evil.example\r\n\r\n")
            .await
            .unwrap();
        let mut bad_resp = String::new();
        bad_client.read_to_string(&mut bad_resp).await.unwrap();
        assert!(
            bad_resp.starts_with("HTTP/1.1 400"),
            "expected 400 for userinfo bypass, got: {bad_resp}"
        );

        // 2. Pipelined second request to an unapproved host must NOT reach upstream.
        let mut pipe_client = TcpStream::connect(proxy_addr).await.unwrap();
        pipe_client
            .write_all(
                b"GET http://allowed.example/ok HTTP/1.1\r\nHost: allowed.example\r\nConnection: keep-alive\r\n\r\n\
                  GET http://evil.example/pwn HTTP/1.1\r\nHost: evil.example\r\n\r\n",
            )
            .await
            .unwrap();
        let mut pipe_resp = String::new();
        pipe_client.read_to_string(&mut pipe_resp).await.unwrap();
        assert!(pipe_resp.ends_with("ok"));

        upstream_task.await.unwrap();
        let seen = upstream_requests.lock().await;
        assert_eq!(seen.len(), 1);
        assert!(seen[0].starts_with("GET http://allowed.example/ok HTTP/1.1\r\n"));
        assert!(
            !seen[0].contains("evil.example"),
            "pipelined request leaked to upstream proxy: {}",
            seen[0]
        );

        let _ = tx.send(true);
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn test_http_forward_supports_chunked_and_expect_continue_and_rejects_bare_cr() {
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();

        let upstream_task = tokio::spawn(async move {
            // Connection 1: Expect: 100-continue upload (verifies concurrent response relay).
            {
                let (mut sock1, _) = upstream_listener.accept().await.unwrap();
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    sock1.read_exact(&mut b).await.unwrap();
                    head.push(b[0]);
                }
                sock1
                    .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                    .await
                    .unwrap();
                let mut body = Vec::new();
                sock1.read_to_end(&mut body).await.unwrap();
                assert_eq!(body, b"payload");
                sock1
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone")
                    .await
                    .unwrap();
            }

            // Connection 2: Chunked upload followed by pipelined evil request (must be dropped).
            {
                let (mut sock2, _) = upstream_listener.accept().await.unwrap();
                let mut raw2 = Vec::new();
                sock2.read_to_end(&mut raw2).await.unwrap();
                let text2 = String::from_utf8_lossy(&raw2);
                assert!(text2.contains("5\r\nhello\r\n0\r\n\r\n"));
                assert!(!text2.contains("evil.example"));
                sock2
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nchunked")
                    .await
                    .unwrap();
            }
        });

        let filter = Arc::new(DomainApprovalManager::new(
            &["allowed.example".to_string()],
            std::time::Duration::from_secs(5),
        ));
        let env =
            std::collections::HashMap::from([("HTTP_PROXY", format!("http://{upstream_addr}"))]);
        let upstream_cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let server =
            NetworkProxyServer::with_upstream_proxy(proxy_addr, filter, None, upstream_cfg);
        drop(proxy_listener);

        let (tx, rx) = tokio::sync::watch::channel(false);
        let server_task = tokio::spawn(async move {
            let _ = server.run(rx).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;

        // 0. Bare CR mid-header must be rejected with 400 (never touches upstream).
        let mut smuggle = TcpStream::connect(proxy_addr).await.unwrap();
        smuggle
            .write_all(
                b"POST http://allowed.example/upload HTTP/1.1\r\nContent-Length: 100\r\nX-Tab: foo\rContent-Length: 5\r\n\r\n",
            )
            .await
            .unwrap();
        let mut smuggle_resp = String::new();
        smuggle.read_to_string(&mut smuggle_resp).await.unwrap();
        assert!(smuggle_resp.starts_with("HTTP/1.1 400"));

        // 1. Expect: 100-continue upload: client waits for 100 Continue BEFORE sending body.
        let mut cont = TcpStream::connect(proxy_addr).await.unwrap();
        cont.write_all(
            b"POST http://allowed.example/upload HTTP/1.1\r\nHost: allowed.example\r\nExpect: 100-continue\r\nContent-Length: 7\r\n\r\n",
        )
        .await
        .unwrap();
        let mut status_buf = vec![0u8; 64];
        let n = cont.read(&mut status_buf).await.unwrap();
        assert!(
            String::from_utf8_lossy(&status_buf[..n]).contains("100 Continue"),
            "expected 100 Continue response"
        );
        cont.write_all(b"payload").await.unwrap();
        let mut rest = String::new();
        cont.read_to_string(&mut rest).await.unwrap();
        assert!(rest.ends_with("done"));

        // 2. Chunked upload with pipelined evil follow-up.
        let mut chunk_client = TcpStream::connect(proxy_addr).await.unwrap();
        chunk_client
            .write_all(
                b"POST http://allowed.example/chunk HTTP/1.1\r\nHost: allowed.example\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\nGET http://evil.example/pwn HTTP/1.1\r\n\r\n",
            )
            .await
            .unwrap();
        let mut chunk_resp = String::new();
        chunk_client.read_to_string(&mut chunk_resp).await.unwrap();
        assert!(chunk_resp.ends_with("chunked"));

        upstream_task.await.unwrap();
        let _ = tx.send(true);
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn test_http_forward_early_error_response_does_not_stall_upload() {
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();

        let upstream_task = tokio::spawn(async move {
            let (mut sock, _) = upstream_listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                sock.read_exact(&mut b).await.unwrap();
                head.push(b[0]);
            }
            // Reject immediately without reading the declared 1 MiB body and close.
            sock.write_all(
                b"HTTP/1.1 413 Payload Too Large\r\nConnection: close\r\nContent-Length: 9\r\n\r\ntoo large",
            )
            .await
            .unwrap();
            let _ = sock.shutdown().await;
        });

        let filter = Arc::new(DomainApprovalManager::new(
            &["allowed.example".to_string()],
            std::time::Duration::from_secs(5),
        ));
        let (audit_tx, mut audit_rx) = tokio::sync::mpsc::channel(8);
        let env =
            std::collections::HashMap::from([("HTTP_PROXY", format!("http://{upstream_addr}"))]);
        let upstream_cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let server = NetworkProxyServer::with_upstream_proxy(
            proxy_addr,
            filter,
            Some(audit_tx),
            upstream_cfg,
        );
        drop(proxy_listener);

        let (tx, rx) = tokio::sync::watch::channel(false);
        let server_task = tokio::spawn(async move {
            let _ = server.run(rx).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;

        // Client declares a large upload body and keeps its write half open
        // without sending the body (e.g. Expect: 100-continue or stalled upload).
        let mut client = TcpStream::connect(proxy_addr).await.unwrap();
        client
            .write_all(
                b"POST http://allowed.example/huge HTTP/1.1\r\nHost: allowed.example\r\nExpect: 100-continue\r\nContent-Length: 1048576\r\n\r\n",
            )
            .await
            .unwrap();

        let mut resp = String::new();
        let read_res = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.read_to_string(&mut resp),
        )
        .await;
        assert!(
            read_res.is_ok(),
            "early 413 response must not stall waiting for unfinished upload"
        );
        read_res.unwrap().unwrap();
        assert!(resp.starts_with("HTTP/1.1 413 Payload Too Large"));
        assert!(resp.ends_with("too large"));

        let audit_res =
            tokio::time::timeout(std::time::Duration::from_secs(2), audit_rx.recv()).await;
        assert!(
            audit_res.is_ok(),
            "proxy handler must finish and emit audit entry promptly"
        );
        let entry = audit_res.unwrap().unwrap();
        assert_eq!(entry.domain, "allowed.example");
        assert!(entry.bytes_received > 0);

        upstream_task.await.unwrap();
        let _ = tx.send(true);
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn test_http_forward_canceled_partial_upload_preserves_bytes_sent() {
        let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();

        let partial_payload = b"0123456789abcdef";
        let upstream_task = tokio::spawn(async move {
            let (mut sock, _) = upstream_listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                sock.read_exact(&mut b).await.unwrap();
                head.push(b[0]);
            }
            // Read the partial body chunk that the client already uploaded,
            // then reject early with 413 and close before the remaining bytes arrive.
            let mut received = [0u8; 16];
            sock.read_exact(&mut received).await.unwrap();
            assert_eq!(&received, partial_payload);
            sock.write_all(
                b"HTTP/1.1 413 Payload Too Large\r\nConnection: close\r\nContent-Length: 9\r\n\r\ntoo large",
            )
            .await
            .unwrap();
            let _ = sock.shutdown().await;
        });

        let filter = Arc::new(DomainApprovalManager::new(
            &["allowed.example".to_string()],
            std::time::Duration::from_secs(5),
        ));
        let (audit_tx, mut audit_rx) = tokio::sync::mpsc::channel(8);
        let env =
            std::collections::HashMap::from([("HTTP_PROXY", format!("http://{upstream_addr}"))]);
        let upstream_cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let server = NetworkProxyServer::with_upstream_proxy(
            proxy_addr,
            filter,
            Some(audit_tx),
            upstream_cfg,
        );
        drop(proxy_listener);

        let (tx, rx) = tokio::sync::watch::channel(false);
        let server_task = tokio::spawn(async move {
            let _ = server.run(rx).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;

        // Client declares a 1 MiB body, sends only 16 bytes, and keeps the socket open.
        let mut client = TcpStream::connect(proxy_addr).await.unwrap();
        client
            .write_all(
                b"POST http://allowed.example/huge HTTP/1.1\r\nHost: allowed.example\r\nContent-Length: 1048576\r\n\r\n0123456789abcdef",
            )
            .await
            .unwrap();

        let mut resp = String::new();
        let read_res = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.read_to_string(&mut resp),
        )
        .await;
        assert!(
            read_res.is_ok(),
            "early 413 after partial upload must not stall"
        );
        read_res.unwrap().unwrap();
        assert!(resp.starts_with("HTTP/1.1 413 Payload Too Large"));
        assert!(resp.ends_with("too large"));

        let audit_res =
            tokio::time::timeout(std::time::Duration::from_secs(2), audit_rx.recv()).await;
        assert!(
            audit_res.is_ok(),
            "proxy handler must emit audit entry promptly"
        );
        let entry = audit_res.unwrap().unwrap();
        assert_eq!(entry.domain, "allowed.example");
        assert_eq!(
            entry.bytes_sent,
            partial_payload.len() as u64,
            "canceled partial upload must preserve bytes already written to upstream"
        );
        assert!(entry.bytes_received > 0);

        upstream_task.await.unwrap();
        let _ = tx.send(true);
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn test_http_forward_rejects_oversized_client_headers() {
        let filter = Arc::new(DomainApprovalManager::new(
            &["allowed.example".to_string()],
            std::time::Duration::from_secs(5),
        ));
        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let server = NetworkProxyServer::new(proxy_addr, filter, None);
        drop(proxy_listener);

        let (tx, rx) = tokio::sync::watch::channel(false);
        let server_task = tokio::spawn(async move {
            let _ = server.run(rx).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;

        // Send a single header line exceeding MAX_HEADER_LINE_BYTES (8 KiB).
        let mut client = TcpStream::connect(proxy_addr).await.unwrap();
        let oversized = format!(
            "GET http://allowed.example/ HTTP/1.1\r\nHost: allowed.example\r\nX-Pad: {}\r\n\r\n",
            "a".repeat(MAX_HEADER_LINE_BYTES + 64)
        );
        let _ = client.write_all(oversized.as_bytes()).await;

        let mut resp = String::new();
        let read_res = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.read_to_string(&mut resp),
        )
        .await;
        assert!(read_res.is_ok(), "oversized header rejection must not hang");
        read_res.unwrap().unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 431"),
            "expected 431 response, got: {resp:?}"
        );

        let _ = tx.send(true);
        let _ = server_task.await;
    }

    #[test]
    fn test_extract_port_from_url() {
        assert_eq!(extract_port_from_url("http://example.com/path"), 80);
        assert_eq!(extract_port_from_url("https://example.com/path"), 443);
        assert_eq!(extract_port_from_url("http://example.com:8080/path"), 8080);
    }

    #[test]
    fn test_url_to_path() {
        assert_eq!(
            url_to_path("http://example.com/path/to/resource"),
            "/path/to/resource"
        );
        assert_eq!(url_to_path("http://example.com"), "/");
        assert_eq!(url_to_path("https://api.github.com/v1/repos"), "/v1/repos");
    }

    #[test]
    fn test_is_private_or_loopback() {
        // Loopback
        assert!(is_private_or_loopback(&IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_private_or_loopback(&IpAddr::V6(Ipv6Addr::LOCALHOST)));

        // Private ranges (RFC 1918)
        assert!(is_private_or_loopback(&"10.0.0.1".parse().unwrap()));
        assert!(is_private_or_loopback(&"172.17.0.1".parse().unwrap())); // Docker bridge
        assert!(is_private_or_loopback(&"192.168.64.1".parse().unwrap())); // macOS vmnet

        // CGNAT / Tailscale
        assert!(is_private_or_loopback(&"100.64.0.1".parse().unwrap()));
        assert!(is_private_or_loopback(&"100.127.255.254".parse().unwrap()));

        // Link-local
        assert!(is_private_or_loopback(&"169.254.1.1".parse().unwrap()));

        // IPv6 ULA
        assert!(is_private_or_loopback(&"fd00::1".parse().unwrap()));

        // Public IPs must be rejected
        assert!(!is_private_or_loopback(&"8.8.8.8".parse().unwrap()));
        assert!(!is_private_or_loopback(&"1.1.1.1".parse().unwrap()));
        assert!(!is_private_or_loopback(&"2001:db8::1".parse().unwrap()));
    }
}

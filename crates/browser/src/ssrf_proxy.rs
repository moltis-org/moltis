//! Localhost/container HTTP/CONNECT proxy enforcing SSRF validation and DNS
//! pinning for browser processes.
//!
//! Routing browser traffic through this proxy closes the DNS-rebinding TOCTOU
//! window: the proxy resolves each target hostname once, validates every
//! returned IP against [`moltis_common::ssrf`] (unless explicitly permitted by
//! `allowed_domains`), and opens the upstream TCP connection directly to the
//! validated [`SocketAddr`].

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use {
    tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        task::JoinSet,
    },
    tracing::{debug, warn},
    url::Url,
};

use crate::error::Error;

const MAX_PROXY_HEADER_BYTES: usize = 64 * 1024;
/// Delay before racing the next validated IP address (Happy-Eyeballs style)
/// so a silently blackholed first address (e.g. broken IPv6) cannot stall
/// connection to a working fallback address.
const CONNECT_STAGGER_DELAY: Duration = Duration::from_millis(250);
/// Per-address TCP connect timeout so hung addresses cannot stall the browser.
const CONNECT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(5);

/// Embedded localhost HTTP/CONNECT proxy that validates every browser
/// connection target and connects only to pre-validated resolved IP addresses.
pub struct BrowserSsrfProxy {
    addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl BrowserSsrfProxy {
    /// Bind an ephemeral localhost listener and spawn the proxy accept loop.
    #[tracing::instrument(level = "debug", skip(allowed_domains))]
    pub async fn start(allowed_domains: Vec<String>) -> Result<Self, Error> {
        Self::start_on_bind("127.0.0.1:0", allowed_domains, false).await
    }

    /// Bind an ephemeral container-reachable listener (`0.0.0.0:0`) that only
    /// accepts connections from loopback or private/container-bridge peers.
    #[tracing::instrument(level = "debug", skip(allowed_domains))]
    pub async fn start_for_containers(allowed_domains: Vec<String>) -> Result<Self, Error> {
        Self::start_on_bind("0.0.0.0:0", allowed_domains, true).await
    }

    #[tracing::instrument(level = "debug", skip(allowed_domains))]
    async fn start_on_bind(
        bind_addr: &str,
        allowed_domains: Vec<String>,
        restrict_to_local_peers: bool,
    ) -> Result<Self, Error> {
        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|e| Error::LaunchFailed(format!("failed to bind browser SSRF proxy: {e}")))?;
        let addr = listener.local_addr().map_err(|e| {
            Error::LaunchFailed(format!("failed to read browser SSRF proxy address: {e}"))
        })?;

        let task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, peer)) => {
                        if restrict_to_local_peers && !is_local_or_private_peer(peer.ip()) {
                            warn!(
                                peer = %peer,
                                "rejecting non-local peer on container browser SSRF proxy"
                            );
                            continue;
                        }
                        let domains = allowed_domains.clone();
                        tokio::spawn(async move {
                            if let Err(e) = handle_proxy_client(stream, &domains).await {
                                debug!(error = %e, "browser SSRF proxy connection closed");
                            }
                        });
                    },
                    Err(e) => {
                        debug!(error = %e, "browser SSRF proxy accept error");
                        break;
                    },
                }
            }
        });

        Ok(Self { addr, task })
    }

    /// Proxy URL suitable for Chromium `--proxy-server` and `HTTP_PROXY` /
    /// `HTTPS_PROXY` env vars (e.g. `http://127.0.0.1:54321`).
    #[must_use]
    pub fn proxy_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Ephemeral listening port of the proxy.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    #[cfg(test)]
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

/// Return true when `ip` is loopback, private, link-local, CGNAT, or IPv6 ULA
/// (i.e. reachable from a local host or container bridge, never the public
/// internet).
#[must_use]
pub(crate) fn is_local_or_private_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
        },
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_local_or_private_peer(IpAddr::V4(mapped));
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback() || (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
        },
    }
}

/// Build the proxy URL that a containerized browser uses to reach the host
/// SSRF proxy for the given container runtime backend.
#[must_use]
pub(crate) fn container_proxy_url(
    backend: crate::container::ContainerBackend,
    port: u16,
) -> String {
    let host = match backend {
        crate::container::ContainerBackend::Docker => "host.docker.internal",
        crate::container::ContainerBackend::Podman => "host.containers.internal",
        #[cfg(target_os = "macos")]
        crate::container::ContainerBackend::AppleContainer => "192.168.64.1",
    };
    format!("http://{host}:{port}")
}

impl Drop for BrowserSsrfProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tracing::instrument(level = "debug", skip(client, allowed_domains))]
async fn handle_proxy_client(
    mut client: TcpStream,
    allowed_domains: &[String],
) -> Result<(), String> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = client
            .read(&mut chunk)
            .await
            .map_err(|e| format!("read client request failed: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > MAX_PROXY_HEADER_BYTES {
            write_error_response(
                &mut client,
                "431 Request Header Fields Too Large",
                "headers too large",
            )
            .await;
            return Ok(());
        }
    };

    let header_bytes = &buf[..header_end];
    let trailing_body = &buf[header_end + 4..];
    let header_text = match std::str::from_utf8(header_bytes) {
        Ok(text) => text,
        Err(_) => {
            write_error_response(&mut client, "400 Bad Request", "non-utf8 headers").await;
            return Ok(());
        },
    };

    let mut lines = header_text.split("\r\n");
    let Some(request_line) = lines.next() else {
        write_error_response(&mut client, "400 Bad Request", "empty request").await;
        return Ok(());
    };
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        write_error_response(&mut client, "400 Bad Request", "malformed request line").await;
        return Ok(());
    };

    if method.eq_ignore_ascii_case("CONNECT") {
        handle_connect(&mut client, target, allowed_domains).await
    } else {
        let header_lines: Vec<&str> = lines.collect();
        handle_http_forward(
            &mut client,
            method,
            target,
            version,
            &header_lines,
            trailing_body,
            allowed_domains,
        )
        .await
    }
}

#[tracing::instrument(level = "debug", skip(client, allowed_domains))]
async fn handle_connect(
    client: &mut TcpStream,
    target: &str,
    allowed_domains: &[String],
) -> Result<(), String> {
    let Some((host, port)) = parse_authority(target, 443) else {
        write_error_response(client, "400 Bad Request", "invalid CONNECT target").await;
        return Ok(());
    };

    let addrs = match resolve_and_validate_host(&host, port, "https", allowed_domains).await {
        Ok(addrs) => addrs,
        Err(msg) => {
            warn!(host = %host, port, error = %msg, "browser SSRF proxy blocked CONNECT");
            write_error_response(client, "403 Forbidden", &msg).await;
            return Ok(());
        },
    };

    let mut upstream = match connect_validated_addrs(&addrs).await {
        Ok(stream) => stream,
        Err(msg) => {
            write_error_response(client, "502 Bad Gateway", &msg).await;
            return Ok(());
        },
    };

    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .map_err(|e| format!("write CONNECT 200 failed: {e}"))?;

    let _ = tokio::io::copy_bidirectional(client, &mut upstream).await;
    Ok(())
}

#[tracing::instrument(
    level = "debug",
    skip(client, target, header_lines, trailing_body, allowed_domains)
)]
async fn handle_http_forward(
    client: &mut TcpStream,
    method: &str,
    target: &str,
    version: &str,
    header_lines: &[&str],
    trailing_body: &[u8],
    allowed_domains: &[String],
) -> Result<(), String> {
    let parsed_url = if target.starts_with("http://") || target.starts_with("https://") {
        match Url::parse(target) {
            Ok(url) => url,
            Err(_) => {
                write_error_response(client, "400 Bad Request", "invalid target URL").await;
                return Ok(());
            },
        }
    } else {
        // Origin-form request: reconstruct URL from Host header.
        let host_header = header_lines.iter().find_map(|line| {
            let (name, val) = line.split_once(':')?;
            name.trim().eq_ignore_ascii_case("host").then(|| val.trim())
        });
        let Some(host_val) = host_header else {
            write_error_response(client, "400 Bad Request", "missing Host header").await;
            return Ok(());
        };
        let path = if target.starts_with('/') {
            target.to_string()
        } else {
            format!("/{target}")
        };
        match Url::parse(&format!("http://{host_val}{path}")) {
            Ok(url) => url,
            Err(_) => {
                write_error_response(client, "400 Bad Request", "invalid Host/path").await;
                return Ok(());
            },
        }
    };

    if parsed_url.scheme() != "http" {
        write_error_response(client, "403 Forbidden", "unsupported proxy scheme").await;
        return Ok(());
    }

    let Some(host) = parsed_url.host_str() else {
        write_error_response(client, "400 Bad Request", "missing host").await;
        return Ok(());
    };
    let host_unbracketed = host.trim_start_matches('[').trim_end_matches(']');
    let port = parsed_url.port_or_known_default().unwrap_or(80);

    let addrs = match resolve_and_validate_host(host_unbracketed, port, "http", allowed_domains)
        .await
    {
        Ok(addrs) => addrs,
        Err(msg) => {
            warn!(host = %host_unbracketed, port, error = %msg, "browser SSRF proxy blocked HTTP request");
            write_error_response(client, "403 Forbidden", &msg).await;
            return Ok(());
        },
    };

    let mut upstream = match connect_validated_addrs(&addrs).await {
        Ok(stream) => stream,
        Err(msg) => {
            write_error_response(client, "502 Bad Gateway", &msg).await;
            return Ok(());
        },
    };

    let origin_path = match parsed_url.query() {
        Some(query) => format!("{}?{query}", parsed_url.path()),
        None => parsed_url.path().to_string(),
    };
    let mut forwarded = Vec::with_capacity(512 + trailing_body.len());
    forwarded.extend_from_slice(format!("{method} {origin_path} {version}\r\n").as_bytes());
    let mut has_host = false;
    for line in header_lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, _)) = line.split_once(':') {
            let trimmed = name.trim();
            if trimmed.eq_ignore_ascii_case("proxy-connection")
                || trimmed.eq_ignore_ascii_case("connection")
            {
                continue;
            }
            if trimmed.eq_ignore_ascii_case("host") {
                has_host = true;
            }
        }
        forwarded.extend_from_slice(line.as_bytes());
        forwarded.extend_from_slice(b"\r\n");
    }
    if !has_host {
        let host_val = match parsed_url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_string(),
        };
        forwarded.extend_from_slice(format!("Host: {host_val}\r\n").as_bytes());
    }
    forwarded.extend_from_slice(b"Connection: close\r\n\r\n");
    forwarded.extend_from_slice(trailing_body);

    upstream
        .write_all(&forwarded)
        .await
        .map_err(|e| format!("write upstream request failed: {e}"))?;

    let _ = tokio::io::copy_bidirectional(client, &mut upstream).await;
    Ok(())
}

/// Resolve `host:port` once and validate every resolved IP against the SSRF
/// policy, returning the exact [`SocketAddr`] list to dial so DNS cannot rebind
/// between validation and `TcpStream::connect`.
#[tracing::instrument(level = "debug", skip(allowed_domains))]
pub(crate) async fn resolve_and_validate_host(
    host: &str,
    port: u16,
    scheme: &str,
    allowed_domains: &[String],
) -> Result<Vec<SocketAddr>, String> {
    let url_host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let synthetic_url = format!("{scheme}://{url_host}:{port}/");
    let parsed = Url::parse(&synthetic_url).map_err(|e| format!("invalid target host: {e}"))?;

    // If explicitly listed in `allowed_domains`, resolve and permit the target
    // (enables opt-in browsing of localhost or configured internal hosts).
    if !allowed_domains.is_empty()
        && crate::types::is_domain_allowed(&synthetic_url, allowed_domains)
    {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| format!("DNS resolution failed for {host}: {e}"))?
            .collect();
        if addrs.is_empty() {
            return Err(format!("DNS resolution returned no addresses for {host}"));
        }
        return Ok(addrs);
    }

    // Otherwise enforce default-deny SSRF protection: reject internal hostnames
    // and resolve/validate every IP via `moltis_common::ssrf::ssrf_check_resolve`.
    if crate::types::is_blocked_internal_host(host) {
        return Err(format!("SSRF blocked: host '{host}' is blocked by default"));
    }
    moltis_common::ssrf::ssrf_check_resolve(&parsed, &[])
        .await
        .map_err(|e| e.to_string())
}

#[tracing::instrument(level = "debug", skip(addrs))]
async fn connect_validated_addrs(addrs: &[SocketAddr]) -> Result<TcpStream, String> {
    connect_validated_addrs_with_timeouts(addrs, CONNECT_STAGGER_DELAY, CONNECT_ATTEMPT_TIMEOUT)
        .await
}

#[tracing::instrument(level = "debug", skip(addrs))]
async fn connect_validated_addrs_with_timeouts(
    addrs: &[SocketAddr],
    stagger: Duration,
    attempt_timeout: Duration,
) -> Result<TcpStream, String> {
    if addrs.is_empty() {
        return Err("no resolved addresses to connect".to_string());
    }

    let mut remaining = addrs.iter().copied();
    let mut in_flight: JoinSet<Result<TcpStream, String>> = JoinSet::new();
    let mut last_err: Option<String> = None;

    let spawn_attempt = |set: &mut JoinSet<Result<TcpStream, String>>, addr: SocketAddr| {
        set.spawn(async move {
            match tokio::time::timeout(attempt_timeout, TcpStream::connect(addr)).await {
                Ok(Ok(stream)) => Ok(stream),
                Ok(Err(e)) => Err(format!("connect {addr} failed: {e}")),
                Err(_) => Err(format!(
                    "connect {addr} timed out after {}ms",
                    attempt_timeout.as_millis()
                )),
            }
        });
    };

    if let Some(first) = remaining.next() {
        spawn_attempt(&mut in_flight, first);
    }

    while !in_flight.is_empty() {
        if let Some(next_addr) = remaining.next() {
            match tokio::time::timeout(stagger, in_flight.join_next()).await {
                Ok(Some(Ok(Ok(stream)))) => {
                    in_flight.abort_all();
                    return Ok(stream);
                },
                Ok(Some(Ok(Err(err)))) => {
                    last_err = Some(err);
                    // Previous address failed fast; start the next one immediately.
                    spawn_attempt(&mut in_flight, next_addr);
                },
                Ok(Some(Err(join_err))) => {
                    last_err = Some(format!("connect task failed: {join_err}"));
                    spawn_attempt(&mut in_flight, next_addr);
                },
                Ok(None) => {
                    spawn_attempt(&mut in_flight, next_addr);
                },
                Err(_) => {
                    // Stagger delay elapsed without a winner; race the next address.
                    spawn_attempt(&mut in_flight, next_addr);
                },
            }
        } else if let Some(joined) = in_flight.join_next().await {
            match joined {
                Ok(Ok(stream)) => {
                    in_flight.abort_all();
                    return Ok(stream);
                },
                Ok(Err(err)) => last_err = Some(err),
                Err(join_err) => last_err = Some(format!("connect task failed: {join_err}")),
            }
        }
    }

    Err(last_err.unwrap_or_else(|| "failed to connect upstream".to_string()))
}

fn parse_authority(target: &str, default_port: u16) -> Option<(String, u16)> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (ipv6, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse::<u16>().ok()?,
            None if after.is_empty() => default_port,
            None => return None,
        };
        return Some((ipv6.to_string(), port));
    }
    match trimmed.rsplit_once(':') {
        Some((host, port_str)) if !host.contains(':') => {
            let port = port_str.parse::<u16>().ok()?;
            Some((host.to_string(), port))
        },
        _ => Some((trimmed.to_string(), default_port)),
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

#[tracing::instrument(level = "debug", skip(client, body))]
async fn write_error_response(client: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = client.write_all(resp.as_bytes()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn send_raw_proxy_request(proxy_addr: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(proxy_addr)
            .await
            .unwrap_or_else(|e| panic!("connect proxy: {e}"));
        stream
            .write_all(request.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("write proxy request: {e}"));
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response).await;
        String::from_utf8_lossy(&response).into_owned()
    }

    #[tokio::test]
    async fn proxy_blocks_private_http_and_connect_by_default() {
        let proxy = BrowserSsrfProxy::start(Vec::new())
            .await
            .unwrap_or_else(|e| panic!("start proxy: {e}"));

        // Plain HTTP to loopback / metadata / NAT64 must return 403.
        for target in [
            "http://127.0.0.1:18080/probe",
            "http://169.254.169.254/latest/meta-data/",
            "http://[64:ff9b::a9fe:a9fe]/",
            "http://[::1]:8080/",
            "http://localhost:8080/",
        ] {
            let req = format!("GET {target} HTTP/1.1\r\nHost: target\r\n\r\n");
            let resp = send_raw_proxy_request(proxy.addr(), &req).await;
            assert!(
                resp.starts_with("HTTP/1.1 403 Forbidden"),
                "expected 403 for {target}, got: {resp}"
            );
        }

        // HTTPS/WebSocket CONNECT to loopback / private / metadata / NAT64 must return 403.
        for authority in [
            "127.0.0.1:443",
            "192.168.1.10:9090",
            "169.254.169.254:443",
            "[64:ff9b::a9fe:a9fe]:443",
            "[::1]:443",
            "localhost:443",
            "metadata.google.internal:443",
        ] {
            let req = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
            let resp = send_raw_proxy_request(proxy.addr(), &req).await;
            assert!(
                resp.starts_with("HTTP/1.1 403 Forbidden"),
                "expected 403 for CONNECT {authority}, got: {resp}"
            );
        }
    }

    #[tokio::test]
    async fn proxy_forwards_http_and_connect_when_explicitly_allowlisted() {
        // Spin up a local echo server on 127.0.0.1.
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("bind test server: {e}"));
        let server_addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("local addr: {e}"));

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let body = "proxy-ok";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let proxy = BrowserSsrfProxy::start(vec!["127.0.0.1".to_string()])
            .await
            .unwrap_or_else(|e| panic!("start proxy: {e}"));

        // 1. Plain HTTP forward to allowlisted 127.0.0.1 succeeds.
        let http_req = format!(
            "GET http://127.0.0.1:{}/hello HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            server_addr.port(),
            server_addr.port()
        );
        let http_resp = send_raw_proxy_request(proxy.addr(), &http_req).await;
        assert!(
            http_resp.contains("HTTP/1.1 200 OK") && http_resp.ends_with("proxy-ok"),
            "expected proxied HTTP 200 response, got: {http_resp}"
        );

        // 2. CONNECT tunnel to allowlisted 127.0.0.1 succeeds and relays traffic.
        let mut client = TcpStream::connect(proxy.addr())
            .await
            .unwrap_or_else(|e| panic!("connect proxy: {e}"));
        let connect_req = format!(
            "CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            server_addr.port(),
            server_addr.port()
        );
        client
            .write_all(connect_req.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("write connect: {e}"));
        let mut hdr = [0u8; 64];
        let n = client
            .read(&mut hdr)
            .await
            .unwrap_or_else(|e| panic!("read connect ack: {e}"));
        assert!(
            String::from_utf8_lossy(&hdr[..n]).starts_with("HTTP/1.1 200"),
            "expected CONNECT 200"
        );
        client
            .write_all(b"GET /tunneled HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap_or_else(|e| panic!("write tunneled request: {e}"));
        let mut tunnel_resp = Vec::new();
        let _ = client.read_to_end(&mut tunnel_resp).await;
        assert!(
            String::from_utf8_lossy(&tunnel_resp).ends_with("proxy-ok"),
            "expected tunneled response"
        );

        // 3. Non-allowlisted metadata IP is still blocked!
        let blocked_req = "GET http://169.254.169.254/latest/meta-data/ HTTP/1.1\r\nHost: 169.254.169.254\r\n\r\n";
        let blocked_resp = send_raw_proxy_request(proxy.addr(), blocked_req).await;
        assert!(
            blocked_resp.starts_with("HTTP/1.1 403 Forbidden"),
            "non-allowlisted metadata IP must still be blocked: {blocked_resp}"
        );

        let _ = server.await;
    }

    #[tokio::test]
    async fn connect_validated_addrs_fails_over_quickly_to_working_address() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("bind listener: {e}"));
        let working_addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("local addr: {e}"));

        // Pick an ephemeral port that is closed so the first attempt fails.
        let closed_port = {
            let tmp = TcpListener::bind("127.0.0.1:0")
                .await
                .unwrap_or_else(|e| panic!("bind tmp: {e}"));
            tmp.local_addr()
                .unwrap_or_else(|e| panic!("tmp addr: {e}"))
                .port()
        };
        let dead_addr: SocketAddr = ([127, 0, 0, 1], closed_port).into();

        let accept_task = tokio::spawn(async move {
            let _ = listener.accept().await;
        });

        let stream = connect_validated_addrs_with_timeouts(
            &[dead_addr, working_addr],
            Duration::from_millis(50),
            Duration::from_secs(2),
        )
        .await
        .unwrap_or_else(|e| panic!("expected failover to working addr: {e}"));
        assert_eq!(
            stream
                .peer_addr()
                .unwrap_or_else(|e| panic!("peer addr: {e}")),
            working_addr
        );
        let _ = accept_task.await;
    }

    #[test]
    fn local_or_private_peer_allows_local_and_rejects_public_ips() {
        for allowed in [
            "127.0.0.1",
            "10.0.0.5",
            "172.17.0.2",
            "192.168.64.2",
            "169.254.1.2",
            "100.64.0.2",
            "::1",
            "fd00::2",
            "fe80::1",
            "::ffff:172.17.0.2",
        ] {
            let ip: IpAddr = allowed.parse().unwrap_or_else(|e| panic!("{allowed}: {e}"));
            assert!(is_local_or_private_peer(ip), "{allowed} should be allowed");
        }
        for rejected in ["8.8.8.8", "1.1.1.1", "203.0.113.10", "2606:4700:4700::1111"] {
            let ip: IpAddr = rejected
                .parse()
                .unwrap_or_else(|e| panic!("{rejected}: {e}"));
            assert!(
                !is_local_or_private_peer(ip),
                "{rejected} must be rejected as public peer"
            );
        }
    }

    #[test]
    fn container_proxy_url_matches_backend_host_gateway() {
        assert_eq!(
            container_proxy_url(crate::container::ContainerBackend::Docker, 45678),
            "http://host.docker.internal:45678"
        );
        assert_eq!(
            container_proxy_url(crate::container::ContainerBackend::Podman, 45678),
            "http://host.containers.internal:45678"
        );
    }
}

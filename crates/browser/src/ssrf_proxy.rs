//! Localhost/container HTTP/CONNECT proxy enforcing SSRF validation and DNS
//! pinning for browser processes.
//!
//! Routing browser traffic through this proxy closes the DNS-rebinding TOCTOU
//! window: the proxy resolves each target hostname once, validates every
//! returned IP against [`moltis_common::ssrf`] (unless explicitly permitted by
//! `allowed_domains`), and opens the upstream TCP connection directly to the
//! validated [`SocketAddr`].

use std::{
    collections::HashMap,
    fmt,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use {
    base64::{Engine as _, engine::general_purpose::STANDARD as BASE64},
    rand::Rng,
    secrecy::{ExposeSecret, Secret},
    tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        sync::Semaphore,
        task::JoinSet,
    },
    tracing::{debug, warn},
    url::Url,
};

use crate::error::Error;

const MAX_PROXY_HEADER_BYTES: usize = 64 * 1024;
/// Maximum number of concurrent proxy client connections per listener to
/// prevent file-descriptor or memory exhaustion from stalled peers.
const MAX_CONCURRENT_PROXY_CONNECTIONS: usize = 256;
/// Maximum concurrent connections allowed from any single peer IP on a
/// container-reachable listener so one unauthenticated neighbor cannot exhaust
/// the shared connection pool and starve browser containers.
const MAX_CONNECTIONS_PER_PEER: usize = 64;
/// Maximum duration a localhost client has to send its HTTP/CONNECT request
/// header block before the proxy closes the connection.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Tighter header-read deadline for authenticated container listeners so
/// unauthenticated stalled peers cannot hold connection slots open.
const PRE_AUTH_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(2);
/// HTTP Basic auth realm advertised by authenticated container SSRF proxies.
pub(crate) const PROXY_AUTH_REALM: &str = "moltis-ssrf-proxy";
const PROXY_AUTH_USERNAME: &str = "moltis";
/// Delay before racing the next validated IP address (Happy-Eyeballs style)
/// so a silently blackholed first address (e.g. broken IPv6) cannot stall
/// connection to a working fallback address.
const CONNECT_STAGGER_DELAY: Duration = Duration::from_millis(250);
/// Per-address TCP connect timeout so hung addresses cannot stall the browser.
const CONNECT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(5);

/// Per-instance proxy authentication credentials used by container-reachable
/// SSRF proxies so unauthorized LAN/private-network peers cannot use the proxy.
#[derive(Clone)]
pub(crate) struct ProxyCredentials {
    username: String,
    password: Arc<Secret<String>>,
    expected_auth_header: Arc<Secret<String>>,
}

impl fmt::Debug for ProxyCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxyCredentials")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

impl ProxyCredentials {
    fn generate() -> Self {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        let password = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let raw_pair = format!("{PROXY_AUTH_USERNAME}:{password}");
        let encoded = BASE64.encode(raw_pair.as_bytes());
        let expected_auth_header = format!("Basic {encoded}");
        Self {
            username: PROXY_AUTH_USERNAME.to_string(),
            password: Arc::new(Secret::new(password)),
            expected_auth_header: Arc::new(Secret::new(expected_auth_header)),
        }
    }

    #[must_use]
    pub(crate) fn username(&self) -> &str {
        &self.username
    }

    #[must_use]
    pub(crate) fn password_exposed(&self) -> &str {
        self.password.expose_secret()
    }

    #[must_use]
    fn matches_header(&self, header_value: &str) -> bool {
        constant_time_eq(
            self.expected_auth_header.expose_secret().as_bytes(),
            header_value.trim().as_bytes(),
        )
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Embedded localhost/container HTTP/CONNECT proxy that validates every browser
/// connection target and connects only to pre-validated resolved IP addresses.
pub struct BrowserSsrfProxy {
    addr: SocketAddr,
    credentials: Option<ProxyCredentials>,
    task: tokio::task::JoinHandle<()>,
}

impl BrowserSsrfProxy {
    /// Bind an ephemeral localhost listener and spawn the proxy accept loop.
    #[tracing::instrument(level = "debug", skip(allowed_domains))]
    pub async fn start(allowed_domains: Vec<String>) -> Result<Self, Error> {
        Self::start_on_bind("127.0.0.1:0", allowed_domains, false, None).await
    }

    /// Bind an ephemeral container-reachable listener (`0.0.0.0:0`) that only
    /// accepts connections from loopback or private/container-bridge peers and
    /// requires per-instance HTTP Basic `Proxy-Authorization` so other LAN
    /// hosts cannot use the proxy to reach localhost or internal targets.
    #[tracing::instrument(level = "debug", skip(allowed_domains))]
    pub async fn start_for_containers(allowed_domains: Vec<String>) -> Result<Self, Error> {
        let credentials = ProxyCredentials::generate();
        Self::start_on_bind("0.0.0.0:0", allowed_domains, true, Some(credentials)).await
    }

    #[tracing::instrument(level = "debug", skip(allowed_domains, credentials))]
    async fn start_on_bind(
        bind_addr: &str,
        allowed_domains: Vec<String>,
        restrict_to_local_peers: bool,
        credentials: Option<ProxyCredentials>,
    ) -> Result<Self, Error> {
        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|e| Error::LaunchFailed(format!("failed to bind browser SSRF proxy: {e}")))?;
        let addr = listener.local_addr().map_err(|e| {
            Error::LaunchFailed(format!("failed to read browser SSRF proxy address: {e}"))
        })?;

        let auth_for_loop = credentials.clone();
        let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_PROXY_CONNECTIONS));
        let peer_counts = Arc::new(Mutex::new(HashMap::<IpAddr, usize>::new()));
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
                        let peer_guard = if restrict_to_local_peers {
                            let Some(guard) = try_acquire_peer_slot(
                                &peer_counts,
                                peer.ip(),
                                MAX_CONNECTIONS_PER_PEER,
                            ) else {
                                warn!(
                                    peer = %peer,
                                    max_per_peer = MAX_CONNECTIONS_PER_PEER,
                                    "browser SSRF proxy per-peer connection limit reached, dropping peer"
                                );
                                continue;
                            };
                            Some(guard)
                        } else {
                            None
                        };
                        let Ok(permit) = conn_limit.clone().try_acquire_owned() else {
                            warn!(
                                peer = %peer,
                                max_connections = MAX_CONCURRENT_PROXY_CONNECTIONS,
                                "browser SSRF proxy connection limit reached, dropping peer"
                            );
                            continue;
                        };
                        let domains = allowed_domains.clone();
                        let auth = auth_for_loop.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let _peer_guard = peer_guard;
                            if let Err(e) =
                                handle_proxy_client(stream, &domains, auth.as_ref()).await
                            {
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

        Ok(Self {
            addr,
            credentials,
            task,
        })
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

    /// Per-instance proxy authentication credentials (set for container proxies).
    #[must_use]
    pub(crate) fn credentials(&self) -> Option<ProxyCredentials> {
        self.credentials.clone()
    }

    #[cfg(test)]
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

/// RAII guard that decrements the per-peer active connection counter on drop.
struct PeerConnGuard {
    peer_ip: IpAddr,
    counts: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl Drop for PeerConnGuard {
    fn drop(&mut self) {
        let mut counts = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(active) = counts.get_mut(&self.peer_ip) {
            *active = active.saturating_sub(1);
            if *active == 0 {
                counts.remove(&self.peer_ip);
            }
        }
    }
}

fn try_acquire_peer_slot(
    counts: &Arc<Mutex<HashMap<IpAddr, usize>>>,
    peer_ip: IpAddr,
    max_per_peer: usize,
) -> Option<PeerConnGuard> {
    let mut map = counts
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let active = map.entry(peer_ip).or_insert(0);
    if *active >= max_per_peer {
        return None;
    }
    *active += 1;
    Some(PeerConnGuard {
        peer_ip,
        counts: Arc::clone(counts),
    })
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

/// Resolved proxy URL and extra container runtime arguments needed for a
/// containerized browser to reach the Moltis SSRF proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerProxyEndpoint {
    pub proxy_url: String,
    pub extra_run_args: Vec<String>,
}

/// Build the proxy URL that a containerized browser uses to reach the host
/// SSRF proxy when Moltis runs directly on the host (or with host networking).
#[must_use]
pub(crate) fn host_container_proxy_endpoint(
    backend: crate::container::ContainerBackend,
    port: u16,
) -> ContainerProxyEndpoint {
    match backend {
        crate::container::ContainerBackend::Docker => ContainerProxyEndpoint {
            proxy_url: format!("http://host.docker.internal:{port}"),
            extra_run_args: vec!["--add-host=host.docker.internal:host-gateway".to_string()],
        },
        crate::container::ContainerBackend::Podman => ContainerProxyEndpoint {
            proxy_url: format!("http://host.containers.internal:{port}"),
            extra_run_args: Vec::new(),
        },
        #[cfg(target_os = "macos")]
        crate::container::ContainerBackend::AppleContainer => ContainerProxyEndpoint {
            proxy_url: format!("http://192.168.64.1:{port}"),
            extra_run_args: Vec::new(),
        },
    }
}

/// Resolve how a newly launched browser container can reach the Moltis SSRF
/// proxy.
///
/// - When Moltis runs directly on the host, the container connects via the
///   runtime's host gateway (`host.docker.internal`, `host.containers.internal`,
///   or `192.168.64.1`).
/// - When Moltis itself runs inside a container (launching sibling browser
///   containers via the Docker/Podman socket), `host.docker.internal` points to
///   the Docker host rather than the Moltis container. We inspect our own
///   container's network configuration:
///   - If `NetworkMode == "host"`, the proxy listens in the host namespace so
///     the host gateway endpoint reaches it directly.
///   - If Moltis is attached to a bridge or user-defined network with a
///     non-loopback IP, we attach the sibling browser container to the same
///     network (`--network <net>`) and point `--proxy-server` at Moltis's
///     container IP.
///   - Otherwise (e.g. remote daemon where no shared network can be resolved),
///     fail closed with [`Error::LaunchFailed`] so a sandboxed browser container
///     never starts without its DNS-pinning SSRF proxy.
pub(crate) fn resolve_container_proxy_endpoint(
    backend: crate::container::ContainerBackend,
    port: u16,
    in_container: bool,
) -> Result<ContainerProxyEndpoint, Error> {
    if !in_container {
        return Ok(host_container_proxy_endpoint(backend, port));
    }

    let self_id = discover_self_container_id().ok_or_else(|| {
        Error::LaunchFailed(
            "cannot launch sandboxed browser container: failed to determine Moltis container ID \
             for SSRF proxy routing (run Moltis on the host, with --network=host, or on a shared \
             Docker/Podman network inspectable by the container daemon)"
                .to_string(),
        )
    })?;
    let output = std::process::Command::new(backend.cli())
        .args([
            "inspect",
            "--format",
            "{{.HostConfig.NetworkMode}}|{{range $k,$v := .NetworkSettings.Networks}}{{$k}}={{$v.IPAddress}};{{end}}",
            &self_id,
        ])
        .output()
        .map_err(|e| {
            Error::LaunchFailed(format!(
                "cannot launch sandboxed browser container: failed to inspect Moltis container \
                 network via `{}` for SSRF proxy routing: {e}",
                backend.cli()
            ))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error::LaunchFailed(format!(
            "cannot launch sandboxed browser container: `{} inspect {self_id}` failed while \
             resolving a reachable SSRF proxy network ({}); run Moltis on the host, with \
             --network=host, or on a shared network inspectable by the container daemon",
            backend.cli(),
            stderr.trim()
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    resolve_endpoint_from_inspect_output(backend, port, &self_id, &stdout)
}

fn resolve_endpoint_from_inspect_output(
    backend: crate::container::ContainerBackend,
    port: u16,
    self_id: &str,
    inspect_output: &str,
) -> Result<ContainerProxyEndpoint, Error> {
    match parse_self_container_network(inspect_output) {
        Some(SelfContainerNetwork::Host) => Ok(host_container_proxy_endpoint(backend, port)),
        Some(SelfContainerNetwork::Attached { network, ip }) => {
            let formatted_ip = match ip {
                IpAddr::V6(v6) => format!("[{v6}]"),
                IpAddr::V4(v4) => v4.to_string(),
            };
            Ok(ContainerProxyEndpoint {
                proxy_url: format!("http://{formatted_ip}:{port}"),
                extra_run_args: vec!["--network".to_string(), network],
            })
        },
        None => Err(Error::LaunchFailed(format!(
            "cannot launch sandboxed browser container: could not resolve a shared container \
             network/IP for Moltis container '{self_id}' to reach the SSRF proxy (refusing to \
             launch browser without SSRF proxy protection)"
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SelfContainerNetwork {
    Host,
    Attached { network: String, ip: IpAddr },
}

fn parse_self_container_network(inspect_output: &str) -> Option<SelfContainerNetwork> {
    let trimmed = inspect_output.trim();
    let (mode, networks_raw) = trimmed.split_once('|')?;
    if mode.trim().eq_ignore_ascii_case("host") {
        return Some(SelfContainerNetwork::Host);
    }
    for entry in networks_raw.split(';') {
        let Some((name, ip_str)) = entry.split_once('=') else {
            continue;
        };
        let net_name = name.trim();
        let ip_str = ip_str.trim();
        if net_name.is_empty() || ip_str.is_empty() {
            continue;
        }
        if let Ok(ip) = ip_str.parse::<IpAddr>()
            && !ip.is_loopback()
            && !ip.is_unspecified()
        {
            return Some(SelfContainerNetwork::Attached {
                network: net_name.to_string(),
                ip,
            });
        }
    }
    None
}

fn discover_self_container_id() -> Option<String> {
    if let Ok(mountinfo) = std::fs::read_to_string("/proc/self/mountinfo")
        && let Some(id) = parse_container_id_from_mountinfo(&mountinfo)
    {
        return Some(id);
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_container_id_from_mountinfo(mountinfo: &str) -> Option<String> {
    for line in mountinfo.lines() {
        for marker in ["/containers/", "/docker/containers/"] {
            if let Some(idx) = line.find(marker) {
                let rest = &line[idx + marker.len()..];
                if let Some((candidate, after)) = rest.split_once('/')
                    && (after.starts_with("hostname")
                        || after.starts_with("hosts")
                        || after.starts_with("resolv.conf"))
                    && candidate.len() >= 12
                    && candidate.chars().all(|c| c.is_ascii_hexdigit())
                {
                    return Some(candidate.to_string());
                }
            }
        }
    }
    None
}

impl Drop for BrowserSsrfProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tracing::instrument(level = "debug", skip(client, allowed_domains, required_auth))]
async fn handle_proxy_client(
    mut client: TcpStream,
    allowed_domains: &[String],
    required_auth: Option<&ProxyCredentials>,
) -> Result<(), String> {
    let header_timeout = if required_auth.is_some() {
        PRE_AUTH_HEADER_READ_TIMEOUT
    } else {
        HEADER_READ_TIMEOUT
    };
    let (buf, header_end) = match read_proxy_headers_with_timeout(&mut client, header_timeout)
        .await?
    {
        HeaderReadOutcome::Complete(buf, header_end) => (buf, header_end),
        HeaderReadOutcome::Closed => return Ok(()),
        HeaderReadOutcome::TooLarge => {
            write_error_response(
                &mut client,
                "431 Request Header Fields Too Large",
                "headers too large",
            )
            .await;
            return Ok(());
        },
        HeaderReadOutcome::TimedOut => {
            write_error_response(&mut client, "408 Request Timeout", "header read timed out").await;
            return Ok(());
        },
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

    let header_lines: Vec<&str> = lines.collect();
    if let Some(creds) = required_auth {
        let provided = header_lines.iter().find_map(|line| {
            let (name, val) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("proxy-authorization")
                .then(|| val.trim())
        });
        if !provided.is_some_and(|val| creds.matches_header(val)) {
            write_proxy_auth_required(&mut client).await;
            return Ok(());
        }
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        handle_connect(&mut client, target, allowed_domains).await
    } else {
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
                || trimmed.eq_ignore_ascii_case("proxy-authorization")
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

enum HeaderReadOutcome {
    Complete(Vec<u8>, usize),
    Closed,
    TooLarge,
    TimedOut,
}

#[tracing::instrument(level = "debug", skip(client))]
async fn read_proxy_headers_with_timeout(
    client: &mut TcpStream,
    timeout: Duration,
) -> Result<HeaderReadOutcome, String> {
    let read_fut = async {
        let mut buf = Vec::with_capacity(4096);
        let mut chunk = [0u8; 4096];
        loop {
            let n = client
                .read(&mut chunk)
                .await
                .map_err(|e| format!("read client request failed: {e}"))?;
            if n == 0 {
                return Ok(HeaderReadOutcome::Closed);
            }
            // Start scanning at most 3 bytes before the newly appended chunk so
            // trickled single-byte writes stay O(n) rather than O(n^2).
            let search_from = buf.len().saturating_sub(3);
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = find_header_end_from(&buf, search_from) {
                return Ok(HeaderReadOutcome::Complete(buf, pos));
            }
            if buf.len() > MAX_PROXY_HEADER_BYTES {
                return Ok(HeaderReadOutcome::TooLarge);
            }
        }
    };

    match tokio::time::timeout(timeout, read_fut).await {
        Ok(result) => result,
        Err(_) => Ok(HeaderReadOutcome::TimedOut),
    }
}

fn find_header_end_from(buf: &[u8], start: usize) -> Option<usize> {
    buf.get(start..)?
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|rel| start + rel)
}

#[tracing::instrument(level = "debug", skip(client, body))]
async fn write_error_response(client: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = client.write_all(resp.as_bytes()).await;
}

#[tracing::instrument(level = "debug", skip(client))]
async fn write_proxy_auth_required(client: &mut TcpStream) {
    let body = "proxy authentication required";
    let resp = format!(
        "HTTP/1.1 407 Proxy Authentication Required\r\n\
         Proxy-Authenticate: Basic realm=\"{PROXY_AUTH_REALM}\"\r\n\
         Content-Type: text/plain\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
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
    fn host_container_proxy_endpoint_matches_backend_host_gateway() {
        let docker =
            host_container_proxy_endpoint(crate::container::ContainerBackend::Docker, 45678);
        assert_eq!(docker.proxy_url, "http://host.docker.internal:45678");
        assert_eq!(docker.extra_run_args, vec![
            "--add-host=host.docker.internal:host-gateway"
        ]);

        let podman =
            host_container_proxy_endpoint(crate::container::ContainerBackend::Podman, 45678);
        assert_eq!(podman.proxy_url, "http://host.containers.internal:45678");
        assert!(podman.extra_run_args.is_empty());
    }

    #[test]
    fn parse_self_container_network_handles_host_bridge_compose_and_invalid() {
        assert_eq!(
            parse_self_container_network("host|host=;"),
            Some(SelfContainerNetwork::Host)
        );
        assert_eq!(
            parse_self_container_network("moltis_default|moltis_default=172.18.0.2;"),
            Some(SelfContainerNetwork::Attached {
                network: "moltis_default".to_string(),
                ip: "172.18.0.2".parse().unwrap_or_else(|e| panic!("{e}")),
            })
        );
        assert_eq!(
            parse_self_container_network("default|bridge=172.17.0.3;"),
            Some(SelfContainerNetwork::Attached {
                network: "bridge".to_string(),
                ip: "172.17.0.3".parse().unwrap_or_else(|e| panic!("{e}")),
            })
        );
        assert_eq!(parse_self_container_network("none|"), None);
        assert_eq!(
            parse_self_container_network("default|bridge=127.0.0.1;"),
            None
        );

        // Fail closed when no shared container network can be resolved.
        let Err(err) = resolve_endpoint_from_inspect_output(
            crate::container::ContainerBackend::Docker,
            45678,
            "moltis-test",
            "none|",
        ) else {
            panic!("expected fail-closed error when no shared network exists");
        };
        assert!(
            err.to_string()
                .contains("refusing to launch browser without SSRF proxy"),
            "expected fail-closed error, got: {err}"
        );
    }

    #[test]
    fn parse_container_id_from_mountinfo_extracts_id() {
        let sample = "123 45 8:1 /var/lib/docker/containers/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef/hostname /etc/hostname rw - ext4 /dev/sda1 rw\n";
        assert_eq!(
            parse_container_id_from_mountinfo(sample).as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }

    #[tokio::test]
    async fn container_proxy_requires_auth_and_strips_proxy_auth_header_upstream() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("bind test server: {e}"));
        let server_addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("local addr: {e}"));

        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let body = "auth-ok";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let proxy = BrowserSsrfProxy::start_for_containers(vec!["127.0.0.1".to_string()])
            .await
            .unwrap_or_else(|e| panic!("start container proxy: {e}"));
        let proxy_loopback: SocketAddr = ([127, 0, 0, 1], proxy.port()).into();
        let creds = proxy
            .credentials()
            .unwrap_or_else(|| panic!("container proxy must generate credentials"));

        // 1. Missing Proxy-Authorization must return 407 even for allowlisted 127.0.0.1.
        let unauth_http = format!(
            "GET http://127.0.0.1:{}/secret HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            server_addr.port(),
            server_addr.port()
        );
        let resp = send_raw_proxy_request(proxy_loopback, &unauth_http).await;
        assert!(
            resp.starts_with("HTTP/1.1 407 Proxy Authentication Required"),
            "unauthenticated HTTP must return 407, got: {resp}"
        );

        let unauth_connect = format!(
            "CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            server_addr.port(),
            server_addr.port()
        );
        let resp = send_raw_proxy_request(proxy_loopback, &unauth_connect).await;
        assert!(
            resp.starts_with("HTTP/1.1 407 Proxy Authentication Required"),
            "unauthenticated CONNECT must return 407, got: {resp}"
        );

        // 2. Wrong credentials must return 407.
        let wrong_auth = format!(
            "GET http://127.0.0.1:{}/secret HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nProxy-Authorization: Basic d3Jvbmc6d3Jvbmc=\r\n\r\n",
            server_addr.port(),
            server_addr.port()
        );
        let resp = send_raw_proxy_request(proxy_loopback, &wrong_auth).await;
        assert!(
            resp.starts_with("HTTP/1.1 407 Proxy Authentication Required"),
            "wrong credentials must return 407, got: {resp}"
        );

        // 3. Valid credentials succeed and Proxy-Authorization is stripped before upstream.
        let valid_header = creds.expected_auth_header.expose_secret();
        let authed_http = format!(
            "GET http://127.0.0.1:{}/ok HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nProxy-Authorization: {valid_header}\r\n\r\n",
            server_addr.port(),
            server_addr.port()
        );
        let resp = send_raw_proxy_request(proxy_loopback, &authed_http).await;
        assert!(
            resp.contains("HTTP/1.1 200 OK") && resp.ends_with("auth-ok"),
            "authenticated request should succeed, got: {resp}"
        );
        let upstream_req = rx.await.unwrap_or_else(|e| panic!("upstream recv: {e}"));
        assert!(
            !upstream_req
                .to_ascii_lowercase()
                .contains("proxy-authorization"),
            "Proxy-Authorization must be stripped before forwarding upstream: {upstream_req}"
        );

        // 4. Valid credentials still cannot reach non-allowlisted metadata IP.
        let authed_meta = format!(
            "GET http://169.254.169.254/latest/meta-data/ HTTP/1.1\r\nHost: 169.254.169.254\r\nProxy-Authorization: {valid_header}\r\n\r\n"
        );
        let resp = send_raw_proxy_request(proxy_loopback, &authed_meta).await;
        assert!(
            resp.starts_with("HTTP/1.1 403 Forbidden"),
            "authenticated request to metadata IP must still be blocked: {resp}"
        );

        let _ = server.await;
    }

    #[tokio::test]
    async fn header_read_times_out_for_stalled_peer() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("bind: {e}"));
        let addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("addr: {e}"));

        let _stalled_client = TcpStream::connect(addr)
            .await
            .unwrap_or_else(|e| panic!("connect: {e}"));
        let (mut server_stream, _) = listener
            .accept()
            .await
            .unwrap_or_else(|e| panic!("accept: {e}"));

        let outcome =
            read_proxy_headers_with_timeout(&mut server_stream, Duration::from_millis(50))
                .await
                .unwrap_or_else(|e| panic!("read outcome: {e}"));
        assert!(
            matches!(outcome, HeaderReadOutcome::TimedOut),
            "stalled peer must time out rather than hang forever"
        );
    }

    #[test]
    fn incremental_header_end_search_handles_split_delimiter() {
        let data = b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\nbody";
        // Simulate incremental scan starting near the split boundary.
        let prev_len = b"GET / HTTP/1.1\r\nHost: example.com\r\n".len();
        let search_from = prev_len.saturating_sub(3);
        assert_eq!(find_header_end_from(data, search_from), Some(prev_len - 2));
    }

    #[test]
    fn per_peer_slot_caps_single_neighbor_without_starving_other_peers() {
        let counts = Arc::new(Mutex::new(HashMap::new()));
        let rogue: IpAddr = "172.17.0.99".parse().unwrap_or_else(|e| panic!("{e}"));
        let browser: IpAddr = "172.17.0.2".parse().unwrap_or_else(|e| panic!("{e}"));

        let g1 =
            try_acquire_peer_slot(&counts, rogue, 2).unwrap_or_else(|| panic!("slot 1 for rogue"));
        let g2 =
            try_acquire_peer_slot(&counts, rogue, 2).unwrap_or_else(|| panic!("slot 2 for rogue"));
        assert!(
            try_acquire_peer_slot(&counts, rogue, 2).is_none(),
            "third slot for same peer must be rejected"
        );
        // Browser container on a different peer IP is unaffected.
        let b1 = try_acquire_peer_slot(&counts, browser, 2)
            .unwrap_or_else(|| panic!("slot for browser container must still succeed"));

        drop(g1);
        assert!(
            try_acquire_peer_slot(&counts, rogue, 2).is_some(),
            "dropping a guard must release the peer slot"
        );
        drop(g2);
        drop(b1);
    }
}

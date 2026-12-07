//! Upstream corporate proxy chaining for [`crate::proxy::NetworkProxyServer`].
//!
//! When Moltis runs behind a corporate HTTP/HTTPS proxy (e.g. Zscaler or an
//! authenticated enterprise proxy), the host's `HTTP_PROXY` / `HTTPS_PROXY` /
//! `NO_PROXY` environment variables are read here on the host side. The
//! filtering proxy enforces Moltis's domain allowlist/approval rules first, and
//! only then forwards allowed connections through the upstream proxy — keeping
//! any upstream proxy credentials strictly on the host and never exposing them
//! inside sandbox containers.

use std::fmt;

use {
    base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD},
    secrecy::{ExposeSecret, Secret},
    tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
    },
    tracing::debug,
    url::Url,
};

use crate::{Error, Result};

/// Parsed upstream HTTP proxy endpoint with optional Basic auth credentials.
#[derive(Clone)]
pub struct UpstreamProxyEndpoint {
    host: String,
    port: u16,
    proxy_auth_header: Option<Secret<String>>,
}

impl fmt::Debug for UpstreamProxyEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpstreamProxyEndpoint")
            .field("host", &self.host)
            .field("port", &self.port)
            .field(
                "proxy_auth_header",
                &self.proxy_auth_header.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl UpstreamProxyEndpoint {
    /// Parse a proxy URL (e.g. `http://user:pass@proxy.corp:8080` or `proxy.corp:8080`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("http://{trimmed}")
        };
        let parsed = Url::parse(&with_scheme).ok()?;
        let scheme = parsed.scheme();
        if !matches!(scheme, "http" | "https") {
            return None;
        }
        let host = parsed.host_str()?.to_string();
        let port = parsed.port_or_known_default()?;
        let proxy_auth_header = if !parsed.username().is_empty() || parsed.password().is_some() {
            let user = percent_decode(parsed.username());
            let pass = parsed.password().map(percent_decode).unwrap_or_default();
            let encoded = BASE64_STANDARD.encode(format!("{user}:{pass}"));
            Some(Secret::new(format!("Basic {encoded}")))
        } else {
            None
        };
        Some(Self {
            host,
            port,
            proxy_auth_header,
        })
    }

    #[must_use]
    pub fn addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Return the `Proxy-Authorization` header value, if credentials were configured.
    #[must_use]
    pub fn auth_header(&self) -> Option<&str> {
        self.proxy_auth_header
            .as_ref()
            .map(|s| s.expose_secret().as_str())
    }
}

/// Host upstream proxy configuration derived from standard proxy env vars.
#[derive(Debug, Clone, Default)]
pub struct UpstreamProxyConfig {
    http_proxy: Option<UpstreamProxyEndpoint>,
    https_proxy: Option<UpstreamProxyEndpoint>,
    no_proxy: Vec<String>,
}

impl UpstreamProxyConfig {
    /// Load upstream proxy settings from the current host environment.
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Load upstream proxy settings using a custom lookup function (for testing).
    #[must_use]
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let first = |keys: &[&str]| -> Option<String> {
            keys.iter()
                .find_map(|k| lookup(k).filter(|v| !v.trim().is_empty()))
        };

        let http_proxy = first(&["http_proxy", "HTTP_PROXY"])
            .as_deref()
            .and_then(UpstreamProxyEndpoint::parse);
        let https_proxy = first(&["https_proxy", "HTTPS_PROXY", "http_proxy", "HTTP_PROXY"])
            .as_deref()
            .and_then(UpstreamProxyEndpoint::parse);
        let no_proxy = first(&["no_proxy", "NO_PROXY"])
            .map(|raw| {
                raw.split(',')
                    .map(|entry| entry.trim().to_ascii_lowercase())
                    .filter(|entry| !entry.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        Self {
            http_proxy,
            https_proxy,
            no_proxy,
        }
    }

    /// Select the upstream proxy for a CONNECT (HTTPS) request to `domain:port`,
    /// returning `None` if no proxy is configured or `NO_PROXY` matches.
    #[must_use]
    pub fn proxy_for_connect(&self, domain: &str, port: u16) -> Option<&UpstreamProxyEndpoint> {
        if self.matches_no_proxy(domain, port) {
            return None;
        }
        self.https_proxy.as_ref()
    }

    /// Select the upstream proxy for a plain HTTP request to `domain:port`,
    /// returning `None` if no proxy is configured or `NO_PROXY` matches.
    #[must_use]
    pub fn proxy_for_http(&self, domain: &str, port: u16) -> Option<&UpstreamProxyEndpoint> {
        if self.matches_no_proxy(domain, port) {
            return None;
        }
        self.http_proxy.as_ref()
    }

    #[must_use]
    pub fn matches_no_proxy(&self, domain: &str, port: u16) -> bool {
        let host = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        for rule in &self.no_proxy {
            if rule == "*" {
                return true;
            }
            let (rule_host, rule_port) = split_no_proxy_rule(rule);
            if let Some(expected_port) = rule_port
                && expected_port != port
            {
                continue;
            }
            let clean = rule_host.trim_start_matches('.').trim_end_matches('.');
            if clean.is_empty() {
                continue;
            }
            if host == clean || host.ends_with(&format!(".{clean}")) {
                return true;
            }
        }
        false
    }
}

fn split_no_proxy_rule(rule: &str) -> (&str, Option<u16>) {
    // Handle bracketed IPv6 `[::1]:8080` vs `host:port` vs bare IPv6 `::1`.
    if let Some(rest) = rule.strip_prefix('[')
        && let Some((ipv6, after)) = rest.split_once(']')
    {
        let port = after.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
        return (ipv6, port);
    }
    if rule.matches(':').count() == 1
        && let Some((h, p)) = rule.split_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        return (h, Some(port));
    }
    (rule, None)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Establish a TCP tunnel to `domain:port`, chaining through `upstream_proxy`
/// via HTTP `CONNECT` when configured and not bypassed by `NO_PROXY`.
pub async fn connect_tunnel(
    domain: &str,
    port: u16,
    upstream_cfg: &UpstreamProxyConfig,
) -> Result<TcpStream> {
    let Some(proxy) = upstream_cfg.proxy_for_connect(domain, port) else {
        return Ok(TcpStream::connect((domain, port)).await?);
    };

    let proxy_addr = proxy.addr();
    debug!(
        proxy = %proxy_addr,
        target = %format!("{domain}:{port}"),
        "chaining CONNECT tunnel through upstream proxy"
    );
    let mut stream = TcpStream::connect(&proxy_addr).await?;
    let mut req = format!("CONNECT {domain}:{port} HTTP/1.1\r\nHost: {domain}:{port}\r\n");
    if let Some(auth) = proxy.auth_header() {
        req.push_str(&format!("Proxy-Authorization: {auth}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await?;

    // Read the CONNECT response headers without over-reading past `\r\n\r\n`
    // so any pipelined tunnel bytes remain intact in `stream`.
    const MAX_RESPONSE_HEADER_BYTES: usize = 8192;
    let mut response_buf = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    loop {
        if response_buf.len() >= MAX_RESPONSE_HEADER_BYTES {
            return Err(Error::message(format!(
                "upstream proxy {proxy_addr} CONNECT response headers exceeded {MAX_RESPONSE_HEADER_BYTES} bytes"
            )));
        }
        let n = stream.read(&mut byte).await?;
        if n == 0 {
            break;
        }
        response_buf.push(byte[0]);
        if response_buf.ends_with(b"\r\n\r\n") || response_buf.ends_with(b"\n\n") {
            break;
        }
    }

    let response_str = String::from_utf8_lossy(&response_buf);
    let status_line = response_str.lines().next().unwrap_or_default();
    let status_ok = status_line
        .split_whitespace()
        .nth(1)
        .is_some_and(|code| code.starts_with('2'));
    if !status_ok {
        return Err(Error::message(format!(
            "upstream proxy {proxy_addr} rejected CONNECT {domain}:{port}: {}",
            status_line.trim()
        )));
    }
    Ok(stream)
}

/// Connect for a plain HTTP request and write the request line + headers.
///
/// When an upstream proxy applies, connects to the proxy and preserves the
/// absolute-form target URI along with any host `Proxy-Authorization` header.
/// Otherwise connects directly to `domain:port` with the relative request path.
pub async fn connect_and_write_http_request(
    domain: &str,
    port: u16,
    method: &str,
    target: &str,
    relative_path: &str,
    headers: &str,
    upstream_cfg: &UpstreamProxyConfig,
) -> Result<TcpStream> {
    if let Some(proxy) = upstream_cfg.proxy_for_http(domain, port) {
        let proxy_addr = proxy.addr();
        debug!(
            proxy = %proxy_addr,
            method,
            domain,
            "forwarding HTTP request through upstream proxy"
        );
        let mut stream = TcpStream::connect(&proxy_addr).await?;
        let mut head = format!("{method} {target} HTTP/1.1\r\n");
        if let Some(auth) = proxy.auth_header() {
            head.push_str(&format!("Proxy-Authorization: {auth}\r\n"));
        }
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(headers.as_bytes()).await?;
        stream.write_all(b"\r\n").await?;
        return Ok(stream);
    }

    let mut stream = TcpStream::connect((domain, port)).await?;
    let request_line = format!("{method} {relative_path} HTTP/1.1\r\n");
    stream.write_all(request_line.as_bytes()).await?;
    stream.write_all(headers.as_bytes()).await?;
    stream.write_all(b"\r\n").await?;
    Ok(stream)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use {
        super::*,
        std::collections::HashMap,
        tokio::{
            io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
            net::TcpListener,
        },
    };

    #[test]
    fn parse_endpoint_extracts_host_port_and_redacts_debug() {
        let ep = UpstreamProxyEndpoint::parse("http://alice:s3cr3t@proxy.corp.local:8080")
            .expect("valid proxy URL");
        assert_eq!(ep.addr(), "proxy.corp.local:8080");
        assert_eq!(ep.auth_header(), Some("Basic YWxpY2U6czNjcjN0"));
        let debug = format!("{ep:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("s3cr3t"));
        assert!(!debug.contains("YWxpY2U"));
    }

    #[test]
    fn no_proxy_rules_match_exact_suffix_port_and_wildcard() {
        let env = HashMap::from([
            ("HTTPS_PROXY", "http://corp-proxy:8080"),
            (
                "NO_PROXY",
                "localhost, .corp.local, internal.example:8443, 127.0.0.1",
            ),
        ]);
        let cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).map(|v| (*v).to_string()));

        assert!(cfg.proxy_for_connect("localhost", 443).is_none());
        assert!(cfg.proxy_for_connect("api.corp.local", 443).is_none());
        assert!(cfg.proxy_for_connect("corp.local", 443).is_none());
        assert!(cfg.proxy_for_connect("internal.example", 8443).is_none());
        assert!(cfg.proxy_for_connect("internal.example", 443).is_some());
        assert!(cfg.proxy_for_connect("github.com", 443).is_some());

        let wildcard_env =
            HashMap::from([("HTTPS_PROXY", "http://corp-proxy:8080"), ("NO_PROXY", "*")]);
        let wildcard_cfg =
            UpstreamProxyConfig::from_lookup(|k| wildcard_env.get(k).map(|v| (*v).to_string()));
        assert!(wildcard_cfg.proxy_for_connect("github.com", 443).is_none());
    }

    #[tokio::test]
    async fn connect_tunnel_chains_through_upstream_proxy_with_auth() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut sock);
            let mut lines = Vec::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                if line.trim().is_empty() {
                    break;
                }
                lines.push(line);
            }
            assert_eq!(lines[0].trim(), "CONNECT github.com:443 HTTP/1.1");
            assert!(
                lines
                    .iter()
                    .any(|l| l.trim() == "Proxy-Authorization: Basic dXNlcjpwYXNz"),
                "missing Proxy-Authorization header in {lines:?}"
            );
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            sock.write_all(b"tunneled-ok").await.unwrap();
        });

        let env = HashMap::from([("HTTPS_PROXY", format!("http://user:pass@{addr}"))]);
        let cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let mut stream = connect_tunnel("github.com", 443, &cfg).await.unwrap();
        let mut buf = [0u8; 16];
        let n = stream.read(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"tunneled-ok");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn http_forward_chains_absolute_uri_through_upstream_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut sock);
            let mut lines = Vec::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                if line.trim().is_empty() {
                    break;
                }
                lines.push(line);
            }
            assert_eq!(lines[0].trim(), "GET http://example.com/hello HTTP/1.1");
            assert!(
                lines
                    .iter()
                    .any(|l| l.trim() == "Proxy-Authorization: Basic dXNlcjpwYXNz"),
                "missing Proxy-Authorization header in {lines:?}"
            );
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi")
                .await
                .unwrap();
        });

        let env = HashMap::from([("HTTP_PROXY", format!("http://user:pass@{addr}"))]);
        let cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let mut stream = connect_and_write_http_request(
            "example.com",
            80,
            "GET",
            "http://example.com/hello",
            "/hello",
            "Host: example.com\r\n",
            &cfg,
        )
        .await
        .unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(resp.ends_with("hi"));
        server.await.unwrap();
    }
}

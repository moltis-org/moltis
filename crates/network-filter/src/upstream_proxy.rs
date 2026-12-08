//! Upstream corporate proxy chaining for [`crate::proxy::NetworkProxyServer`].
//!
//! When Moltis runs behind a corporate HTTP proxy (e.g. Zscaler or an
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
        io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
        net::TcpStream,
    },
    tracing::{debug, warn},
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

/// Resolution result for a configured upstream proxy environment variable.
#[derive(Debug, Clone)]
pub enum UpstreamProxyTarget {
    /// No upstream proxy configured.
    Direct,
    /// Valid `http://` upstream proxy endpoint.
    Http(UpstreamProxyEndpoint),
    /// Configured proxy uses an unsupported scheme (e.g. `https://`); refused
    /// rather than silently downgrading proxy credentials over plaintext TCP.
    UnsupportedScheme(String),
    /// Configured proxy URL is malformed (unparseable, missing host/port, or
    /// contains whitespace); refused rather than silently bypassing the
    /// corporate proxy via direct egress.
    Invalid,
}

impl UpstreamProxyEndpoint {
    /// Parse an upstream proxy URL (e.g. `http://user:pass@proxy.corp:8080` or
    /// `proxy.corp:8080`).
    ///
    /// Rejects `https://` and other non-HTTP schemes via
    /// [`UpstreamProxyTarget::UnsupportedScheme`], and fails closed with
    /// [`UpstreamProxyTarget::Invalid`] for malformed non-empty URLs so a typo
    /// never silently bypasses corporate proxy egress.
    #[must_use]
    pub fn parse_target(raw: &str) -> UpstreamProxyTarget {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return UpstreamProxyTarget::Direct;
        }
        if trimmed.chars().any(char::is_whitespace) {
            warn!(
                "malformed upstream proxy URL containing whitespace; refusing direct egress fallback"
            );
            return UpstreamProxyTarget::Invalid;
        }
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("http://{trimmed}")
        };
        let Ok(parsed) = Url::parse(&with_scheme) else {
            warn!("unparseable upstream proxy URL; refusing direct egress fallback");
            return UpstreamProxyTarget::Invalid;
        };
        let scheme = parsed.scheme();
        if scheme != "http" {
            warn!(
                scheme,
                "upstream proxy scheme is not supported; refusing plaintext downgrade"
            );
            return UpstreamProxyTarget::UnsupportedScheme(scheme.to_string());
        }
        let Some(host) = parsed.host_str() else {
            warn!("upstream proxy URL missing host; refusing direct egress fallback");
            return UpstreamProxyTarget::Invalid;
        };
        let Some(port) = parsed.port_or_known_default() else {
            warn!("upstream proxy URL missing port; refusing direct egress fallback");
            return UpstreamProxyTarget::Invalid;
        };
        let proxy_auth_header = if !parsed.username().is_empty() || parsed.password().is_some() {
            let user = percent_decode(parsed.username());
            let pass = parsed.password().map(percent_decode).unwrap_or_default();
            let encoded = BASE64_STANDARD.encode(format!("{user}:{pass}"));
            Some(Secret::new(format!("Basic {encoded}")))
        } else {
            None
        };
        UpstreamProxyTarget::Http(Self {
            host: host.to_string(),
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
#[derive(Debug, Clone)]
pub struct UpstreamProxyConfig {
    http_proxy: UpstreamProxyTarget,
    https_proxy: UpstreamProxyTarget,
    no_proxy: Vec<String>,
}

impl Default for UpstreamProxyConfig {
    fn default() -> Self {
        Self {
            http_proxy: UpstreamProxyTarget::Direct,
            https_proxy: UpstreamProxyTarget::Direct,
            no_proxy: Vec::new(),
        }
    }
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

        let http_proxy = first(&["http_proxy", "HTTP_PROXY"]).as_deref().map_or(
            UpstreamProxyTarget::Direct,
            UpstreamProxyEndpoint::parse_target,
        );
        let https_proxy = first(&["https_proxy", "HTTPS_PROXY", "http_proxy", "HTTP_PROXY"])
            .as_deref()
            .map_or(
                UpstreamProxyTarget::Direct,
                UpstreamProxyEndpoint::parse_target,
            );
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

    /// Select the upstream proxy route for a CONNECT (HTTPS) request to `domain:port`.
    #[must_use]
    pub fn route_for_connect(&self, domain: &str, port: u16) -> &UpstreamProxyTarget {
        if self.matches_no_proxy(domain, port) {
            return &UpstreamProxyTarget::Direct;
        }
        &self.https_proxy
    }

    /// Select the upstream proxy route for a plain HTTP request to `domain:port`.
    #[must_use]
    pub fn route_for_http(&self, domain: &str, port: u16) -> &UpstreamProxyTarget {
        if self.matches_no_proxy(domain, port) {
            return &UpstreamProxyTarget::Direct;
        }
        &self.http_proxy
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

/// Returns `true` if `s` is a non-empty RFC 9110 HTTP token (`tchar+`).
pub fn is_valid_http_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

/// Returns `true` if `line` (after stripping its single terminating `\r\n` or `\n`)
/// contains any forbidden control character (including mid-line bare `\r` or `\0`).
fn has_forbidden_header_control_chars(line: &str) -> bool {
    line.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
}

/// Request body framing extracted from HTTP headers to prevent request
/// smuggling or pipelining additional unfiltered requests over an upstream
/// proxy connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestBodyFraming {
    /// Request has no body (no `Content-Length` or `Content-Length: 0`).
    Empty,
    /// Request has an explicit `Content-Length` body of `N` bytes.
    ContentLength(u64),
    /// Request uses `Transfer-Encoding: chunked` (single chunked body).
    Chunked,
}

struct ParsedRequestFraming {
    content_length: Option<u64>,
    chunked: bool,
}

fn parse_strict_content_length(value: &str) -> Result<u64> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::message(
            "Content-Length must contain only ASCII digits",
        ));
    }
    value
        .parse::<u64>()
        .map_err(|_| Error::message("invalid Content-Length header"))
}

fn parse_validated_framing(headers: &str) -> Result<ParsedRequestFraming> {
    let mut content_length: Option<u64> = None;
    let mut chunked = false;

    for raw_line in headers.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        if has_forbidden_header_control_chars(line) {
            return Err(Error::message(
                "forbidden control character in HTTP header line",
            ));
        }
        let Some((name, raw_value)) = line.split_once(':') else {
            return Err(Error::message("malformed HTTP header line missing ':'"));
        };
        if !is_valid_http_token(name) {
            return Err(Error::message("invalid HTTP header name"));
        }
        let value = raw_value.trim_matches(|c| c == ' ' || c == '\t');
        if name.eq_ignore_ascii_case("transfer-encoding") {
            if chunked || !value.eq_ignore_ascii_case("chunked") {
                return Err(Error::message(
                    "only a single Transfer-Encoding: chunked header is supported",
                ));
            }
            chunked = true;
        } else if name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(Error::message("duplicate Content-Length header"));
            }
            content_length = Some(parse_strict_content_length(value)?);
        }
    }

    if chunked && content_length.is_some() {
        return Err(Error::message(
            "conflicting Transfer-Encoding and Content-Length headers",
        ));
    }

    Ok(ParsedRequestFraming {
        content_length,
        chunked,
    })
}

/// Validate raw `\n`-delimited HTTP header lines and extract single-request
/// body framing.
///
/// Rejects:
/// - Mid-line bare `CR` (`\r`), `NUL`, or any other control character besides `HTAB`
/// - Malformed header names (not valid RFC 9110 tokens, or obs-fold whitespace)
/// - Non-digit `Content-Length` values (e.g. `+7`, `-1`, comma-separated lists)
/// - Duplicate `Content-Length` headers (both identical and conflicting)
/// - Simultaneous `Transfer-Encoding` + `Content-Length` (CL.TE / TE.CL smuggling)
/// - Unsupported or duplicate `Transfer-Encoding` values (only exact `chunked` allowed)
pub fn parse_single_request_body_framing(headers: &str) -> Result<RequestBodyFraming> {
    let framing = parse_validated_framing(headers)?;
    if framing.chunked {
        Ok(RequestBodyFraming::Chunked)
    } else if let Some(n) = framing.content_length
        && n > 0
    {
        Ok(RequestBodyFraming::ContentLength(n))
    } else {
        Ok(RequestBodyFraming::Empty)
    }
}

/// Sanitize validated client HTTP headers before forwarding: strip hop-by-hop
/// connection/auth headers, client `Host`, and raw framing headers
/// (`Content-Length`, `Transfer-Encoding`), then emit canonical `Host`,
/// canonical framing headers (`Content-Length: <n>` or
/// `Transfer-Encoding: chunked`), and `Connection: close` /
/// `Proxy-Connection: close` so persistent connections or non-canonical
/// framing values cannot be abused to smuggle unfiltered requests.
fn build_sanitized_headers(
    domain: &str,
    port: u16,
    headers: &str,
    via_proxy: bool,
) -> Result<String> {
    let framing = parse_validated_framing(headers)?;
    let host_value = if port == 80 {
        domain.to_string()
    } else {
        format!("{domain}:{port}")
    };
    let mut out = String::with_capacity(headers.len() + 128);
    out.push_str(&format!("Host: {host_value}\r\n"));
    for raw_line in headers.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        let Some((name, _)) = line.split_once(':') else {
            return Err(Error::message("malformed HTTP header line missing ':'"));
        };
        if name.eq_ignore_ascii_case("host")
            || name.eq_ignore_ascii_case("connection")
            || name.eq_ignore_ascii_case("proxy-connection")
            || name.eq_ignore_ascii_case("keep-alive")
            || name.eq_ignore_ascii_case("proxy-authorization")
            || name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    if framing.chunked {
        out.push_str("Transfer-Encoding: chunked\r\n");
    } else if let Some(len) = framing.content_length {
        out.push_str(&format!("Content-Length: {len}\r\n"));
    }
    out.push_str("Connection: close\r\n");
    if via_proxy {
        out.push_str("Proxy-Connection: close\r\n");
    }
    Ok(out)
}

/// Copy exactly one HTTP/1.1 `Transfer-Encoding: chunked` request body from
/// `reader` to `writer` and stop immediately after the terminating `0\r\n`
/// chunk and its trailer section so no pipelined second request is ever sent.
#[tracing::instrument(skip(reader, writer))]
pub async fn copy_single_chunked_body<R, W>(reader: &mut R, writer: &mut W) -> Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    const MAX_LINE_BYTES: usize = 8192;
    const MAX_TRAILER_LINES: usize = 64;
    let mut total_written: u64 = 0;

    loop {
        let line = read_crlf_line(reader, MAX_LINE_BYTES).await?;
        let trimmed = line
            .strip_suffix("\r\n")
            .ok_or_else(|| Error::message("chunk size line missing CRLF"))?;
        if has_forbidden_header_control_chars(trimmed) {
            return Err(Error::message(
                "forbidden control character in chunk size line",
            ));
        }
        let size_hex = trimmed.split(';').next().unwrap_or_default().trim();
        if size_hex.is_empty() || !size_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::message("invalid chunk size in chunked body"));
        }
        let chunk_size = u64::from_str_radix(size_hex, 16)
            .map_err(|_| Error::message("chunk size overflow in chunked body"))?;

        // Forward canonical chunk-size line (stripping any chunk extensions).
        let canonical_size = format!("{chunk_size:x}\r\n");
        writer.write_all(canonical_size.as_bytes()).await?;
        total_written += canonical_size.len() as u64;

        if chunk_size == 0 {
            // Read and forward optional trailers until empty CRLF line.
            for _ in 0..MAX_TRAILER_LINES {
                let trailer = read_crlf_line(reader, MAX_LINE_BYTES).await?;
                if trailer == "\r\n" {
                    writer.write_all(b"\r\n").await?;
                    total_written += 2;
                    return Ok(total_written);
                }
                let body = trailer
                    .strip_suffix("\r\n")
                    .ok_or_else(|| Error::message("chunk trailer missing CRLF"))?;
                if has_forbidden_header_control_chars(body) {
                    return Err(Error::message(
                        "forbidden control character in chunk trailer",
                    ));
                }
                let Some((name, _)) = body.split_once(':') else {
                    return Err(Error::message("malformed chunk trailer line"));
                };
                if !is_valid_http_token(name) {
                    return Err(Error::message("invalid chunk trailer header name"));
                }
                writer.write_all(trailer.as_bytes()).await?;
                total_written += trailer.len() as u64;
            }
            return Err(Error::message("too many chunk trailer lines"));
        }

        let mut chunk_reader = reader.take(chunk_size);
        let copied = tokio::io::copy(&mut chunk_reader, writer).await?;
        if copied != chunk_size {
            return Err(Error::message("truncated chunked request body"));
        }
        total_written += copied;

        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).await?;
        if crlf != *b"\r\n" {
            return Err(Error::message("missing CRLF after chunk payload"));
        }
        writer.write_all(&crlf).await?;
        total_written += 2;
    }
}

#[tracing::instrument(skip(reader))]
async fn read_crlf_line<R: AsyncRead + Unpin>(reader: &mut R, max_bytes: usize) -> Result<String> {
    let mut buf = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    loop {
        if buf.len() >= max_bytes {
            return Err(Error::message("HTTP chunk line exceeded maximum length"));
        }
        let n = reader.read(&mut byte).await?;
        if n == 0 {
            return Err(Error::message("unexpected EOF reading chunk line"));
        }
        buf.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
    }
    String::from_utf8(buf).map_err(|_| Error::message("non-UTF-8 HTTP chunk line"))
}

/// Establish a TCP tunnel to `domain:port`, chaining through `upstream_cfg`
/// via HTTP `CONNECT` when configured and not bypassed by `NO_PROXY`.
#[tracing::instrument(skip(upstream_cfg), fields(domain = %domain, port))]
pub async fn connect_tunnel(
    domain: &str,
    port: u16,
    upstream_cfg: &UpstreamProxyConfig,
) -> Result<TcpStream> {
    let proxy = match upstream_cfg.route_for_connect(domain, port) {
        UpstreamProxyTarget::Direct => return Ok(TcpStream::connect((domain, port)).await?),
        UpstreamProxyTarget::UnsupportedScheme(scheme) => {
            return Err(Error::message(format!(
                "{scheme}:// upstream proxy transport is not supported (refusing plaintext downgrade); configure an http:// proxy URL"
            )));
        },
        UpstreamProxyTarget::Invalid => {
            return Err(Error::message(
                "configured upstream proxy URL is malformed; refusing direct egress fallback",
            ));
        },
        UpstreamProxyTarget::Http(ep) => ep,
    };

    let proxy_addr = proxy.addr();
    debug!(
        proxy = %proxy_addr,
        target = %format!("{domain}:{port}"),
        "chaining CONNECT tunnel through upstream proxy"
    );
    let mut stream = TcpStream::connect(&proxy_addr).await.map_err(|e| {
        warn!(proxy = %proxy_addr, error = %e, "failed to connect to upstream proxy");
        Error::message("upstream proxy connection failed")
    })?;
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
            warn!(proxy = %proxy_addr, "upstream proxy CONNECT response headers exceeded limit");
            return Err(Error::message(
                "upstream proxy CONNECT response headers exceeded limit",
            ));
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
        warn!(
            proxy = %proxy_addr,
            target = %format!("{domain}:{port}"),
            status = status_line.trim(),
            "upstream proxy rejected CONNECT tunnel"
        );
        return Err(Error::message(format!(
            "upstream proxy rejected CONNECT {domain}:{port}: {}",
            status_line.trim()
        )));
    }
    Ok(stream)
}

/// Connect for a plain HTTP request and write the sanitized request line and headers.
///
/// `canonical_absolute_target` MUST be reconstructed from the parsed,
/// domain-approved `(scheme, domain, port, relative_path)` — never a raw
/// client URL that could contain userinfo (`allowed:1@evil`).
#[tracing::instrument(skip(headers, upstream_cfg), fields(domain = %domain, port, method = %method))]
pub async fn connect_and_write_http_request(
    domain: &str,
    port: u16,
    method: &str,
    canonical_absolute_target: &str,
    relative_path: &str,
    headers: &str,
    upstream_cfg: &UpstreamProxyConfig,
) -> Result<TcpStream> {
    if !is_valid_http_token(method) {
        return Err(Error::message("invalid HTTP request method"));
    }

    match upstream_cfg.route_for_http(domain, port) {
        UpstreamProxyTarget::Http(proxy) => {
            let proxy_addr = proxy.addr();
            debug!(
                proxy = %proxy_addr,
                method,
                domain,
                "forwarding HTTP request through upstream proxy"
            );
            let sanitized_headers = build_sanitized_headers(domain, port, headers, true)?;
            let mut stream = TcpStream::connect(&proxy_addr).await.map_err(|e| {
                warn!(proxy = %proxy_addr, error = %e, "failed to connect to upstream proxy");
                Error::message("upstream proxy connection failed")
            })?;
            let mut head = format!("{method} {canonical_absolute_target} HTTP/1.1\r\n");
            if let Some(auth) = proxy.auth_header() {
                head.push_str(&format!("Proxy-Authorization: {auth}\r\n"));
            }
            stream.write_all(head.as_bytes()).await?;
            stream.write_all(sanitized_headers.as_bytes()).await?;
            stream.write_all(b"\r\n").await?;
            Ok(stream)
        },
        UpstreamProxyTarget::UnsupportedScheme(scheme) => Err(Error::message(format!(
            "{scheme}:// upstream proxy transport is not supported (refusing plaintext downgrade); configure an http:// proxy URL"
        ))),
        UpstreamProxyTarget::Invalid => Err(Error::message(
            "configured upstream proxy URL is malformed; refusing direct egress fallback",
        )),
        UpstreamProxyTarget::Direct => {
            let sanitized_headers = build_sanitized_headers(domain, port, headers, false)?;
            let mut stream = TcpStream::connect((domain, port)).await?;
            let request_line = format!("{method} {relative_path} HTTP/1.1\r\n");
            stream.write_all(request_line.as_bytes()).await?;
            stream.write_all(sanitized_headers.as_bytes()).await?;
            stream.write_all(b"\r\n").await?;
            Ok(stream)
        },
    }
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
        let UpstreamProxyTarget::Http(ep) =
            UpstreamProxyEndpoint::parse_target("http://alice:s3cr3t@proxy.corp.local:8080")
        else {
            panic!("expected Http upstream proxy");
        };
        assert_eq!(ep.addr(), "proxy.corp.local:8080");
        assert_eq!(ep.auth_header(), Some("Basic YWxpY2U6czNjcjN0"));
        let debug = format!("{ep:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("s3cr3t"));
        assert!(!debug.contains("YWxpY2U"));
    }

    #[tokio::test]
    async fn malformed_proxy_url_fails_closed_instead_of_direct_egress() {
        for raw in [
            "proxy.corp:8080:8080",
            "http://:8080",
            "http://proxy.corp:8080 extra",
        ] {
            assert!(
                matches!(
                    UpstreamProxyEndpoint::parse_target(raw),
                    UpstreamProxyTarget::Invalid
                ),
                "expected Invalid for malformed proxy URL {raw:?}"
            );
        }

        let env = HashMap::from([
            ("HTTP_PROXY", "proxy.corp:8080:8080".to_string()),
            ("HTTPS_PROXY", "proxy.corp:8080:8080".to_string()),
        ]);
        let cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let connect_err = connect_tunnel("example.com", 443, &cfg).await.unwrap_err();
        assert!(connect_err.to_string().contains("malformed"));

        let http_err = connect_and_write_http_request(
            "example.com",
            80,
            "GET",
            "http://example.com/",
            "/",
            "Host: example.com\r\n",
            &cfg,
        )
        .await
        .unwrap_err();
        assert!(http_err.to_string().contains("malformed"));
    }

    #[tokio::test]
    async fn https_proxy_scheme_is_rejected_instead_of_plaintext_downgrade() {
        let env = HashMap::from([(
            "HTTPS_PROXY",
            "https://alice:s3cr3t@127.0.0.1:1".to_string(),
        )]);
        let cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        assert!(matches!(
            cfg.route_for_connect("github.com", 443),
            UpstreamProxyTarget::UnsupportedScheme(s) if s == "https"
        ));

        let err = connect_tunnel("github.com", 443, &cfg).await.unwrap_err();
        assert!(
            err.to_string().contains("not supported"),
            "unexpected error: {err}"
        );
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

        assert!(matches!(
            cfg.route_for_connect("localhost", 443),
            UpstreamProxyTarget::Direct
        ));
        assert!(matches!(
            cfg.route_for_connect("api.corp.local", 443),
            UpstreamProxyTarget::Direct
        ));
        assert!(matches!(
            cfg.route_for_connect("corp.local", 443),
            UpstreamProxyTarget::Direct
        ));
        assert!(matches!(
            cfg.route_for_connect("internal.example", 8443),
            UpstreamProxyTarget::Direct
        ));
        assert!(matches!(
            cfg.route_for_connect("internal.example", 443),
            UpstreamProxyTarget::Http(_)
        ));
        assert!(matches!(
            cfg.route_for_connect("github.com", 443),
            UpstreamProxyTarget::Http(_)
        ));

        let wildcard_env =
            HashMap::from([("HTTPS_PROXY", "http://corp-proxy:8080"), ("NO_PROXY", "*")]);
        let wildcard_cfg =
            UpstreamProxyConfig::from_lookup(|k| wildcard_env.get(k).map(|v| (*v).to_string()));
        assert!(matches!(
            wildcard_cfg.route_for_connect("github.com", 443),
            UpstreamProxyTarget::Direct
        ));
    }

    #[test]
    fn single_request_framing_detects_bare_cr_smuggling_and_chunked() {
        assert_eq!(
            parse_single_request_body_framing("Host: example.com\r\n").unwrap(),
            RequestBodyFraming::Empty
        );
        assert_eq!(
            parse_single_request_body_framing("Content-Length: 42\r\n").unwrap(),
            RequestBodyFraming::ContentLength(42)
        );
        assert_eq!(
            parse_single_request_body_framing("Transfer-Encoding: chunked\r\n").unwrap(),
            RequestBodyFraming::Chunked
        );
        // Reject bare CR mid-line (request smuggling vector).
        assert!(
            parse_single_request_body_framing(
                "Content-Length: 100\r\nX-Tab: foo\rContent-Length: 5\r\n"
            )
            .is_err()
        );
        // Reject CL + TE smuggling.
        assert!(
            parse_single_request_body_framing(
                "Content-Length: 10\r\nTransfer-Encoding: chunked\r\n"
            )
            .is_err()
        );
        // Reject duplicate conflicting Content-Length.
        assert!(
            parse_single_request_body_framing("Content-Length: 5\r\nContent-Length: 10\r\n")
                .is_err()
        );
        // Reject duplicate identical Content-Length headers.
        assert!(
            parse_single_request_body_framing("Content-Length: 7\r\nContent-Length: 7\r\n")
                .is_err()
        );
        // Reject non-digit Content-Length values (signs, lists, empty).
        for bad in [
            "Content-Length: +7\r\n",
            "Content-Length: -7\r\n",
            "Content-Length: 7, 7\r\n",
            "Content-Length: \r\n",
        ] {
            assert!(
                parse_single_request_body_framing(bad).is_err(),
                "expected error for {bad:?}"
            );
            assert!(
                build_sanitized_headers("example.com", 80, bad, true).is_err(),
                "expected build_sanitized_headers error for {bad:?}"
            );
        }
        // Leading zeros parse to numeric length and are re-emitted canonically.
        assert_eq!(
            parse_single_request_body_framing("Content-Length: 0007\r\n").unwrap(),
            RequestBodyFraming::ContentLength(7)
        );
        assert_eq!(
            parse_single_request_body_framing("Content-Length: 000\r\n").unwrap(),
            RequestBodyFraming::Empty
        );
        let sanitized = build_sanitized_headers(
            "example.com",
            80,
            "Host: spoof.evil\r\nContent-Length: 0007\r\nX-Custom: ok\r\n",
            true,
        )
        .unwrap();
        assert!(sanitized.contains("Content-Length: 7\r\n"));
        assert!(!sanitized.contains("Content-Length: 0007"));
        assert_eq!(sanitized.matches("Content-Length:").count(), 1);
        let sanitized_zero =
            build_sanitized_headers("example.com", 80, "Content-Length: 000\r\n", false).unwrap();
        assert!(sanitized_zero.contains("Content-Length: 0\r\n"));
        assert!(!sanitized_zero.contains("Content-Length: 000"));
        let sanitized_none =
            build_sanitized_headers("example.com", 80, "X-Only: 1\r\n", false).unwrap();
        assert!(!sanitized_none.contains("Content-Length:"));
        // Reject non-chunked Transfer-Encoding.
        assert!(parse_single_request_body_framing("Transfer-Encoding: gzip, chunked\r\n").is_err());
    }

    #[tokio::test]
    async fn copy_single_chunked_body_stops_before_pipelined_request() {
        let wire = b"5\r\nhello\r\n0\r\n\r\nGET http://evil.example/ HTTP/1.1\r\n\r\n";
        let mut reader = std::io::Cursor::new(&wire[..]);
        let mut out = Vec::new();
        copy_single_chunked_body(&mut reader, &mut out)
            .await
            .unwrap();
        assert_eq!(out, b"5\r\nhello\r\n0\r\n\r\n");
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
    async fn connect_tunnel_error_does_not_leak_proxy_address() {
        // Bind and drop a listener to get an unused local port that refuses connections.
        let tmp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unused_addr = tmp.local_addr().unwrap();
        drop(tmp);

        let env = HashMap::from([("HTTPS_PROXY", format!("http://{unused_addr}"))]);
        let cfg = UpstreamProxyConfig::from_lookup(|k| env.get(k).cloned());

        let err = connect_tunnel("github.com", 443, &cfg).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            !msg.contains(&unused_addr.to_string()),
            "error message leaked proxy address: {msg}"
        );
    }

    #[tokio::test]
    async fn http_forward_chains_canonical_uri_with_close_headers() {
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
            assert!(lines.iter().any(|l| l.trim() == "Host: example.com"));
            assert!(lines.iter().any(|l| l.trim() == "Connection: close"));
            assert!(lines.iter().any(|l| l.trim() == "Proxy-Connection: close"));
            assert!(
                !lines
                    .iter()
                    .any(|l| l.to_ascii_lowercase().contains("keep-alive")),
                "keep-alive must be stripped: {lines:?}"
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
            "Host: spoofed.evil\r\nConnection: keep-alive\r\nProxy-Connection: keep-alive\r\n",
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

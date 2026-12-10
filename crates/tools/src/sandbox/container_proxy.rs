//! Proxy environment sanitization, DNS validation, and container build/run
//! network argument helpers (including Apple Container corporate proxy support).

use std::collections::HashSet;

use tracing::warn;

/// Standard proxy environment variables forwarded into container builds and runs.
pub(crate) const PROXY_ENV_KEYS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// Environment variable providing comma- or whitespace-separated DNS server IPs
/// for Apple Container builds and runs (e.g. `MOLTIS_SANDBOX_DNS=1.1.1.1,8.8.8.8`).
pub(crate) const SANDBOX_DNS_ENV: &str = "MOLTIS_SANDBOX_DNS";

/// Sanitize a proxy environment variable before forwarding it into container
/// builds or sandboxes so embedded host credentials (`user:pass@`) are never
/// leaked into container environment variables or image build history.
pub(crate) fn sanitize_proxy_env_value(key: &str, value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if key.eq_ignore_ascii_case("no_proxy") {
        return Some(trimmed.to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        warn!(
            key,
            "refusing to forward malformed proxy URL containing whitespace"
        );
        return None;
    }

    let had_scheme = trimmed.contains("://");
    let had_trailing_slash = trimmed.ends_with('/');
    let parse_input = if had_scheme {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };

    match url::Url::parse(&parse_input) {
        Ok(mut parsed) => {
            if !parsed.username().is_empty() || parsed.password().is_some() {
                warn!(
                    key,
                    "stripping embedded credentials from proxy URL before forwarding to container"
                );
                let _ = parsed.set_username("");
                let _ = parsed.set_password(None);
                let mut rendered = parsed.to_string();
                if !had_trailing_slash && rendered.ends_with('/') {
                    rendered.pop();
                }
                if !had_scheme {
                    rendered = rendered
                        .strip_prefix("http://")
                        .unwrap_or(&rendered)
                        .to_string();
                }
                return Some(rendered);
            }
            Some(trimmed.to_string())
        },
        Err(_) => {
            if trimmed.contains('@') {
                warn!(
                    key,
                    "refusing to forward unparseable proxy value containing '@' to container"
                );
                return None;
            }
            Some(trimmed.to_string())
        },
    }
}

/// Collect non-empty, credential-sanitized proxy environment variables using
/// the given lookup function.
pub(crate) fn collect_proxy_env_from(
    lookup: impl Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    PROXY_ENV_KEYS
        .iter()
        .filter_map(|key| {
            let raw = lookup(key)?;
            let sanitized = sanitize_proxy_env_value(key, &raw)?;
            Some(((*key).to_string(), sanitized))
        })
        .collect()
}

/// Collect non-empty proxy environment variables from the host process environment.
pub(crate) fn collect_host_proxy_env() -> Vec<(String, String)> {
    collect_proxy_env_from(|key| std::env::var(key).ok())
}

/// Parse and validate comma/whitespace-separated DNS server IP addresses.
///
/// Rejects malformed tokens, loopback addresses (`127.0.0.0/8`, `::1`), and
/// unspecified addresses (`0.0.0.0`, `::`) so container VMs never receive
/// broken host-loopback resolvers or injected CLI flags.
pub(crate) fn parse_sandbox_dns_servers(raw: &str) -> Vec<String> {
    let mut servers = Vec::new();
    let mut seen = HashSet::new();
    for token in raw.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed.parse::<std::net::IpAddr>() {
            Ok(ip) if !ip.is_loopback() && !ip.is_unspecified() => {
                let normalized = ip.to_string();
                if seen.insert(normalized.clone()) {
                    servers.push(normalized);
                }
            },
            Ok(ip) => {
                warn!(
                    dns = %ip,
                    "ignoring loopback/unspecified DNS server in {SANDBOX_DNS_ENV}"
                );
            },
            Err(_) => {
                warn!(
                    dns = trimmed,
                    "ignoring invalid DNS server IP in {SANDBOX_DNS_ENV}"
                );
            },
        }
    }
    servers
}

/// Read configured sandbox DNS server IPs from `MOLTIS_SANDBOX_DNS`.
pub(crate) fn collect_sandbox_dns_servers() -> Vec<String> {
    std::env::var(SANDBOX_DNS_ENV)
        .ok()
        .map(|raw| parse_sandbox_dns_servers(&raw))
        .unwrap_or_default()
}

/// Build `--build-arg` flags for proxy env vars and optional `--dns` flags
/// for container image builds.
pub(crate) fn container_build_proxy_args(
    proxy_env: &[(String, String)],
    dns_servers: &[String],
    include_dns: bool,
) -> Vec<String> {
    let mut args = Vec::new();
    for (key, value) in proxy_env {
        args.extend(["--build-arg".to_string(), format!("{key}={value}")]);
    }
    if include_dns {
        for dns in dns_servers {
            args.extend(["--dns".to_string(), dns.clone()]);
        }
    }
    args
}

/// Build argument vector for `<cli> build` with host proxy `--build-arg`
/// forwarding and, for Apple Container (`cli == "container"`), optional
/// `--dns` server flags.
pub(crate) fn container_build_args(
    cli: &str,
    tag: &str,
    dockerfile_path: &std::path::Path,
    context_dir: &std::path::Path,
    proxy_env: &[(String, String)],
    dns_servers: &[String],
) -> Vec<String> {
    let mut args = vec!["build".to_string()];
    args.extend(container_build_proxy_args(
        proxy_env,
        dns_servers,
        cli == "container",
    ));
    args.extend([
        "-t".to_string(),
        tag.to_string(),
        "-f".to_string(),
        dockerfile_path.display().to_string(),
        context_dir.display().to_string(),
    ]);
    args
}

/// Convenience wrapper that builds `<cli> build` args using the current host's
/// proxy environment variables and (for Apple Container) `MOLTIS_SANDBOX_DNS`.
pub(crate) fn host_container_build_args(
    cli: &str,
    tag: &str,
    dockerfile_path: &std::path::Path,
    context_dir: &std::path::Path,
) -> Vec<String> {
    let proxy_env = collect_host_proxy_env();
    let dns_servers = if cli == "container" {
        collect_sandbox_dns_servers()
    } else {
        Vec::new()
    };
    container_build_args(
        cli,
        tag,
        dockerfile_path,
        context_dir,
        &proxy_env,
        &dns_servers,
    )
}

/// Build argument vector for Podman BuildKit `--output type=docker,dest=...`
/// export builds with host proxy `--build-arg` forwarding.
pub(crate) fn podman_export_build_args(
    tag: &str,
    tar_path: &std::path::Path,
    dockerfile_path: &std::path::Path,
    context_dir: &std::path::Path,
    proxy_env: &[(String, String)],
) -> Vec<String> {
    let mut args = vec!["build".to_string()];
    args.extend(container_build_proxy_args(proxy_env, &[], false));
    args.extend([
        "--output".to_string(),
        format!("type=docker,dest={}", tar_path.display()),
        "-t".to_string(),
        tag.to_string(),
        "-f".to_string(),
        dockerfile_path.display().to_string(),
        context_dir.display().to_string(),
    ]);
    args
}

/// Convenience wrapper for Podman BuildKit export builds using host proxy env vars.
pub(crate) fn host_podman_export_build_args(
    tag: &str,
    tar_path: &std::path::Path,
    dockerfile_path: &std::path::Path,
    context_dir: &std::path::Path,
) -> Vec<String> {
    podman_export_build_args(
        tag,
        tar_path,
        dockerfile_path,
        context_dir,
        &collect_host_proxy_env(),
    )
}

/// Build shell `export` prefix routing traffic inside an Apple Container VM
/// through Moltis's host-side filtering proxy.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn apple_container_trusted_proxy_prefix(gateway: &str) -> String {
    let proxy_url = format!(
        "http://{gateway}:{}",
        moltis_network_filter::DEFAULT_PROXY_PORT
    );
    let escaped_proxy = proxy_url.replace('\'', "'\\''");
    let mut prefix = String::new();
    for key in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy"] {
        prefix.push_str(&format!("export {key}='{escaped_proxy}'; "));
    }
    let no_proxy = "localhost,127.0.0.1,::1";
    for key in ["NO_PROXY", "no_proxy"] {
        prefix.push_str(&format!("export {key}='{no_proxy}'; "));
    }
    prefix
}

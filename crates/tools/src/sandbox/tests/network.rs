#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;

#[test]
fn test_from_config_network_trusted_overrides_no_network() {
    let cfg = moltis_config::schema::SandboxConfig {
        no_network: true,
        network: "trusted".into(),
        ..Default::default()
    };
    let sc = SandboxConfig::from(&cfg);
    assert_eq!(sc.network, NetworkPolicy::Trusted);
}

#[test]
fn test_from_config_network_bypass_overrides_no_network() {
    let cfg = moltis_config::schema::SandboxConfig {
        no_network: true,
        network: "bypass".into(),
        ..Default::default()
    };
    let sc = SandboxConfig::from(&cfg);
    assert_eq!(sc.network, NetworkPolicy::Bypass);
}

#[test]
fn test_from_config_empty_network_defaults_to_trusted() {
    let cfg = moltis_config::schema::SandboxConfig {
        no_network: false,
        network: String::new(),
        ..Default::default()
    };
    let sc = SandboxConfig::from(&cfg);
    assert_eq!(sc.network, NetworkPolicy::Trusted);
}

#[test]
fn test_from_config_no_network_true_empty_network_is_blocked() {
    let cfg = moltis_config::schema::SandboxConfig {
        no_network: true,
        network: String::new(),
        ..Default::default()
    };
    let sc = SandboxConfig::from(&cfg);
    assert_eq!(sc.network, NetworkPolicy::Blocked);
}

#[test]
fn test_docker_network_run_args_blocked() {
    let config = SandboxConfig {
        network: NetworkPolicy::Blocked,
        ..Default::default()
    };
    let docker = DockerSandbox::new(config);
    assert_eq!(docker.network_run_args(), vec!["--network=none"]);
}

#[test]
fn test_docker_network_run_args_trusted() {
    let config = SandboxConfig {
        network: NetworkPolicy::Trusted,
        ..Default::default()
    };
    let docker = DockerSandbox::new(config);
    let args = docker.network_run_args();
    assert_eq!(args, vec!["--add-host=host.docker.internal:host-gateway"]);
}

#[test]
fn test_docker_network_run_args_bypass() {
    let config = SandboxConfig {
        network: NetworkPolicy::Bypass,
        ..Default::default()
    };
    let docker = DockerSandbox::new(config);
    assert!(docker.network_run_args().is_empty());
}

#[test]
fn test_docker_proxy_exec_env_args_trusted() {
    let config = SandboxConfig {
        network: NetworkPolicy::Trusted,
        ..Default::default()
    };
    let docker = DockerSandbox::new(config);
    let args = docker.proxy_exec_env_args();
    let expected_url = format!(
        "http://host.docker.internal:{}",
        moltis_network_filter::DEFAULT_PROXY_PORT
    );
    // Should contain -e pairs for HTTP_PROXY, http_proxy, HTTPS_PROXY, https_proxy,
    // NO_PROXY, no_proxy (6 keys x 2 args each = 12 args).
    assert_eq!(args.len(), 12);
    assert!(args.contains(&format!("HTTP_PROXY={expected_url}")));
    assert!(args.contains(&format!("https_proxy={expected_url}")));
    assert!(args.contains(&"NO_PROXY=localhost,127.0.0.1,::1".to_string()));
    assert!(args.contains(&"no_proxy=localhost,127.0.0.1,::1".to_string()));
}

#[test]
fn test_docker_proxy_exec_env_args_blocked() {
    let config = SandboxConfig {
        network: NetworkPolicy::Blocked,
        ..Default::default()
    };
    let docker = DockerSandbox::new(config);
    assert!(docker.proxy_exec_env_args().is_empty());
}

#[test]
fn test_docker_proxy_exec_env_args_bypass() {
    let config = SandboxConfig {
        network: NetworkPolicy::Bypass,
        ..Default::default()
    };
    let docker = DockerSandbox::new(config);
    assert!(docker.proxy_exec_env_args().is_empty());
}

#[test]
fn test_docker_resolve_host_gateway_always_returns_host_gateway() {
    let config = SandboxConfig {
        network: NetworkPolicy::Trusted,
        ..Default::default()
    };
    let docker = DockerSandbox::new(config);
    // Docker always uses the host-gateway token regardless of version.
    assert_eq!(docker.resolve_host_gateway(), "host-gateway");
}

#[test]
fn test_podman_network_run_args_trusted_contains_add_host() {
    let config = SandboxConfig {
        network: NetworkPolicy::Trusted,
        ..Default::default()
    };
    let podman = DockerSandbox::podman(config);
    let args = podman.network_run_args();
    // The exact IP depends on the host environment (Podman version and
    // rootless/rootful mode), but the flag must always start with
    // `--add-host=host.docker.internal:`.
    assert_eq!(args.len(), 1);
    assert!(
        args[0].starts_with("--add-host=host.docker.internal:"),
        "unexpected arg: {}",
        args[0],
    );
}

#[cfg(target_os = "macos")]
#[test]
fn test_apple_container_proxy_prefix_trusted() {
    // Build the same prefix that exec() would build for Trusted mode,
    // but using the helper logic directly.
    let gateway = "192.168.64.1";
    let proxy_url = format!(
        "http://{}:{}",
        gateway,
        moltis_network_filter::DEFAULT_PROXY_PORT
    );
    let mut prefix = String::new();
    let escaped_proxy = proxy_url.replace('\'', "'\\''");
    for key in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy"] {
        prefix.push_str(&format!("export {key}='{escaped_proxy}'; "));
    }
    for key in ["NO_PROXY", "no_proxy"] {
        prefix.push_str(&format!("export {key}='localhost,127.0.0.1,::1'; "));
    }

    assert!(prefix.contains("export HTTP_PROXY="));
    assert!(prefix.contains("export https_proxy="));
    assert!(prefix.contains(&format!(":{}", moltis_network_filter::DEFAULT_PROXY_PORT)));
    assert!(prefix.contains("export NO_PROXY='localhost,127.0.0.1,::1'"));
}

#[test]
fn test_collect_proxy_env_from_preserves_upper_and_lowercase_variants() {
    let vars = std::collections::HashMap::from([
        ("HTTP_PROXY", "http://corp-proxy:8080"),
        ("https_proxy", " http://corp-proxy:8443 "),
        ("NO_PROXY", "localhost,127.0.0.1,.corp.local"),
        ("http_proxy", "   "),
    ]);
    let collected = collect_proxy_env_from(|key| vars.get(key).map(|v| (*v).to_string()));
    assert_eq!(collected, vec![
        (
            "HTTP_PROXY".to_string(),
            "http://corp-proxy:8080".to_string()
        ),
        (
            "NO_PROXY".to_string(),
            "localhost,127.0.0.1,.corp.local".to_string()
        ),
        (
            "https_proxy".to_string(),
            "http://corp-proxy:8443".to_string()
        ),
    ]);
}

#[test]
fn test_collect_proxy_env_from_strips_embedded_credentials() {
    let vars = std::collections::HashMap::from([
        ("HTTP_PROXY", "http://alice:s3cr3t@corp-proxy:8080"),
        ("HTTPS_PROXY", "https://bob:p%40ss@corp-proxy:8443"),
        ("http_proxy", "charlie:topsecret@corp-proxy:3128"),
        ("https_proxy", "not a valid url with user:pass@host"),
        ("NO_PROXY", "localhost,127.0.0.1"),
    ]);
    let collected = collect_proxy_env_from(|key| vars.get(key).map(|v| (*v).to_string()));
    assert_eq!(collected, vec![
        (
            "HTTP_PROXY".to_string(),
            "http://corp-proxy:8080".to_string()
        ),
        (
            "HTTPS_PROXY".to_string(),
            "https://corp-proxy:8443".to_string()
        ),
        ("NO_PROXY".to_string(), "localhost,127.0.0.1".to_string()),
        ("http_proxy".to_string(), "corp-proxy:3128".to_string()),
    ]);
    for (_, val) in &collected {
        assert!(!val.contains("s3cr3t"));
        assert!(!val.contains("topsecret"));
        assert!(!val.contains("p%40ss"));
        assert!(!val.contains('@'));
    }
}

#[test]
fn test_parse_sandbox_dns_servers_filters_invalid_and_loopback() {
    let parsed = parse_sandbox_dns_servers(
        "1.1.1.1, 8.8.8.8 127.0.0.1 ::1 0.0.0.0 --bad-flag 1.1.1.1 2606:4700:4700::1111",
    );
    assert_eq!(parsed, vec![
        "1.1.1.1".to_string(),
        "8.8.8.8".to_string(),
        "2606:4700:4700::1111".to_string(),
    ]);
}

#[test]
fn test_apple_container_build_args_include_proxy_and_dns() {
    let proxy_env = vec![
        ("HTTP_PROXY".to_string(), "http://proxy:8080".to_string()),
        ("https_proxy".to_string(), "http://proxy:8443".to_string()),
        ("NO_PROXY".to_string(), "localhost,127.0.0.1".to_string()),
    ];
    let dns = vec!["1.1.1.1".to_string(), "8.8.8.8".to_string()];
    let args = container_build_args(
        "container",
        "moltis-sandbox:abc",
        std::path::Path::new("/tmp/Dockerfile"),
        std::path::Path::new("/tmp"),
        &proxy_env,
        &dns,
    );
    assert_eq!(args, vec![
        "build",
        "--build-arg",
        "HTTP_PROXY=http://proxy:8080",
        "--build-arg",
        "https_proxy=http://proxy:8443",
        "--build-arg",
        "NO_PROXY=localhost,127.0.0.1",
        "--dns",
        "1.1.1.1",
        "--dns",
        "8.8.8.8",
        "-t",
        "moltis-sandbox:abc",
        "-f",
        "/tmp/Dockerfile",
        "/tmp",
    ]);
}

#[test]
fn test_container_build_args_forward_proxy_without_dns_flag() {
    let proxy_env = vec![
        ("HTTPS_PROXY".to_string(), "http://proxy:8443".to_string()),
        ("no_proxy".to_string(), "localhost".to_string()),
    ];
    let args = container_build_args(
        "docker",
        "moltis-sandbox:xyz",
        std::path::Path::new("/tmp/Dockerfile"),
        std::path::Path::new("/tmp"),
        &proxy_env,
        &["1.1.1.1".to_string()],
    );
    assert_eq!(args, vec![
        "build",
        "--build-arg",
        "HTTPS_PROXY=http://proxy:8443",
        "--build-arg",
        "no_proxy=localhost",
        "-t",
        "moltis-sandbox:xyz",
        "-f",
        "/tmp/Dockerfile",
        "/tmp",
    ]);
}

#[test]
fn test_apple_container_run_args_with_network_injects_proxy_and_dns() {
    let proxy_env = vec![
        ("HTTP_PROXY".to_string(), "http://proxy:8080".to_string()),
        ("HTTPS_PROXY".to_string(), "http://proxy:8443".to_string()),
        ("NO_PROXY".to_string(), "localhost,127.0.0.1".to_string()),
    ];
    let dns = vec!["10.0.0.53".to_string()];
    let args = apple_container_run_args_with_network(
        "moltis-sandbox-test",
        "ubuntu:25.10",
        Some("UTC"),
        &[],
        &ResourceLimits::default(),
        &proxy_env,
        &dns,
    )
    .unwrap();

    assert!(
        args.windows(2)
            .any(|w| w == ["-e", "HTTP_PROXY=http://proxy:8080"])
    );
    assert!(
        args.windows(2)
            .any(|w| w == ["-e", "HTTPS_PROXY=http://proxy:8443"])
    );
    assert!(
        args.windows(2)
            .any(|w| w == ["-e", "NO_PROXY=localhost,127.0.0.1"])
    );
    assert!(args.windows(2).any(|w| w == ["--dns", "10.0.0.53"]));
}

#[test]
fn test_is_dns_resolution_error_matches_apt_and_curl_failures() {
    assert!(is_dns_resolution_error(
        "W: Failed to fetch http://ports.ubuntu.com/InRelease  Temporary failure resolving 'ports.ubuntu.com'"
    ));
    assert!(is_dns_resolution_error(
        "curl: (6) Could not resolve host: github.com"
    ));
    assert!(!is_dns_resolution_error("permission denied"));
}

#[test]
fn test_provision_packages_shell_command_includes_trusted_proxy_prefix() {
    let prefix = apple_container_trusted_proxy_prefix("192.168.64.1");
    let cmd = provision_packages_shell_command(&["curl".into(), "git".into()], Some(&prefix));
    assert!(cmd.contains("export HTTP_PROXY='http://192.168.64.1:"));
    assert!(cmd.contains("export https_proxy='http://192.168.64.1:"));
    assert!(cmd.ends_with("apt-get update -qq && apt-get install -y -qq curl git"));

    let plain = provision_packages_shell_command(&["curl".into()], None);
    assert_eq!(plain, "apt-get update -qq && apt-get install -y -qq curl");
}

use super::*;

#[test]
fn auth_disabled_non_localhost_warned() {
    let toml = r#"
[server]
bind = "0.0.0.0"

[auth]
disabled = true
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "auth");
    assert!(
        warning.is_some(),
        "expected security warning for auth disabled + non-localhost"
    );
}

#[test]
fn auth_disabled_localhost_not_warned() {
    let toml = r#"
[server]
bind = "127.0.0.1"

[auth]
disabled = true
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "auth");
    assert!(
        warning.is_none(),
        "should not warn about auth disabled on localhost"
    );
}

#[test]
fn tls_cert_without_key_is_error() {
    let toml = r#"
[tls]
cert_path = "/path/to/cert.pem"
"#;
    let result = validate_toml_str(toml);
    let error = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Error && d.path == "tls" && d.message.contains("key_path")
    });
    assert!(
        error.is_some(),
        "expected error for cert_path without key_path, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn tls_key_without_cert_is_error() {
    let toml = r#"
[tls]
key_path = "/path/to/key.pem"
"#;
    let result = validate_toml_str(toml);
    let error = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Error && d.path == "tls" && d.message.contains("cert_path")
    });
    assert!(
        error.is_some(),
        "expected error for key_path without cert_path"
    );
}

#[test]
fn tls_public_ip_accepts_ip_address() {
    let toml = r#"
[tls]
public_ip = "203.0.113.10"
"#;
    let result = validate_toml_str(toml);
    assert!(
        result.diagnostics.iter().all(|d| d.path != "tls.public_ip"),
        "expected no public_ip diagnostics, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn tls_public_ip_rejects_dns_name() {
    let toml = r#"
[tls]
public_ip = "chat.example.com"
"#;
    let result = validate_toml_str(toml);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.severity == Severity::Error && d.path == "tls.public_ip");
    assert!(
        error.is_some(),
        "expected error for non-IP public_ip, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn tls_public_ip_warns_for_loopback_or_unspecified_address() {
    for public_ip in ["127.0.0.1", "::1", "0.0.0.0", "::"] {
        let toml = format!(
            r#"
[tls]
public_ip = "{public_ip}"
"#
        );
        let result = validate_toml_str(&toml);
        let warning = result.diagnostics.iter().find(|d| {
            d.severity == Severity::Warning
                && d.path == "tls.public_ip"
                && d.message.contains("loopback or unspecified")
        });
        assert!(
            warning.is_some(),
            "expected warning for {public_ip}, got: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn tls_public_ip_warns_with_custom_cert_paths() {
    let toml = r#"
[tls]
cert_path = "/path/to/cert.pem"
key_path = "/path/to/key.pem"
public_ip = "203.0.113.10"
"#;
    let result = validate_toml_str(toml);
    let warning = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Warning
            && d.path == "tls.public_ip"
            && d.message.contains("has no effect")
    });
    assert!(
        warning.is_some(),
        "expected warning for public_ip with custom certs, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn unknown_tailscale_mode_warned() {
    let toml = r#"
[tailscale]
mode = "tunnel"
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.path == "tailscale.mode");
    assert!(
        warning.is_some(),
        "expected warning for unknown tailscale mode 'tunnel'"
    );
}

#[test]
fn netbird_fields_are_recognized() {
    let toml = r#"
[netbird]
mode = "serve"
"#;
    let result = validate_toml_str(toml);
    let unknown = result
        .diagnostics
        .iter()
        .find(|d| d.category == "unknown-field" && d.path.starts_with("netbird."));
    assert!(
        unknown.is_none(),
        "netbird fields should be recognized, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn unknown_netbird_mode_warned() {
    let toml = r#"
[netbird]
mode = "funnel"
"#;
    let result = validate_toml_str(toml);
    let warning = result.diagnostics.iter().find(|d| d.path == "netbird.mode");
    assert!(
        warning.is_some(),
        "expected warning for unknown netbird mode 'funnel', got: {:?}",
        result.diagnostics
    );
}

#[test]
fn netbird_serve_auth_disabled_warned() {
    let toml = r#"
[auth]
disabled = true

[netbird]
mode = "serve"
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "netbird.mode");
    assert!(
        warning.is_some(),
        "expected security warning for NetBird serve mode with disabled auth, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn ngrok_fields_are_recognized() {
    let toml = r#"
[ngrok]
enabled = true
authtoken = "secret"
domain = "team-gateway.ngrok.app"
"#;
    let result = validate_toml_str(toml);
    let unknown = result
        .diagnostics
        .iter()
        .find(|d| d.category == "unknown-field" && d.path.starts_with("ngrok."));
    assert!(
        unknown.is_none(),
        "ngrok fields should be recognized, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn cloudflare_tunnel_fields_are_recognized() {
    let toml = r#"
[cloudflare_tunnel]
enabled = true
token = "secret"
hostname = "moltis.example.com"
"#;
    let result = validate_toml_str(toml);
    let unknown = result
        .diagnostics
        .iter()
        .find(|d| d.category == "unknown-field" && d.path.starts_with("cloudflare_tunnel."));
    assert!(
        unknown.is_none(),
        "cloudflare_tunnel fields should be recognized, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn cloudflare_tunnel_auth_disabled_warned() {
    let toml = r#"
[auth]
disabled = true

[cloudflare_tunnel]
enabled = true
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "cloudflare_tunnel.enabled");
    assert!(
        warning.is_some(),
        "expected security warning for Cloudflare Tunnel with disabled auth, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn external_url_bad_scheme_is_error() {
    let toml = r#"
[server]
external_url = "ftp://moltis.example.com"
"#;
    let result = validate_toml_str(toml);
    let error = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Error
            && d.path == "server.external_url"
            && d.message.contains("http://")
    });
    assert!(
        error.is_some(),
        "expected error for bad scheme, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn external_url_trailing_slash_is_warning() {
    let toml = r#"
[server]
external_url = "https://moltis.example.com/"
"#;
    let result = validate_toml_str(toml);
    let warning = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Warning
            && d.path == "server.external_url"
            && d.message.contains("trailing slash")
    });
    assert!(
        warning.is_some(),
        "expected warning for trailing slash, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn external_url_valid_https_no_diagnostics() {
    let toml = r#"
[server]
external_url = "https://moltis.example.com"
"#;
    let result = validate_toml_str(toml);
    let issues: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.path == "server.external_url")
        .collect();
    assert!(
        issues.is_empty(),
        "valid https external_url should produce no diagnostics, got: {issues:?}"
    );
}

#[test]
fn external_url_valid_http_no_diagnostics() {
    let toml = r#"
[server]
external_url = "http://moltis.local:8080"
"#;
    let result = validate_toml_str(toml);
    let issues: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.path == "server.external_url")
        .collect();
    assert!(
        issues.is_empty(),
        "valid http external_url should produce no diagnostics, got: {issues:?}"
    );
}

#[test]
fn trusted_proxies_invalid_entry_is_error() {
    let toml = r#"
[server]
trusted_proxies = ["127.0.0.1", "not-a-cidr"]
"#;
    let result = validate_toml_str(toml);
    let err = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Error
            && d.category == "invalid-value"
            && d.path == "server.trusted_proxies"
    });
    assert!(
        err.is_some(),
        "invalid trusted_proxies entry should be an error, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn trusted_proxies_valid_entries_no_diagnostics() {
    let toml = r#"
[server]
trusted_proxies = ["127.0.0.1", "10.0.0.0/8", "::1"]
"#;
    let result = validate_toml_str(toml);
    let issues: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.path == "server.trusted_proxies")
        .collect();
    assert!(
        issues.is_empty(),
        "valid trusted_proxies should produce no diagnostics, got: {issues:?}"
    );
}

#[test]
fn plaintext_provider_api_key_warned() {
    let toml = r#"
[providers.anthropic]
api_key = "sk-ant-real-key-here"
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "providers.anthropic.api_key");
    assert!(
        warning.is_some(),
        "expected security warning for plaintext API key, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn env_var_provider_api_key_not_warned() {
    let toml = r#"
[providers.anthropic]
api_key = "${ANTHROPIC_API_KEY}"
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "providers.anthropic.api_key");
    assert!(
        warning.is_none(),
        "env var substitution should not trigger plaintext warning, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn env_var_no_braces_not_warned() {
    let toml = r#"
[providers.openai]
api_key = "$OPENAI_API_KEY"
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "providers.openai.api_key");
    assert!(
        warning.is_none(),
        "$VAR syntax should not trigger plaintext warning, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn plaintext_voice_api_key_warned() {
    let toml = r#"
[voice.tts.elevenlabs]
api_key = "el-real-key"
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "voice.tts.elevenlabs.api_key");
    assert!(
        warning.is_some(),
        "expected security warning for plaintext voice API key, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn tls_disabled_non_localhost_warned() {
    let toml = r#"
[server]
bind = "0.0.0.0"

[tls]
enabled = false
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "tls");
    assert!(
        warning.is_some(),
        "expected security warning for TLS disabled + non-localhost"
    );
}

#[test]
fn exec_and_sandbox_hardening_fields_recognized_without_unknown_warnings() {
    let toml = r#"
[tools.exec]
strict_allowlist = true
allowlist = ["git"]
fs_deny_paths = ["/data/secrets/**", "**/.env*"]
on_opaque = "deny"

[tools.exec.sandbox]
backend = "restricted-host"
fs_allow_paths = ["/data/workspace"]
"#;
    let result = validate_toml_str(toml);
    let tool_diags: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity != Severity::Info || d.path.starts_with("tools."))
        .collect();
    assert!(
        tool_diags.is_empty(),
        "expected valid hardening config to produce no warnings/errors, got: {tool_diags:?}"
    );
}

#[test]
fn webhooks_allow_unauthenticated_emits_security_warning() {
    let toml = r#"
[webhooks]
allow_unauthenticated = true
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.category == "security" && d.path == "webhooks.allow_unauthenticated");
    assert!(
        warning.is_some(),
        "expected security warning for webhooks.allow_unauthenticated, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn exec_fs_deny_and_landlock_relative_paths_warned() {
    let toml = r#"
[tools.exec]
strict_allowlist = true
approval_mode = "never"
fs_deny_paths = ["relative/secret"]

[tools.exec.sandbox]
backend = "docker"
fs_allow_paths = ["relative/work"]
"#;
    let result = validate_toml_str(toml);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.path == "tools.exec.fs_deny_paths[0]")
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.path == "tools.exec.sandbox.fs_allow_paths[0]")
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.path == "tools.exec.sandbox.fs_allow_paths")
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.path == "tools.exec.strict_allowlist")
    );
}

#[test]
fn exec_fs_deny_invalid_glob_is_error() {
    let toml = r#"
[tools.exec]
fs_deny_paths = ["/data/secrets/**", "/bad/[unclosed"]
"#;
    let result = validate_toml_str(toml);
    let err = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Error
            && d.path == "tools.exec.fs_deny_paths[1]"
            && d.message.contains("invalid glob")
    });
    assert!(
        err.is_some(),
        "expected Error diagnostic for invalid glob in tools.exec.fs_deny_paths, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn cgroup_backend_with_fs_allow_paths_is_error() {
    let toml = r#"
[tools.exec.sandbox]
backend = "cgroup"
fs_allow_paths = ["/tmp/work"]
"#;
    let result = validate_toml_str(toml);
    let err = result.diagnostics.iter().find(|d| {
        d.severity == Severity::Error
            && d.path == "tools.exec.sandbox.fs_allow_paths"
            && d.message.contains("cgroup")
    });
    assert!(
        err.is_some(),
        "expected Error diagnostic for backend=cgroup with fs_allow_paths, got: {:?}",
        result.diagnostics
    );
}

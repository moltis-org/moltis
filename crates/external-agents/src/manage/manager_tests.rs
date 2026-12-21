#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use super::*;

struct Fixture {
    _home: tempfile::TempDir,
    _data: tempfile::TempDir,
    bin: PathBuf,
    manager: AgentManager,
}

fn fixture_with_ttl(auth_ttl: Duration) -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let bin = home.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let search_path = std::env::join_paths([
        bin.clone(),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ])
    .unwrap();
    let host = AgentHost {
        home: Some(home.path().to_path_buf()),
        data_dir: data.path().to_path_buf(),
        search_path,
        inherit_env: false,
    };
    Fixture {
        _home: home,
        _data: data,
        bin,
        manager: AgentManager::with_timeouts(host, Duration::from_secs(30), auth_ttl),
    }
}

fn fixture() -> Fixture {
    fixture_with_ttl(Duration::from_secs(60))
}

#[cfg(unix)]
fn write_exe(dir: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

async fn wait_for(
    manager: &AgentManager,
    agent: AgentId,
    done: impl Fn(&ManagedAgent) -> bool,
) -> ManagedAgent {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let snapshot = manager.agent(agent).await;
        if done(&snapshot) {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "timed out: {snapshot:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn catalog_lists_every_identity_with_wire_shape() {
    let fx = fixture();
    let agents = fx.manager.catalog().await;
    assert_eq!(agents.len(), AgentId::ALL.len());
    assert!(
        agents
            .iter()
            .all(|a| !a.installed && !a.authenticated && a.auth.is_none())
    );

    assert_eq!(agents[0].id, AgentId::Codex);
    let claude = serde_json::to_value(&agents[1]).unwrap();
    assert_eq!(claude["membership"], "Claude Pro/Max");
    assert_eq!(claude["id"], "claude");
    assert_eq!(claude["name"], "Claude");
    assert_eq!(
        claude["kinds"],
        serde_json::json!(["acp-claude", "claude-code"])
    );
    assert_eq!(claude["installed"], false);
    assert_eq!(claude["installable"], cfg!(unix));
    assert_eq!(claude["authenticated"], false);
    assert!(
        claude["loginHint"]
            .as_str()
            .unwrap()
            .contains("claude auth login")
    );
    assert_eq!(claude["install"], serde_json::json!({"state": "idle"}));
    assert_eq!(claude["authMethods"][0]["id"], "oauth");
    assert_eq!(claude["authMethods"][0]["kind"], "oauth");
    assert_eq!(claude["authMethods"][1]["kind"], "api_key");
    assert!(claude.get("auth").is_none());
    assert!(claude.get("version").is_none());

    let gemini =
        serde_json::to_value(agents.iter().find(|a| a.id == AgentId::Gemini).unwrap()).unwrap();
    assert!(gemini["membership"].is_null());
    let agy = agents
        .iter()
        .find(|a| a.id == AgentId::Antigravity)
        .unwrap();
    assert_eq!(agy.membership.as_deref(), Some("Google AI Pro/Ultra"));
    assert!(!agy.installable);
    assert_eq!(agy.kinds, [AgentTransportKind::AcpAntigravity]);

    let kiro = agents.iter().find(|a| a.id == AgentId::Kiro).unwrap();
    assert!(!kiro.installable);
    assert!(kiro.auth_methods.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn installed_requires_every_program_and_reports_version() {
    let fx = fixture();
    write_exe(&fx.bin, "claude", "echo '2.1.332 (Claude Code)'");
    assert!(!fx.manager.agent(AgentId::Claude).await.installed);
    write_exe(&fx.bin, "claude-agent-acp", "exit 0");
    let claude = fx.manager.agent(AgentId::Claude).await;
    assert!(claude.installed);
    assert_eq!(claude.version.as_deref(), Some("2.1.332"));
}

#[tokio::test]
async fn api_key_sign_in_saves_private_key_and_notifies() {
    let fx = fixture();
    let mut changes = fx.manager.subscribe();

    let started = fx
        .manager
        .start_auth(AgentId::Claude, "api_key")
        .await
        .unwrap();
    match started.auth.unwrap() {
        AuthState::InProgress {
            expects_code,
            code_label,
            method_id,
            ..
        } => {
            assert!(expects_code);
            assert_eq!(method_id, "api_key");
            assert_eq!(code_label.as_deref(), Some("ANTHROPIC_API_KEY"));
        },
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(changes.recv().await.unwrap(), AgentId::Claude);

    let invalid = fx
        .manager
        .submit_auth(AgentId::Claude, SecretString::new("bad key".into()))
        .await;
    assert!(matches!(invalid, Err(ManageError::InvalidApiKey)));
    assert!(
        fx.manager
            .agent(AgentId::Claude)
            .await
            .auth
            .unwrap()
            .is_in_progress()
    );

    let done = fx
        .manager
        .submit_auth(AgentId::Claude, SecretString::new("sk-ant-test".into()))
        .await
        .unwrap();
    assert_eq!(done.auth, Some(AuthState::Succeeded));
    assert!(done.authenticated);
    assert_eq!(changes.recv().await.unwrap(), AgentId::Claude);

    for kind in [
        AgentTransportKind::AcpClaude,
        AgentTransportKind::ClaudeCode,
    ] {
        let env = fx.manager.saved_env_for_kind(kind).await;
        assert_eq!(env.names(), ["ANTHROPIC_API_KEY"]);
        assert_eq!(env.into_pairs()[0].1.expose_secret(), "sk-ant-test");
    }
    assert!(
        fx.manager
            .saved_env_for_kind(AgentTransportKind::AcpCodex)
            .await
            .is_empty()
    );
    assert!(
        fx.manager
            .saved_env_for_kind(AgentTransportKind::Acp)
            .await
            .is_empty()
    );

    // A finished flow no longer accepts codes.
    let again = fx
        .manager
        .submit_auth(AgentId::Claude, SecretString::new("sk-ant-other".into()))
        .await;
    assert!(matches!(again, Err(ManageError::NoActiveAuth)));
}

#[tokio::test]
async fn rejects_unknown_methods_and_missing_sessions() {
    let fx = fixture();
    assert!(matches!(
        fx.manager.start_auth(AgentId::Pi, "oauth").await,
        Err(ManageError::UnsupportedMethod)
    ));
    assert!(matches!(
        fx.manager.start_auth(AgentId::Claude, "../../bin/sh").await,
        Err(ManageError::UnsupportedMethod)
    ));
    assert!(matches!(
        fx.manager
            .submit_auth(AgentId::Codex, SecretString::new("x".into()))
            .await,
        Err(ManageError::NoActiveAuth)
    ));
    assert!(matches!(
        fx.manager.start_install(AgentId::Kiro),
        Err(ManageError::CannotInstall(_))
    ));
}

#[tokio::test]
async fn cli_sign_in_fails_clearly_when_not_installed() {
    let fx = fixture();
    let agent = fx
        .manager
        .start_auth(AgentId::Codex, "device_auth")
        .await
        .unwrap();
    match agent.auth.unwrap() {
        AuthState::Failed { message } => assert!(message.contains("not installed"), "{message}"),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn cancel_removes_flow_and_notifies() {
    let fx = fixture();
    fx.manager
        .start_auth(AgentId::Gemini, "api_key")
        .await
        .unwrap();
    let mut changes = fx.manager.subscribe();
    fx.manager.cancel_auth(AgentId::Gemini);
    assert_eq!(changes.recv().await.unwrap(), AgentId::Gemini);
    assert!(fx.manager.agent(AgentId::Gemini).await.auth.is_none());
    // Cancelling again is a no-op.
    fx.manager.cancel_auth(AgentId::Gemini);
}

#[tokio::test]
async fn expired_flows_are_purged() {
    let fx = fixture_with_ttl(Duration::ZERO);
    fx.manager
        .start_auth(AgentId::Kimi, "api_key")
        .await
        .unwrap();
    assert!(fx.manager.agent(AgentId::Kimi).await.auth.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn cli_device_flow_surfaces_allowlisted_url_and_code_then_succeeds() {
    let fx = fixture();
    write_exe(
        &fx.bin,
        "codex",
        "echo 'Phishy https://evil.example/device'\necho 'Open https://auth.openai.com/codex/device'\necho 'Enter code WDJB-MJHT'\nsleep 1\nexit 0",
    );
    fx.manager
        .start_auth(AgentId::Codex, "device_auth")
        .await
        .unwrap();
    let progress = wait_for(&fx.manager, AgentId::Codex, |a| {
        matches!(
            &a.auth,
            Some(AuthState::InProgress {
                user_code: Some(_),
                ..
            }) | Some(AuthState::Succeeded)
        )
    })
    .await;
    if let Some(AuthState::InProgress { url, user_code, .. }) = progress.auth {
        assert_eq!(url.as_deref(), Some("https://auth.openai.com/codex/device"));
        assert_eq!(user_code.as_deref(), Some("WDJB-MJHT"));
    }
    wait_for(&fx.manager, AgentId::Codex, |a| {
        a.auth == Some(AuthState::Succeeded)
    })
    .await;
}

#[cfg(unix)]
#[tokio::test]
async fn cli_oauth_flow_forwards_pasted_code() {
    let fx = fixture();
    let got = fx.bin.join("got-code");
    write_exe(
        &fx.bin,
        "claude",
        &format!(
            "echo 'Browse to https://claude.ai/oauth/authorize?code=true'\necho 'Paste code here if prompted >'\nread code\nprintf '%s' \"$code\" > '{}'",
            got.display()
        ),
    );
    fx.manager
        .start_auth(AgentId::Claude, "oauth")
        .await
        .unwrap();
    let ready = wait_for(&fx.manager, AgentId::Claude, |a| {
        matches!(
            &a.auth,
            Some(AuthState::InProgress {
                expects_code: true,
                url: Some(_),
                ..
            })
        )
    })
    .await;
    if let Some(AuthState::InProgress { code_label, .. }) = ready.auth {
        assert_eq!(code_label.as_deref(), Some(CODE_LABEL));
    }
    fx.manager
        .submit_auth(AgentId::Claude, SecretString::new("abc#def".into()))
        .await
        .unwrap();
    wait_for(&fx.manager, AgentId::Claude, |a| {
        a.auth == Some(AuthState::Succeeded)
    })
    .await;
    assert_eq!(std::fs::read_to_string(got).unwrap(), "abc#def");
}

#[cfg(unix)]
#[tokio::test]
async fn cli_rejects_code_until_prompted_and_rejects_non_code_text() {
    let fx = fixture();
    // Device flow: the CLI never asks for a code, so nothing may be piped in.
    write_exe(
        &fx.bin,
        "codex",
        "echo 'Open https://auth.openai.com/codex/device'\necho 'Enter code WDJB-MJHT'\nsleep 5\nexit 0",
    );
    fx.manager
        .start_auth(AgentId::Codex, "device_auth")
        .await
        .unwrap();
    wait_for(&fx.manager, AgentId::Codex, |a| {
        matches!(
            &a.auth,
            Some(AuthState::InProgress {
                user_code: Some(_),
                ..
            })
        )
    })
    .await;
    let err = fx
        .manager
        .submit_auth(AgentId::Codex, SecretString::new("abc".into()))
        .await
        .unwrap_err();
    assert!(matches!(err, ManageError::CodeNotExpected), "{err:?}");

    // OAuth flow that prompts: free-form text with spaces or control
    // characters is refused before it reaches the CLI.
    write_exe(
        &fx.bin,
        "claude",
        "echo 'Browse to https://claude.ai/oauth/authorize?code=true'\necho 'Paste code here if prompted >'\nread code\nsleep 5",
    );
    fx.manager
        .start_auth(AgentId::Claude, "oauth")
        .await
        .unwrap();
    wait_for(&fx.manager, AgentId::Claude, |a| {
        a.auth.as_ref().is_some_and(AuthState::expects_code)
    })
    .await;
    for bad in ["run rm -rf /", "abc\u{1b}[A", "abc\tdef", "ab`id`"] {
        let err = fx
            .manager
            .submit_auth(AgentId::Claude, SecretString::new(bad.into()))
            .await
            .unwrap_err();
        assert!(matches!(err, ManageError::InvalidCode), "{bad:?}: {err:?}");
    }
}

#[test]
fn auth_code_charset_accepts_codes_and_callback_urls_only() {
    for good in [
        "abc#def",
        "WDJB-MJHT",
        "http://localhost:1455/auth/callback?code=ac_1.x-Y_z&state=s%2Fq",
    ] {
        assert!(is_valid_auth_code(good), "{good}");
    }
    for bad in [
        "",
        "two words",
        "line\nbreak",
        "ctl\u{7}",
        "tick`",
        "dollar\"quote",
        "é",
    ] {
        assert!(!is_valid_auth_code(bad), "{bad:?}");
    }
    assert!(!is_valid_auth_code(&"a".repeat(MAX_AUTH_CODE_BYTES + 1)));
}

#[test]
fn gemini_offers_no_interactive_cli_sign_in() {
    assert!(AgentId::Gemini.login_spec("oauth").is_none());
    assert!(
        AgentId::Gemini
            .auth_methods()
            .iter()
            .all(|method| method.kind == AuthMethodKind::ApiKey)
    );
}

#[test]
fn parse_version_prefers_version_tokens() {
    assert_eq!(
        parse_version("2.1.332 (Claude Code)\n").as_deref(),
        Some("2.1.332")
    );
    assert_eq!(
        parse_version("codex-cli 0.174.0").as_deref(),
        Some("0.174.0")
    );
    assert_eq!(
        parse_version("\n\x1b[1mv1.2.3\x1b[0m").as_deref(),
        Some("v1.2.3")
    );
    assert_eq!(parse_version("weird").as_deref(), Some("weird"));
    assert_eq!(parse_version(""), None);
    let long = "x".repeat(500);
    assert_eq!(parse_version(&long).unwrap().len(), MAX_VERSION_BYTES);
}

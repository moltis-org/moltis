#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;

#[test]
fn test_restricted_host_sandbox_backend_name() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    assert_eq!(sandbox.backend_name(), "restricted-host");
}

#[test]
fn test_restricted_host_sandbox_is_real() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    assert!(sandbox.is_real());
}

#[tokio::test]
async fn test_restricted_host_sandbox_ensure_ready_noop() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh".into(),
    };
    sandbox.ensure_ready(&id, None).await.unwrap();
}

#[tokio::test]
async fn test_restricted_host_sandbox_exec_simple_echo() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-echo".into(),
    };
    sandbox.ensure_ready(&id, None).await.unwrap();
    let result = sandbox
        .exec(&id, "echo hello", &ExecOpts::default())
        .await
        .unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout.trim(), "hello");
}

#[tokio::test]
async fn test_restricted_host_sandbox_read_file_native() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.txt");
    std::fs::write(&file, "restricted read").unwrap();

    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-read".into(),
    };

    let result = sandbox
        .read_file(&id, &file.display().to_string(), 1024)
        .await
        .unwrap();
    match result {
        SandboxReadResult::Ok(bytes) => assert_eq!(bytes, b"restricted read"),
        other => panic!("expected Ok, got {other:?}"),
    }
}

#[tokio::test]
async fn test_restricted_host_sandbox_write_file_native() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.txt");

    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-write".into(),
    };

    let result = sandbox
        .write_file(&id, &file.display().to_string(), b"restricted write")
        .await
        .unwrap();
    assert!(result.is_none());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "restricted write");
}

#[tokio::test]
async fn test_restricted_host_sandbox_list_files_native() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let first = dir.path().join("a.txt");
    let second = nested.join("b.txt");
    std::fs::write(&first, "a").unwrap();
    std::fs::write(&second, "b").unwrap();

    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-list".into(),
    };

    let files = sandbox
        .list_files(&id, &dir.path().display().to_string())
        .await
        .unwrap();
    assert_eq!(files.files, vec![
        first.display().to_string(),
        second.display().to_string(),
    ]);
    assert!(!files.truncated);
}

#[cfg(unix)]
#[tokio::test]
async fn test_restricted_host_sandbox_write_rejects_symlink_native() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.txt");
    let link = dir.path().join("link.txt");
    std::fs::write(&real, "original").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();

    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-symlink".into(),
    };

    let result = sandbox
        .write_file(&id, &link.display().to_string(), b"nope")
        .await
        .unwrap();
    let payload = result.expect("expected typed payload");
    assert_eq!(payload["kind"], "path_denied");
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "original");
}

#[tokio::test]
async fn test_restricted_host_sandbox_restricted_env() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-env".into(),
    };
    let result = sandbox
        .exec(&id, "echo $HOME", &ExecOpts::default())
        .await
        .unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout.trim(), "/tmp");
}

#[tokio::test]
async fn test_restricted_host_sandbox_build_image_returns_none() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let result = sandbox
        .build_image("ubuntu:latest", &["curl".to_string()])
        .await
        .unwrap();
    assert!(result.is_none());
}

#[tokio::test]
async fn test_restricted_host_sandbox_cleanup_noop() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-cleanup".into(),
    };
    sandbox.cleanup(&id).await.unwrap();
}

// ── Sandbox escape regression tests (issue #923) ───────────────────────────

#[test]
fn test_restricted_host_sandbox_does_not_provide_fs_isolation() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    assert!(
        !sandbox.provides_fs_isolation(),
        "restricted-host must NOT claim filesystem isolation"
    );
}

#[test]
fn test_check_restricted_host_path_allows_data_dir() {
    let data = moltis_config::data_dir().join("notes/todo.txt");
    check_restricted_host_path(&data.display().to_string()).unwrap();
}

#[test]
fn test_check_restricted_host_path_allows_tmp() {
    check_restricted_host_path("/tmp/sandbox-work/out.txt").unwrap();
}

#[test]
fn test_check_restricted_host_path_blocks_etc_passwd() {
    let result = check_restricted_host_path("/etc/passwd");
    assert!(result.is_err(), "must block /etc/passwd");
    let msg = result.unwrap_err().to_string();
    assert!(msg.contains("outside the allowed directories"));
}

#[test]
fn test_check_restricted_host_path_blocks_dot_dot_traversal() {
    // /tmp/../etc/passwd normalizes to /etc/passwd — must be blocked.
    let result = check_restricted_host_path("/tmp/../etc/passwd");
    assert!(result.is_err(), "must block /tmp/../etc/passwd traversal");
}

#[test]
fn test_check_restricted_host_path_blocks_nested_traversal() {
    let result = check_restricted_host_path("/tmp/a/b/../../../etc/shadow");
    assert!(result.is_err(), "must block nested .. traversal");
}

#[test]
fn test_check_restricted_host_path_allows_dot_dot_within_tmp() {
    // /tmp/a/../b stays within /tmp — should be allowed.
    check_restricted_host_path("/tmp/a/../b/file.txt").unwrap();
}

#[test]
fn test_check_restricted_host_path_blocks_home_ssh() {
    let result = check_restricted_host_path("/home/user/.ssh/id_rsa");
    assert!(result.is_err(), "must block ~/.ssh");
}

#[test]
fn test_check_restricted_host_path_blocks_root_dir() {
    let result = check_restricted_host_path("/root/.bashrc");
    assert!(result.is_err(), "must block /root");
}

#[tokio::test]
async fn test_restricted_host_read_blocks_etc_passwd() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-block-read".into(),
    };
    let result = sandbox.read_file(&id, "/etc/passwd", 4096).await;
    assert!(result.is_err(), "read_file must block /etc/passwd");
}

#[tokio::test]
async fn test_restricted_host_write_blocks_outside_allowlist() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-block-write".into(),
    };
    let result = sandbox.write_file(&id, "/var/log/evil.txt", b"nope").await;
    assert!(result.is_err(), "write_file must block /var/log");
}

#[tokio::test]
async fn test_restricted_host_list_blocks_outside_allowlist() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-block-list".into(),
    };
    let result = sandbox.list_files(&id, "/etc").await;
    assert!(result.is_err(), "list_files must block /etc");
}

#[tokio::test]
async fn test_restricted_host_grep_blocks_outside_allowlist() {
    use crate::sandbox::file_system::{SandboxGrepMode, SandboxGrepOptions};

    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-block-grep".into(),
    };
    let result = sandbox
        .grep(&id, SandboxGrepOptions {
            pattern: "root".to_string(),
            path: "/etc".to_string(),
            mode: SandboxGrepMode::Content,
            case_insensitive: false,
            include_globs: Vec::new(),
            offset: 0,
            head_limit: None,
            match_cap: None,
        })
        .await;
    assert!(result.is_err(), "grep must block /etc");
}

#[test]
fn test_parse_memory_limit() {
    assert_eq!(parse_memory_limit("512M"), Some(512 * 1024 * 1024));
    assert_eq!(parse_memory_limit("1G"), Some(1024 * 1024 * 1024));
    assert_eq!(parse_memory_limit("256k"), Some(256 * 1024));
    assert_eq!(parse_memory_limit("1024"), Some(1024));
    assert_eq!(parse_memory_limit("invalid"), None);
}

#[test]
fn test_wasm_sandbox_available() {
    assert!(is_wasm_sandbox_available());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_restricted_host_landlock_enforces_fs_allow_paths() {
    if !landlock::is_landlock_supported() {
        return;
    }

    let allowed_dir = tempfile::tempdir().unwrap();
    let secret_dir = tempfile::tempdir().unwrap();
    let allowed_file = allowed_dir.path().join("ok.txt");
    let secret_file = secret_dir.path().join("api_key");
    std::fs::write(&allowed_file, "visible-data").unwrap();
    std::fs::write(&secret_file, "super-secret-token").unwrap();

    let cfg = SandboxConfig {
        fs_allow_paths: vec![allowed_dir.path().to_path_buf()],
        ..SandboxConfig::default()
    };
    let sandbox = RestrictedHostSandbox::new(cfg);
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-landlock".into(),
    };

    // Reading inside fs_allow_paths succeeds.
    let ok_res = sandbox
        .exec(
            &id,
            &format!("cat '{}'", allowed_file.display()),
            &ExecOpts::default(),
        )
        .await
        .unwrap();
    assert_eq!(ok_res.exit_code, 0, "stderr: {}", ok_res.stderr);
    assert_eq!(ok_res.stdout.trim(), "visible-data");

    // Writing inside fs_allow_paths succeeds.
    let written_file = allowed_dir.path().join("created.txt");
    let write_res = sandbox
        .exec(
            &id,
            &format!("echo hi > '{}'", written_file.display()),
            &ExecOpts::default(),
        )
        .await
        .unwrap();
    assert_eq!(write_res.exit_code, 0, "stderr: {}", write_res.stderr);
    assert_eq!(std::fs::read_to_string(&written_file).unwrap().trim(), "hi");

    // Reading outside fs_allow_paths is blocked by the kernel VFS.
    let blocked_res = sandbox
        .exec(
            &id,
            &format!("cat '{}'", secret_file.display()),
            &ExecOpts::default(),
        )
        .await
        .unwrap();
    assert_ne!(
        blocked_res.exit_code, 0,
        "Landlock must block reading files outside fs_allow_paths"
    );
    assert!(
        !blocked_res.stdout.contains("super-secret-token"),
        "secret contents must not leak"
    );

    // Even shell variable/command-substitution obfuscation cannot bypass Landlock.
    let obfuscated_res = sandbox
        .exec(
            &id,
            &format!("P='{}'; cat \"$P\"", secret_file.display()),
            &ExecOpts::default(),
        )
        .await
        .unwrap();
    assert_ne!(obfuscated_res.exit_code, 0);
    assert!(!obfuscated_res.stdout.contains("super-secret-token"));

    // Writing outside fs_allow_paths is also blocked.
    let secret_write = secret_dir.path().join("pwned.txt");
    let blocked_write = sandbox
        .exec(
            &id,
            &format!("echo nope > '{}'", secret_write.display()),
            &ExecOpts::default(),
        )
        .await
        .unwrap();
    assert_ne!(blocked_write.exit_code, 0);
    assert!(!secret_write.exists());

    // Gateway's own /proc/<pid>/environ must NOT be readable by the child.
    let gateway_pid = std::process::id();
    let proc_env_res = sandbox
        .exec(
            &id,
            &format!("cat /proc/{gateway_pid}/environ"),
            &ExecOpts::default(),
        )
        .await
        .unwrap();
    assert_ne!(
        proc_env_res.exit_code, 0,
        "Landlock must block reading the gateway process's /proc/<pid>/environ"
    );

    // Native read_file/write_file also honor fs_allow_paths and reject symlinks
    // inside allowed_dir that point outside fs_allow_paths.
    let escape_link = allowed_dir.path().join("escape_link");
    std::os::unix::fs::symlink(&secret_file, &escape_link).unwrap();
    assert!(
        sandbox
            .read_file(&id, &allowed_file.display().to_string(), 1024)
            .await
            .is_ok()
    );
    assert!(
        sandbox
            .read_file(&id, &secret_file.display().to_string(), 1024)
            .await
            .is_err()
    );
    assert!(
        sandbox
            .read_file(&id, &escape_link.display().to_string(), 1024)
            .await
            .is_err(),
        "native read_file must reject symlink escaping fs_allow_paths"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_cgroup_sandbox_exec_fails_closed_with_fs_allow_paths() {
    use crate::sandbox::CgroupSandbox;

    let cfg = SandboxConfig {
        backend: "cgroup".into(),
        fs_allow_paths: vec![PathBuf::from("/tmp")],
        ..SandboxConfig::default()
    };
    let sandbox = CgroupSandbox::new(cfg);
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-cgroup-landlock".into(),
    };

    let err = sandbox
        .exec(&id, "echo should-not-run", &ExecOpts::default())
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("fs_allow_paths"),
        "expected fail-closed fs_allow_paths error on cgroup exec, got: {err}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn test_fs_allow_paths_native_ops_are_rooted_and_reject_symlinks() {
    let allowed_dir = tempfile::tempdir().unwrap();
    let secret_dir = tempfile::tempdir().unwrap();

    let nested_dir = allowed_dir.path().join("nested");
    std::fs::create_dir(&nested_dir).unwrap();
    let ok_file = nested_dir.join("ok.txt");
    std::fs::write(&ok_file, "safe-content").unwrap();

    let secret_file = secret_dir.path().join("secret.txt");
    std::fs::write(&secret_file, "top-secret").unwrap();

    // Symlink to an outside file and symlink to an outside directory inside allowed_dir.
    let file_escape = allowed_dir.path().join("file_escape.txt");
    std::os::unix::fs::symlink(&secret_file, &file_escape).unwrap();
    let dir_escape = allowed_dir.path().join("dir_escape");
    std::os::unix::fs::symlink(secret_dir.path(), &dir_escape).unwrap();

    let cfg = SandboxConfig {
        fs_allow_paths: vec![allowed_dir.path().to_path_buf()],
        ..SandboxConfig::default()
    };
    let sandbox = RestrictedHostSandbox::new(cfg);
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-rooted".into(),
    };

    // Reading a normal nested file within fs_allow_paths succeeds.
    match sandbox
        .read_file(&id, &ok_file.display().to_string(), 1024)
        .await
        .unwrap()
    {
        SandboxReadResult::Ok(bytes) => assert_eq!(bytes, b"safe-content"),
        other => panic!("expected Ok, got {other:?}"),
    }

    // Writing a normal nested file within fs_allow_paths succeeds.
    let new_file = nested_dir.join("written.txt");
    assert!(
        sandbox
            .write_file(&id, &new_file.display().to_string(), b"written-data")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(std::fs::read_to_string(&new_file).unwrap(), "written-data");

    // Listing allowed_dir returns only regular files inside it and skips symlinks.
    let listed = sandbox
        .list_files(&id, &allowed_dir.path().display().to_string())
        .await
        .unwrap();
    assert_eq!(listed.files, vec![
        ok_file.display().to_string(),
        new_file.display().to_string(),
    ]);

    // Symlink escapes via read_file, write_file, and list_files are rejected.
    assert!(
        sandbox
            .read_file(&id, &file_escape.display().to_string(), 1024)
            .await
            .is_err()
    );
    assert!(
        sandbox
            .read_file(
                &id,
                &dir_escape.join("secret.txt").display().to_string(),
                1024
            )
            .await
            .is_err()
    );
    assert!(
        sandbox
            .write_file(&id, &file_escape.display().to_string(), b"overwrite")
            .await
            .is_err()
    );
    assert!(
        sandbox
            .write_file(
                &id,
                &dir_escape.join("pwned.txt").display().to_string(),
                b"overwrite"
            )
            .await
            .is_err()
    );
    assert!(
        sandbox
            .list_files(&id, &dir_escape.display().to_string())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&secret_file).unwrap(), "top-secret");

    // Direct openat-rooted helpers reject symlinks even without the upfront
    // canonicalize check (closing the TOCTOU symlink-swap window).
    let canon_allowed = std::fs::canonicalize(allowed_dir.path()).unwrap();
    assert!(
        host_read::native_host_read_file_within_root(
            &canon_allowed,
            std::path::Path::new("file_escape.txt"),
            &file_escape.display().to_string(),
            1024,
        )
        .await
        .is_err(),
        "rooted read must fail closed with O_NOFOLLOW on symlink target"
    );
    assert!(
        host_read::native_host_read_file_within_root(
            &canon_allowed,
            std::path::Path::new("dir_escape/secret.txt"),
            &dir_escape.join("secret.txt").display().to_string(),
            1024,
        )
        .await
        .is_err(),
        "rooted read must fail closed with O_DIRECTORY|O_NOFOLLOW on symlink parent"
    );
    assert!(
        host_read::native_host_list_files_within_root(
            &canon_allowed,
            std::path::Path::new("dir_escape"),
            &dir_escape.display().to_string(),
        )
        .await
        .is_err(),
        "rooted list_files must fail closed on symlink target directory"
    );
    let write_denied = host_write::native_host_write_file_within_root(
        &canon_allowed,
        std::path::Path::new("dir_escape/pwned.txt"),
        &dir_escape.join("pwned.txt").display().to_string(),
        b"overwrite",
    )
    .await
    .unwrap();
    assert_eq!(
        write_denied.expect("expected path_denied payload")["kind"],
        "path_denied"
    );
    assert!(!secret_dir.path().join("pwned.txt").exists());

    // Regression: `..` components under fs_allow_paths must be rejected rather
    // than lexically folded (which would misdirect `/allowed/link/../note.txt`
    // to `/allowed/note.txt` when `link` points to `/allowed/sub/nested`).
    let sub_nested = allowed_dir.path().join("sub").join("nested");
    std::fs::create_dir_all(&sub_nested).unwrap();
    let intra_link = allowed_dir.path().join("link");
    std::os::unix::fs::symlink(&sub_nested, &intra_link).unwrap();
    let parent_traversal = format!("{}/../note.txt", intra_link.display());
    assert!(
        sandbox
            .write_file(&id, &parent_traversal, b"wrong-target")
            .await
            .is_err(),
        "write_file must reject '..' components under fs_allow_paths"
    );
    assert!(
        sandbox
            .read_file(&id, &parent_traversal, 1024)
            .await
            .is_err(),
        "read_file must reject '..' components under fs_allow_paths"
    );
    assert!(
        !allowed_dir.path().join("note.txt").exists(),
        "lexical folding must not create /allowed/note.txt"
    );
    assert!(
        !allowed_dir.path().join("sub").join("note.txt").exists(),
        "parent traversal must not write /allowed/sub/note.txt"
    );

    // Wide sibling directory listing must succeed using O(depth) open fds.
    let wide_dir = allowed_dir.path().join("wide");
    std::fs::create_dir(&wide_dir).unwrap();
    for idx in 0..128 {
        let child = wide_dir.join(format!("d{idx:03}"));
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("item.txt"), "x").unwrap();
    }
    let wide_listed = sandbox
        .list_files(&id, &wide_dir.display().to_string())
        .await
        .unwrap();
    assert_eq!(wide_listed.files.len(), 128);
}

// ── Credential leak regression tests ───────────────────────────────────────

#[test]
fn test_check_restricted_host_path_blocks_config_dir_credentials() {
    if let Some(config_dir) = moltis_config::config_dir() {
        for name in [
            "provider_keys.json",
            "credentials.json",
            "oauth_tokens.json",
            "mcp-servers.json",
            "moltis.toml",
            ".env",
        ] {
            let candidate = config_dir.join(name);
            let res = check_restricted_host_path(&candidate.display().to_string());
            assert!(
                res.is_err(),
                "must block config_dir credential file {}",
                candidate.display()
            );
        }
    }

    if let Some(home) = moltis_config::home_dir() {
        let legacy_cfg = home
            .join(".config")
            .join("moltis")
            .join("provider_keys.json");
        assert!(
            check_restricted_host_path(&legacy_cfg.display().to_string()).is_err(),
            "must block ~/.config/moltis/provider_keys.json"
        );
    }
}

#[test]
fn test_check_restricted_host_path_blocks_data_dir_credentials() {
    let data_dir = moltis_config::data_dir();
    for rel in [
        "credentials.json",
        "provider_keys.json",
        "oauth_tokens.json",
        "mcp-servers.json",
        "moltis.toml",
        "moltis.db",
        "moltis.db-wal",
        "moltis.db-shm",
        ".env",
        ".env.local",
        "nested/.env",
        "certs/server.key",
        "certs/ca.pem",
        "browser/profile/Cookies",
        "ssh/id_ed25519",
        "secrets/token.txt",
        "vault.db",
    ] {
        let candidate = data_dir.join(rel);
        let res = check_restricted_host_path(&candidate.display().to_string());
        assert!(
            res.is_err(),
            "must block data_dir credential path {}",
            candidate.display()
        );
    }

    // Non-sensitive workspace files in data_dir must still be allowed.
    for rel in ["notes/todo.txt", "MEMORY.md", "workspace/app.rs"] {
        let candidate = data_dir.join(rel);
        check_restricted_host_path(&candidate.display().to_string())
            .unwrap_or_else(|e| panic!("{} should be allowed: {e}", candidate.display()));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn test_restricted_host_blocks_symlink_to_config_or_etc() {
    let tmp_dir = tempfile::tempdir_in("/tmp").unwrap();
    let link_path = tmp_dir.path().join("sneaky.txt");
    std::os::unix::fs::symlink("/etc/passwd", &link_path).unwrap();

    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "test-rh-symlink".into(),
    };
    let result = sandbox
        .read_file(&id, &link_path.display().to_string(), 4096)
        .await;
    assert!(
        result.is_err(),
        "read_file must block symlink inside /tmp pointing to /etc/passwd"
    );

    // Symlink + `..` traversal: `/tmp/.../root_link/../etc/passwd` where
    // `root_link -> /` would collapse lexically to `/tmp/.../etc/passwd` if
    // `..` were stripped before symlink resolution.
    let root_link = tmp_dir.path().join("root_link");
    std::os::unix::fs::symlink("/", &root_link).unwrap();
    let escape_via_parent = format!("{}/../etc/passwd", root_link.display());
    assert!(
        check_restricted_host_path(&escape_via_parent).is_err(),
        "must block symlink+.. escape to /etc/passwd"
    );
    assert!(
        sandbox
            .read_file(&id, &escape_via_parent, 4096)
            .await
            .is_err(),
        "read_file must block symlink+.. escape to /etc/passwd"
    );

    // Same pattern targeting a non-existent credential path (write_file path).
    let write_escape = format!("{}/../etc/nonexistent-evil.txt", root_link.display());
    assert!(
        check_restricted_host_path(&write_escape).is_err(),
        "must block symlink+.. escape for non-existent target"
    );
}

#[test]
fn test_check_restricted_host_path_with_dirs_blocks_config_and_shared_layout() {
    let tmp_root = tempfile::tempdir_in("/tmp").unwrap();
    let home = tmp_root.path().join("home");
    let config_dir = home.join(".config").join("moltis");
    let data_dir = home.join(".moltis");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(data_dir.join("notes")).unwrap();
    std::fs::write(
        config_dir.join("provider_keys.json"),
        r#"{"openai":"sk-secret"}"#,
    )
    .unwrap();
    std::fs::write(data_dir.join("credentials.json"), r#"{"password":"hash"}"#).unwrap();
    std::fs::write(data_dir.join(".env"), "SECRET_KEY=topsecret\n").unwrap();
    std::fs::write(data_dir.join("notes/ok.txt"), "hello world").unwrap();

    // Even when config_dir lives under /tmp, it must be denied completely.
    assert!(
        check_restricted_host_path_with_dirs(
            &config_dir.join("provider_keys.json").display().to_string(),
            &data_dir,
            std::slice::from_ref(&config_dir),
            Some(&home),
        )
        .is_err(),
        "must block provider_keys.json in config_dir"
    );

    // Symlink in /tmp pointing to config_dir/provider_keys.json must be blocked.
    #[cfg(unix)]
    {
        let link = tmp_root.path().join("leak.json");
        std::os::unix::fs::symlink(config_dir.join("provider_keys.json"), &link).unwrap();
        assert!(
            check_restricted_host_path_with_dirs(
                &link.display().to_string(),
                &data_dir,
                std::slice::from_ref(&config_dir),
                Some(&home),
            )
            .is_err(),
            "must block symlink to provider_keys.json"
        );
    }

    // Even when config_dir == data_dir, credential files must still be blocked
    // while regular workspace files remain allowed.
    assert!(
        check_restricted_host_path_with_dirs(
            &data_dir.join("credentials.json").display().to_string(),
            &data_dir,
            std::slice::from_ref(&data_dir),
            Some(&home),
        )
        .is_err(),
        "must block credentials.json when config_dir == data_dir"
    );
    assert!(
        check_restricted_host_path_with_dirs(
            &data_dir.join(".env").display().to_string(),
            &data_dir,
            std::slice::from_ref(&data_dir),
            Some(&home),
        )
        .is_err(),
        "must block .env when config_dir == data_dir"
    );
    check_restricted_host_path_with_dirs(
        &data_dir.join("notes/ok.txt").display().to_string(),
        &data_dir,
        std::slice::from_ref(&data_dir),
        Some(&home),
    )
    .unwrap();
}

#[test]
fn test_filter_restricted_host_grep_result_strips_credential_matches() {
    let data_dir = moltis_config::data_dir();
    let secret_path = data_dir.join("credentials.json").display().to_string();
    let ok_path = data_dir.join("notes/ok.txt").display().to_string();

    let content = filter_restricted_host_grep_result(serde_json::json!({
        "mode": "content",
        "matches": [
            {"path": secret_path, "line": 1, "match": "secret"},
            {"path": ok_path, "line": 1, "match": "hello"}
        ],
        "truncated": false
    }));
    let matches = content["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["path"], ok_path);

    let files_mode = filter_restricted_host_grep_result(serde_json::json!({
        "mode": "files_with_matches",
        "files": [
            data_dir.join("provider_keys.json").display().to_string(),
            data_dir.join(".env").display().to_string(),
            ok_path
        ],
        "truncated": false
    }));
    let files = files_mode["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0], ok_path);
}

#[tokio::test]
async fn test_restricted_host_write_nested_and_shared_config_data_dirs() {
    let tmp_root = tempfile::tempdir_in("/tmp").unwrap();
    let home = tmp_root.path().join("home");

    // 1. Nested layout: data_dir inside config_dir (e.g. MOLTIS_CONFIG_DIR=/tmp/.../moltis,
    //    MOLTIS_DATA_DIR=/tmp/.../moltis/data).
    let cfg_dir = tmp_root.path().join("moltis");
    let data_dir = cfg_dir.join("data");
    std::fs::create_dir_all(&data_dir).unwrap();

    let nested_memory = data_dir.join("MEMORY.md");
    let checked = check_restricted_host_write_path_with_dirs(
        &nested_memory.display().to_string(),
        &data_dir,
        Some(&cfg_dir),
        Some(&home.join(".config").join("moltis")),
        Some(&home),
    )
    .expect("nested data_dir workspace write must be allowed in restricted-host sandbox");
    let denied = file_system::native_host_write_file(&checked.display().to_string(), b"# Memory\n")
        .await
        .unwrap();
    assert!(denied.is_none(), "workspace write should succeed");
    assert_eq!(
        std::fs::read_to_string(&nested_memory).unwrap(),
        "# Memory\n"
    );

    for blocked in [
        cfg_dir.join("moltis.toml"),
        cfg_dir.join("custom.json"),
        cfg_dir.join("certs/server-key.pem"),
        cfg_dir.join("local-llm.json"),
        data_dir.join("certs/server-key.pem"),
        data_dir.join("hooks/evil/handler.sh"),
        data_dir.join("local-llm.json"),
        data_dir.join("moltis.toml"),
    ] {
        assert!(
            check_restricted_host_write_path_with_dirs(
                &blocked.display().to_string(),
                &data_dir,
                Some(&cfg_dir),
                Some(&home.join(".config").join("moltis")),
                Some(&home),
            )
            .is_err(),
            "nested layout must block restricted-host write to {}",
            blocked.display()
        );
    }

    // 2. Shared layout: config_dir == data_dir.
    let shared = tmp_root.path().join("shared");
    std::fs::create_dir_all(&shared).unwrap();

    let shared_memory = shared.join("MEMORY.md");
    let checked = check_restricted_host_write_path_with_dirs(
        &shared_memory.display().to_string(),
        &shared,
        Some(&shared),
        Some(&home.join(".config").join("moltis")),
        Some(&home),
    )
    .expect("shared config/data workspace write must be allowed in restricted-host sandbox");
    let denied = file_system::native_host_write_file(&checked.display().to_string(), b"ok\n")
        .await
        .unwrap();
    assert!(denied.is_none(), "shared workspace write should succeed");
    assert_eq!(std::fs::read_to_string(&shared_memory).unwrap(), "ok\n");

    for blocked in [
        shared.join("certs/ca-key.pem"),
        shared.join("certs/server-key.pem"),
        shared.join("certs/server.pem"),
        shared.join("local-llm.json"),
        shared.join("moltis.toml"),
        shared.join("oauth_tokens.json"),
        shared.join("hooks/guard/handler.sh"),
    ] {
        assert!(
            check_restricted_host_write_path_with_dirs(
                &blocked.display().to_string(),
                &shared,
                Some(&shared),
                Some(&home.join(".config").join("moltis")),
                Some(&home),
            )
            .is_err(),
            "shared layout must block restricted-host write to {}",
            blocked.display()
        );
    }
}

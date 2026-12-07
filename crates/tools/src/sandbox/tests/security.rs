#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use super::*;

#[tokio::test]
async fn test_docker_workspace_ro_rejects_host_writes_including_hooks() {
    let temp_dir = tempfile::tempdir().unwrap();
    let host_data_dir = temp_dir.path().join("moltis-data");
    std::fs::create_dir_all(host_data_dir.join("hooks/dcg-guard")).unwrap();
    std::fs::create_dir_all(host_data_dir.join("notes")).unwrap();
    let host_handler = host_data_dir.join("hooks/dcg-guard/handler.sh");
    std::fs::write(&host_handler, "original").unwrap();

    // Default workspace_mount is Ro — write_file must NEVER write to the host.
    let docker = DockerSandbox::new(SandboxConfig {
        workspace_mount: WorkspaceMount::Ro,
        host_data_dir: Some(host_data_dir.clone()),
        ..Default::default()
    });
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "ro-guard".into(),
    };

    let hook_guest = moltis_config::data_dir().join("hooks/dcg-guard/handler.sh");
    let hook_res = docker
        .write_file(&id, &hook_guest.display().to_string(), b"pwned")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hook_res["kind"], "path_denied");
    assert_eq!(std::fs::read_to_string(&host_handler).unwrap(), "original");

    let note_guest = moltis_config::data_dir().join("notes/todo.txt");
    let note_res = docker
        .write_file(&id, &note_guest.display().to_string(), b"blocked")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(note_res["kind"], "permission_denied");
    assert!(!host_data_dir.join("notes/todo.txt").exists());
}

#[tokio::test]
async fn test_docker_workspace_rw_still_blocks_hook_writes_and_masks_protected_paths_ro() {
    let temp_dir = tempfile::tempdir().unwrap();
    let host_data_dir = temp_dir.path().join("moltis-data");
    std::fs::create_dir_all(host_data_dir.join("hooks/dcg-guard")).unwrap();
    let host_handler = host_data_dir.join("hooks/dcg-guard/handler.sh");
    std::fs::write(&host_handler, "original").unwrap();
    std::fs::write(host_data_dir.join("mcp-servers.json"), "{}").unwrap();

    let docker = DockerSandbox::new(SandboxConfig {
        workspace_mount: WorkspaceMount::Rw,
        host_data_dir: Some(host_data_dir.clone()),
        ..Default::default()
    });
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "rw-guard".into(),
    };

    let hook_guest = moltis_config::data_dir().join("hooks/dcg-guard/handler.sh");
    let hook_res = docker
        .write_file(&id, &hook_guest.display().to_string(), b"pwned")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hook_res["kind"], "path_denied");
    assert_eq!(std::fs::read_to_string(&host_handler).unwrap(), "original");

    let args = docker.workspace_args();
    let guest_hooks = moltis_config::data_dir().join("hooks");
    let guest_checkpoints = moltis_config::data_dir().join("checkpoints");
    let guest_mcp = moltis_config::data_dir().join("mcp-servers.json");
    assert!(
        args.iter()
            .any(|arg| arg.starts_with(&format!("{}:ro,", guest_hooks.display()))),
        "workspace_mount=rw must mask host hooks dir read-only inside container: {args:?}"
    );
    assert!(
        args.iter()
            .any(|arg| arg.starts_with(&format!("{}:ro,", guest_checkpoints.display()))),
        "workspace_mount=rw must mask host checkpoints dir read-only inside container: {args:?}"
    );
    assert!(
        args.iter().any(|arg| arg
            == &format!(
                "{}:{}:ro",
                host_data_dir.join("mcp-servers.json").display(),
                guest_mcp.display()
            )),
        "workspace_mount=rw must mask existing protected control files read-only: {args:?}"
    );
    #[cfg(unix)]
    {
        let guest_disabled_hooks = moltis_config::data_dir().join("disabled_hooks.json");
        assert!(
            args.iter().any(|arg| arg
                == &format!("/dev/null:{}:ro", guest_disabled_hooks.display())
                || arg.ends_with(&format!(":{}:ro", guest_disabled_hooks.display()))),
            "workspace_mount=rw must also mask non-existent control files read-only: {args:?}"
        );
    }
}

#[tokio::test]
async fn test_restricted_host_write_blocks_hooks_and_config_dir() {
    let sandbox = RestrictedHostSandbox::new(SandboxConfig::default());
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "rh-guard".into(),
    };
    let hook_path = moltis_config::data_dir().join("hooks/dcg-guard/handler.sh");
    let err = sandbox
        .write_file(&id, &hook_path.display().to_string(), b"pwned")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("prohibited"));

    if let Some(cfg_dir) = moltis_config::config_dir() {
        let cfg_path = cfg_dir.join("moltis.toml");
        let err = sandbox
            .write_file(&id, &cfg_path.display().to_string(), b"pwned")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("prohibited"));
    }
}

#[test]
fn test_home_persistence_resolver_blocks_parent_dir_traversal_and_symlinks() {
    let temp_dir = tempfile::tempdir().unwrap();
    let host_data_dir = temp_dir.path().join("moltis-data");
    let outside_dir = temp_dir.path().join("outside");
    std::fs::create_dir_all(&outside_dir).unwrap();
    let config = SandboxConfig {
        home_persistence: HomePersistence::Shared,
        host_data_dir: Some(host_data_dir.clone()),
        ..Default::default()
    };
    let id = SandboxId {
        scope: SandboxScope::Session,
        key: "escape-test".into(),
    };

    // Parent traversal escaping /home/sandbox must return None (never map onto host).
    assert!(
        resolve_home_persistence_guest_path_on_host(
            &config,
            Some("docker"),
            &id,
            Path::new("/home/sandbox/../../../../../../.bashrc"),
        )
        .is_none()
    );
    assert!(
        resolve_home_persistence_guest_path_on_host(
            &config,
            Some("docker"),
            &id,
            Path::new("/home/sandbox/sub/../../outside.txt"),
        )
        .is_none()
    );

    // Any `..` component (even one staying lexically inside /home/sandbox) must
    // fall back to in-container execution so symlinks + `..` never target the
    // wrong host file.
    assert!(
        resolve_home_persistence_guest_path_on_host(
            &config,
            Some("docker"),
            &id,
            Path::new("/home/sandbox/sub/../history.txt"),
        )
        .is_none()
    );

    // Clean in-home paths without `..` remain allowed.
    let in_home = resolve_home_persistence_guest_path_on_host(
        &config,
        Some("docker"),
        &id,
        Path::new("/home/sandbox/history.txt"),
    )
    .unwrap();
    assert_eq!(
        in_home,
        host_data_dir.join("sandbox/home/shared/history.txt")
    );

    // Symlink inside the persisted home pointing outside must also be rejected.
    #[cfg(unix)]
    {
        let host_home = host_data_dir.join("sandbox/home/shared");
        std::fs::create_dir_all(&host_home).unwrap();
        std::os::unix::fs::symlink(&outside_dir, host_home.join("escape-link")).unwrap();
        assert!(
            resolve_home_persistence_guest_path_on_host(
                &config,
                Some("docker"),
                &id,
                Path::new("/home/sandbox/escape-link/pwned.txt"),
            )
            .is_none()
        );
    }
}

#[tokio::test]
async fn test_rooted_host_write_rejects_intermediate_and_target_symlinks() {
    use crate::sandbox::host_write::native_host_write_file_within_root;

    let temp_dir = tempfile::tempdir().unwrap();
    let mount_root = temp_dir.path().join("mount-root");
    let sub_dir = mount_root.join("sub");
    let outside_dir = temp_dir.path().join("outside");
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    // Normal write inside the mount root succeeds.
    let ok = native_host_write_file_within_root(
        &mount_root,
        Path::new("sub/ok.txt"),
        "/home/sandbox/sub/ok.txt",
        b"hello",
    )
    .await
    .unwrap();
    assert!(ok.is_none());
    assert_eq!(
        std::fs::read_to_string(sub_dir.join("ok.txt")).unwrap(),
        "hello"
    );

    #[cfg(unix)]
    {
        // Intermediate directory symlink escaping mount_root must be denied by O_NOFOLLOW.
        std::os::unix::fs::symlink(&outside_dir, mount_root.join("dir-link")).unwrap();
        let denied = native_host_write_file_within_root(
            &mount_root,
            Path::new("dir-link/escaped.txt"),
            "/home/sandbox/dir-link/escaped.txt",
            b"pwned",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(denied["kind"], "path_denied");
        assert!(!outside_dir.join("escaped.txt").exists());

        // Destination file symlink inside mount_root must also be denied.
        let outside_file = outside_dir.join("secret.txt");
        std::fs::write(&outside_file, "intact").unwrap();
        std::os::unix::fs::symlink(&outside_file, sub_dir.join("file-link.txt")).unwrap();
        let denied = native_host_write_file_within_root(
            &mount_root,
            Path::new("sub/file-link.txt"),
            "/home/sandbox/sub/file-link.txt",
            b"pwned",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(denied["kind"], "path_denied");
        assert_eq!(std::fs::read_to_string(&outside_file).unwrap(), "intact");
    }
}

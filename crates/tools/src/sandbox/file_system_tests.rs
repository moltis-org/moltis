#![allow(clippy::unwrap_used, clippy::expect_used)]

use {
    super::{test_helpers::MockSandbox, *},
    crate::{exec::ExecResult, sandbox::types::SandboxScope},
};

fn test_id() -> SandboxId {
    SandboxId {
        scope: SandboxScope::Session,
        key: "test".to_string(),
    }
}

#[tokio::test]
async fn read_file_decodes_base64() {
    let encoded = BASE64.encode(b"hello sandbox");
    let mock = MockSandbox::new(vec![ExecResult {
        stdout: encoded,
        stderr: String::new(),
        exit_code: 0,
    }]);
    let fs = CommandSandboxFileSystem::new(mock.clone(), test_id());

    let result = fs.read_file("/data/x.txt", 1024).await.unwrap();
    match result {
        SandboxReadResult::Ok(bytes) => assert_eq!(bytes, b"hello sandbox"),
        other => panic!("expected Ok, got {other:?}"),
    }
    assert!(mock.last_command().unwrap().contains("/data/x.txt"));
}

#[tokio::test]
async fn read_file_maps_too_large() {
    let mock = MockSandbox::new(vec![ExecResult {
        stdout: String::new(),
        stderr: "12345\n".to_string(),
        exit_code: EXIT_TOO_LARGE,
    }]);
    let fs = CommandSandboxFileSystem::new(mock, test_id());

    let result = fs.read_file("/big", 100).await.unwrap();
    assert!(matches!(result, SandboxReadResult::TooLarge(12345)));
}

#[tokio::test]
async fn write_file_encodes_content() {
    let mock = MockSandbox::new(vec![ExecResult {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
    }]);
    let fs = CommandSandboxFileSystem::new(mock.clone(), test_id());

    let result = fs.write_file("/data/out.txt", b"abc").await.unwrap();
    assert!(result.is_none());
    let cmd = mock.last_command().unwrap();
    assert!(cmd.contains("/data/out.txt"));
    assert!(cmd.contains(&BASE64.encode(b"abc")));
    assert!(cmd.contains("sync \"$tmp\""));
}

#[tokio::test]
async fn list_files_reads_find_output() {
    let mock = MockSandbox::new(vec![ExecResult {
        stdout: "/data/a.rs\n/data/b.rs\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    }]);
    let fs = CommandSandboxFileSystem::new(mock, test_id());

    let files = fs.list_files("/data").await.unwrap();
    assert_eq!(files.files, vec!["/data/a.rs", "/data/b.rs"]);
    assert!(!files.truncated);
}

#[test]
fn parse_listed_files_marks_outputs_over_cap_as_truncated() {
    let result = parse_listed_files("/data/a.rs\n/data/b.rs\n/data/c.rs\n", 2);
    assert_eq!(result.files, vec!["/data/a.rs", "/data/b.rs"]);
    assert!(result.truncated);
    assert_eq!(result.limit, Some(2));
}

#[tokio::test]
async fn grep_content_applies_paging() {
    let mock = MockSandbox::new(vec![ExecResult {
        stdout: "/data/lib.rs:3:fn alpha()\n/data/lib.rs:9:fn beta()\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
    }]);
    let fs = CommandSandboxFileSystem::new(mock, test_id());

    let value = fs
        .grep(SandboxGrepOptions {
            pattern: "fn".to_string(),
            path: "/data".to_string(),
            mode: SandboxGrepMode::Content,
            case_insensitive: false,
            include_globs: Vec::new(),
            offset: 1,
            head_limit: Some(1),
            match_cap: None,
        })
        .await
        .unwrap();

    assert_eq!(value["mode"], "content");
    assert_eq!(value["truncated"], false);
    let matches = value["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["line"], 9);
}

#[test]
fn build_single_file_tar_round_trips() {
    let tar_bytes = build_single_file_tar("/tmp/example.txt", b"hello tar").unwrap();
    let result = extract_single_file_from_tar(&tar_bytes, "/tmp/example.txt", 1024).unwrap();
    match result {
        SandboxReadResult::Ok(bytes) => assert_eq!(bytes, b"hello tar"),
        other => panic!("expected Ok, got {other:?}"),
    }
}

#[test]
fn extract_single_file_from_tar_rejects_large_entry() {
    let tar_bytes = build_single_file_tar("/tmp/example.txt", b"hello tar").unwrap();
    let result = extract_single_file_from_tar(&tar_bytes, "/tmp/example.txt", 4).unwrap();
    assert!(matches!(result, SandboxReadResult::TooLarge(9)));
}

#[tokio::test]
async fn oci_read_reports_copy_stderr_when_tar_stream_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let cli_path = dir.path().join("fake-oci");
    std::fs::write(
        &cli_path,
        "#!/bin/sh\n\
         if [ \"$1\" = \"exec\" ]; then printf 'file\\t5\\n'; exit 0; fi\n\
         if [ \"$1\" = \"cp\" ]; then echo 'Error: no such file or directory' >&2; exit 1; fi\n\
         exit 2\n",
    )
    .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = std::fs::metadata(&cli_path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&cli_path, permissions).unwrap();
    }

    let result = oci_container_read_file(
        cli_path.to_str().unwrap(),
        "fake-container",
        "/tmp/example.txt",
        1024,
    )
    .await
    .unwrap();

    assert!(matches!(result, SandboxReadResult::NotFound));
}

#[test]
fn oci_copy_failure_detail_is_not_empty_when_stderr_is_empty() {
    assert_eq!(
        container_copy_failure_detail("", Some(1)),
        "copy command exited with code 1 and no stderr"
    );
    assert_eq!(
        container_copy_failure_detail("explicit failure", Some(1)),
        "explicit failure"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn native_host_write_file_preserves_existing_permissions_and_defaults_new_files_to_0600() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let dir = tempfile::tempdir().unwrap();

    for (name, mode) in [
        ("config.ini", 0o644),
        ("run.sh", 0o755),
        ("group.conf", 0o640),
        ("secret.conf", 0o600),
        ("readonly.conf", 0o444),
    ] {
        let target = dir.path().join(name);
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).unwrap();

        let outcome = native_host_write_file(target.to_str().unwrap(), b"new")
            .await
            .unwrap();
        assert!(outcome.is_none());
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        let actual = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            actual, mode,
            "native_host_write_file changed permissions on {name}: expected {mode:04o}, got {actual:04o}"
        );
    }

    // Preserve secondary group ownership on 0640 files when the process is a
    // member of a secondary group different from the directory's inherited gid.
    let probe = dir.path().join("probe.txt");
    std::fs::write(&probe, b"p").unwrap();
    let inherited_gid = std::fs::metadata(&probe).unwrap().gid();
    if let Ok(output) = std::process::Command::new("id").arg("-G").output()
        && output.status.success()
        && let Some(alt_gid) = String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .filter_map(|s| s.parse::<u32>().ok())
            .find(|&gid| gid != inherited_gid)
    {
        let group_target = dir.path().join("group-owned.conf");
        std::fs::write(&group_target, b"old").unwrap();
        let file = std::fs::File::open(&group_target).unwrap();
        rustix::fs::fchown(&file, None, Some(rustix::fs::Gid::from_raw(alt_gid))).unwrap();
        drop(file);
        std::fs::set_permissions(&group_target, std::fs::Permissions::from_mode(0o640)).unwrap();

        let outcome = native_host_write_file(group_target.to_str().unwrap(), b"new")
            .await
            .unwrap();
        assert!(outcome.is_none());
        let meta = std::fs::metadata(&group_target).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o640);
        assert_eq!(meta.gid(), alt_gid);
    }

    let brand_new = dir.path().join("new.txt");
    let outcome = native_host_write_file(brand_new.to_str().unwrap(), b"hello")
        .await
        .unwrap();
    assert!(outcome.is_none());
    let actual = std::fs::metadata(&brand_new).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        actual, 0o600,
        "native_host_write_file new file should default to 0600, got {actual:04o}"
    );
}

#[cfg(unix)]
struct LocalShellSandbox {
    path_prefix: Option<PathBuf>,
}

#[cfg(unix)]
#[async_trait]
impl Sandbox for LocalShellSandbox {
    fn backend_name(&self) -> &'static str {
        "local-sh"
    }

    async fn ensure_ready(&self, _id: &SandboxId, _image_override: Option<&str>) -> Result<()> {
        Ok(())
    }

    async fn exec(&self, _id: &SandboxId, command: &str, _opts: &ExecOpts) -> Result<ExecResult> {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", command]);
        if let Some(ref prefix) = self.path_prefix {
            let path_env = format!(
                "{}:{}",
                prefix.display(),
                std::env::var("PATH").unwrap_or_default()
            );
            cmd.env("PATH", path_env);
        }
        let output = cmd.output().await?;
        Ok(ExecResult {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            exit_code: output.status.code().unwrap_or(-1),
        })
    }

    async fn cleanup(&self, _id: &SandboxId) -> Result<()> {
        Ok(())
    }

    async fn build_image(
        &self,
        _base: &str,
        _packages: &[String],
    ) -> Result<Option<crate::sandbox::types::BuildImageResult>> {
        Ok(None)
    }
}

#[cfg(unix)]
#[tokio::test]
async fn command_write_file_preserves_existing_permissions() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let sandbox = LocalShellSandbox { path_prefix: None };
    let id = test_id();

    for (name, mode) in [
        ("config.ini", 0o644),
        ("run.sh", 0o755),
        ("group.conf", 0o640),
        ("secret.conf", 0o600),
        ("readonly.conf", 0o444),
        ("file with spaces.ini", 0o644),
    ] {
        let target = dir.path().join(name);
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).unwrap();

        let outcome = command_write_file(&sandbox, &id, target.to_str().unwrap(), b"updated")
            .await
            .unwrap();
        assert!(outcome.is_none());
        assert_eq!(std::fs::read(&target).unwrap(), b"updated");
        let actual = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            actual, mode,
            "command_write_file changed permissions on {name}: expected {mode:04o}, got {actual:04o}"
        );
    }

    // Brand-new file defaults to owner-only 0600.
    let brand_new = dir.path().join("new.txt");
    let outcome = command_write_file(&sandbox, &id, brand_new.to_str().unwrap(), b"fresh")
        .await
        .unwrap();
    assert!(outcome.is_none());
    let actual = std::fs::metadata(&brand_new).unwrap().permissions().mode() & 0o777;
    assert_eq!(actual, 0o600);

    // Symlink target is still denied and untouched.
    let real = dir.path().join("real-target.txt");
    std::fs::write(&real, b"original").unwrap();
    let link = dir.path().join("link-target.txt");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let denied = command_write_file(&sandbox, &id, link.to_str().unwrap(), b"evil")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(denied["kind"], "path_denied");
    assert_eq!(std::fs::read(&real).unwrap(), b"original");
}

#[cfg(unix)]
#[tokio::test]
async fn command_write_file_fails_closed_to_0600_when_stat_unavailable() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let id = test_id();

    for (label, stat_body) in [
        ("exit1", "#!/bin/sh\nexit 1\n"),
        ("empty", "#!/bin/sh\nexit 0\n"),
        ("invalid", "#!/bin/sh\nprintf 'not-octal\\n'\n"),
    ] {
        let bin_dir = dir.path().join(format!("bin-{label}"));
        std::fs::create_dir(&bin_dir).unwrap();
        let fake_stat = bin_dir.join("stat");
        std::fs::write(&fake_stat, stat_body).unwrap();
        std::fs::set_permissions(&fake_stat, std::fs::Permissions::from_mode(0o755)).unwrap();

        let target = dir.path().join(format!("secret-{label}.env"));
        std::fs::write(&target, b"OLD=1\n").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();

        let sandbox = LocalShellSandbox {
            path_prefix: Some(bin_dir),
        };
        let outcome = command_write_file(&sandbox, &id, target.to_str().unwrap(), b"NEW=2\n")
            .await
            .unwrap();
        assert!(outcome.is_none());
        assert_eq!(std::fs::read(&target).unwrap(), b"NEW=2\n");
        let actual = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            actual, 0o600,
            "command_write_file ({label}) must fail closed to 0600 when stat fails, got {actual:04o}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn oci_container_write_file_preserves_existing_permissions() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let tar_dump = dir.path().join("captured.tar");
    let cli_path = dir.path().join("fake-oci-write");

    for (probe_stdout, expected_mode) in [
        ("existing-file\\t755", 0o755u32),
        ("existing-file\\t600", 0o600u32),
        ("existing-file\\t640", 0o640u32),
        ("existing-file\\t644", 0o644u32),
        ("existing-file\\t2755", 0o755u32),
        ("existing-file", 0o600u32),
        ("missing-file", 0o600u32),
    ] {
        std::fs::write(
            &cli_path,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = \"exec\" ]; then printf '{probe_stdout}\\n'; exit 0; fi\n\
                 if [ \"$1\" = \"cp\" ]; then cat > {}; exit 0; fi\n\
                 exit 2\n",
                shell_single_quote(tar_dump.to_str().unwrap())
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cli_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let outcome = oci_container_write_file(
            cli_path.to_str().unwrap(),
            "fake-container",
            "/tmp/example.sh",
            b"#!/bin/sh\necho hi\n",
        )
        .await
        .unwrap();
        assert!(outcome.is_none());

        let tar_bytes = std::fs::read(&tar_dump).unwrap();
        let mut archive = Archive::new(io::Cursor::new(tar_bytes));
        let entry = archive.entries().unwrap().next().unwrap().unwrap();
        let actual_mode = entry.header().mode().unwrap() & 0o777;
        assert_eq!(
            actual_mode, expected_mode,
            "oci_container_write_file tar header mode mismatch for probe '{probe_stdout}': expected {expected_mode:04o}, got {actual_mode:04o}"
        );
    }

    // Invalid octal mode marker is rejected cleanly.
    std::fs::write(
        &cli_path,
        "#!/bin/sh\n\
         if [ \"$1\" = \"exec\" ]; then printf 'existing-file\\t+644\\n'; exit 0; fi\n\
         exit 2\n",
    )
    .unwrap();
    let err = oci_container_write_file(
        cli_path.to_str().unwrap(),
        "fake-container",
        "/tmp/example.sh",
        b"data",
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("unexpected OCI write probe mode"));
}

#[cfg(unix)]
#[tokio::test]
async fn oci_container_write_file_fails_closed_to_0600_when_existing_mode_unavailable() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let tar_dump = dir.path().join("captured.tar");
    let cli_path = dir.path().join("fake-oci-write");
    std::fs::write(
        &cli_path,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"exec\" ]; then printf 'existing-file\\n'; exit 0; fi\n\
             if [ \"$1\" = \"cp\" ]; then cat > {}; exit 0; fi\n\
             exit 2\n",
            shell_single_quote(tar_dump.to_str().unwrap())
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cli_path, std::fs::Permissions::from_mode(0o755)).unwrap();

    let outcome = oci_container_write_file(
        cli_path.to_str().unwrap(),
        "fake-container",
        "/tmp/secret.env",
        b"SECRET=1\n",
    )
    .await
    .unwrap();
    assert!(outcome.is_none());

    let tar_bytes = std::fs::read(&tar_dump).unwrap();
    let mut archive = Archive::new(io::Cursor::new(tar_bytes));
    let entry = archive.entries().unwrap().next().unwrap().unwrap();
    let actual_mode = entry.header().mode().unwrap() & 0o777;
    assert_eq!(
        actual_mode, 0o600,
        "oci_container_write_file must fail closed to 0600 when stat mode is missing, got {actual_mode:04o}"
    );
}

#[cfg(unix)]
#[test]
fn posix_finalize_staged_write_script_preserves_modes_strips_special_bits_and_fails_closed() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let base_path = std::env::var("PATH").unwrap_or_default();

    // Ordinary existing modes are preserved.
    for (name, mode) in [
        ("config.ini", 0o644),
        ("secret.env", 0o600),
        ("run.sh", 0o755),
        ("group.conf", 0o640),
        ("readonly.conf", 0o444),
        ("file with spaces.ini", 0o644),
    ] {
        let target = dir.path().join(name);
        let tmp = dir.path().join(format!("{name}.tmp"));
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).unwrap();
        std::fs::write(&tmp, b"updated").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();

        let script = posix_finalize_staged_write_script(
            target.to_str().unwrap(),
            tmp.to_str().unwrap(),
            EXIT_SYMLINK,
        );
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .status()
            .unwrap();
        assert!(status.success(), "finalize script failed for {name}");
        assert!(!tmp.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"updated");
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            mode
        );
    }

    // Brand-new target defaults to 0600 even if staged temp had 0644.
    let new_target = dir.path().join("new-secret.env");
    let new_tmp = dir.path().join("new-secret.env.tmp");
    std::fs::write(&new_tmp, b"TOKEN=1").unwrap();
    std::fs::set_permissions(&new_tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
    let script = posix_finalize_staged_write_script(
        new_target.to_str().unwrap(),
        new_tmp.to_str().unwrap(),
        EXIT_SYMLINK,
    );
    assert!(
        std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        std::fs::metadata(&new_target).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // Special bits (4755, 2755, 1644) are stripped before chmod runs.
    let real_chmod = which::which("chmod").unwrap_or_else(|_| PathBuf::from("/bin/chmod"));
    for (raw_stat, expected_arg, expected_mode) in [
        ("4755", "755", 0o755u32),
        ("2755", "755", 0o755u32),
        ("1644", "644", 0o644u32),
    ] {
        let bin_dir = dir.path().join(format!("bin-special-{raw_stat}"));
        std::fs::create_dir(&bin_dir).unwrap();
        let chmod_log = dir.path().join(format!("chmod-{raw_stat}.log"));
        let fake_stat = bin_dir.join("stat");
        std::fs::write(
            &fake_stat,
            format!("#!/bin/sh\nprintf '%s\\n' {raw_stat}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&fake_stat, std::fs::Permissions::from_mode(0o755)).unwrap();
        let wrap_chmod = bin_dir.join("chmod");
        std::fs::write(
            &wrap_chmod,
            format!(
                "#!/bin/sh\nprintf '%s' \"$1\" > {}\nexec {} \"$@\"\n",
                shell_single_quote(chmod_log.to_str().unwrap()),
                shell_single_quote(real_chmod.to_str().unwrap()),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrap_chmod, std::fs::Permissions::from_mode(0o755)).unwrap();

        let target = dir.path().join(format!("special-{raw_stat}.sh"));
        let tmp = dir.path().join(format!("special-{raw_stat}.sh.tmp"));
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&tmp, b"new").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).unwrap();

        let script = posix_finalize_staged_write_script(
            target.to_str().unwrap(),
            tmp.to_str().unwrap(),
            EXIT_SYMLINK,
        );
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .env("PATH", format!("{}:{base_path}", bin_dir.display()))
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_to_string(&chmod_log).unwrap(), expected_arg);
        let actual = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(actual & 0o777, expected_mode);
        assert_eq!(actual & 0o7000, 0);
    }

    // Unreadable/empty/invalid stat on an existing file fails closed to 0600.
    for (label, stat_body) in [
        ("exit1", "#!/bin/sh\nexit 1\n"),
        ("empty", "#!/bin/sh\nexit 0\n"),
        ("invalid", "#!/bin/sh\nprintf 'bad\\n'\n"),
    ] {
        let bin_dir = dir.path().join(format!("bin-stat-{label}"));
        std::fs::create_dir(&bin_dir).unwrap();
        let fake_stat = bin_dir.join("stat");
        std::fs::write(&fake_stat, stat_body).unwrap();
        std::fs::set_permissions(&fake_stat, std::fs::Permissions::from_mode(0o755)).unwrap();

        let target = dir.path().join(format!("failclosed-{label}.env"));
        let tmp = dir.path().join(format!("failclosed-{label}.env.tmp"));
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(&tmp, b"new").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();

        let script = posix_finalize_staged_write_script(
            target.to_str().unwrap(),
            tmp.to_str().unwrap(),
            EXIT_SYMLINK,
        );
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .env("PATH", format!("{}:{base_path}", bin_dir.display()))
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    // Failed chmod returns non-zero, cleans up tmp, and leaves target intact.
    let fail_chmod_bin = dir.path().join("bin-fail-chmod");
    std::fs::create_dir(&fail_chmod_bin).unwrap();
    let fake_chmod = fail_chmod_bin.join("chmod");
    std::fs::write(&fake_chmod, "#!/bin/sh\necho 'denied' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&fake_chmod, std::fs::Permissions::from_mode(0o755)).unwrap();

    let target = dir.path().join("chmod-fail.conf");
    let tmp = dir.path().join("chmod-fail.conf.tmp");
    std::fs::write(&target, b"original").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&tmp, b"replacement").unwrap();

    let script = posix_finalize_staged_write_script(
        target.to_str().unwrap(),
        tmp.to_str().unwrap(),
        EXIT_SYMLINK,
    );
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .env("PATH", format!("{}:{base_path}", fail_chmod_bin.display()))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!tmp.exists());
    assert_eq!(std::fs::read(&target).unwrap(), b"original");
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o644
    );

    // Symlink target returns EXIT_SYMLINK, removes tmp, and leaves real file untouched.
    let real = dir.path().join("real-fc.txt");
    std::fs::write(&real, b"keep").unwrap();
    let link = dir.path().join("link-fc.txt");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let link_tmp = dir.path().join("link-fc.txt.tmp");
    std::fs::write(&link_tmp, b"evil").unwrap();
    let script = posix_finalize_staged_write_script(
        link.to_str().unwrap(),
        link_tmp.to_str().unwrap(),
        EXIT_SYMLINK,
    );
    let status = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(EXIT_SYMLINK));
    assert!(!link_tmp.exists());
    assert_eq!(std::fs::read(&real).unwrap(), b"keep");
}

#![allow(clippy::unwrap_used, clippy::expect_used)]

use {
    super::{
        ReadTool,
        pdf::test_fixtures::{minimal_valid_pdf_with_catalog_nesting, multi_page_pdf},
    },
    crate::{
        exec::ExecResult,
        fs::{
            FsPathPolicy, FsToolsContext, new_fs_state, register_fs_tools,
            sandbox_bridge::test_helpers::MockSandbox,
        },
        sandbox::{
            DockerSandbox, RestrictedHostSandbox, Sandbox, SandboxConfig, SandboxRouter,
            WorkspaceMount,
        },
    },
    base64::{Engine as _, engine::general_purpose::STANDARD as BASE64},
    moltis_agents::tool_registry::{AgentTool, ToolRegistry},
    serde_json::json,
    std::sync::Arc,
};

async fn sandboxed_router(backend: Arc<dyn Sandbox>, session_key: &str) -> Arc<SandboxRouter> {
    let router = Arc::new(SandboxRouter::with_backend(
        SandboxConfig::default(),
        backend,
    ));
    router.set_override(session_key, true).await;
    router
}

fn ok_exec_with_bytes(bytes: &[u8]) -> ExecResult {
    ExecResult {
        stdout: BASE64.encode(bytes),
        stderr: String::new(),
        exit_code: 0,
    }
}

#[tokio::test]
async fn sandbox_read_pdf_extracts_text_from_valid_pdf() {
    let pdf_bytes = minimal_valid_pdf_with_catalog_nesting(Some("Sandbox Invoice 99"), 0, false);
    let mock = MockSandbox::new(vec![ok_exec_with_bytes(&pdf_bytes)]);
    let router = sandboxed_router(mock.clone(), "discord:dm:1").await;

    let mut registry = ToolRegistry::new();
    register_fs_tools(&mut registry, FsToolsContext {
        sandbox_router: Some(router),
        ..FsToolsContext::default()
    });

    let read = registry.get("Read").unwrap();
    let value = read
        .execute(json!({
            "file_path": "/home/sandbox/media/invoice.pdf",
            "_session_key": "discord:dm:1",
        }))
        .await
        .unwrap();

    assert_eq!(value["kind"], "pdf");
    assert_eq!(value["file_path"], "/home/sandbox/media/invoice.pdf");
    assert_eq!(value["total_pages"], 1);
    assert_eq!(value["pages_returned"], 1);
    assert_eq!(value["start_page"], 1);
    assert_eq!(value["end_page"], 1);
    assert_eq!(value["truncated"], false);
    assert_eq!(value["has_text"], true);
    assert!(
        value["content"]
            .as_str()
            .unwrap()
            .contains("Sandbox Invoice 99")
    );
    let cmd = mock
        .last_command()
        .expect("sandbox bridge should be invoked");
    assert!(cmd.contains("/home/sandbox/media/invoice.pdf"));
}

#[tokio::test]
async fn sandbox_read_pdf_extracts_text_from_compressed_flate_pdf() {
    let pdf_bytes =
        minimal_valid_pdf_with_catalog_nesting(Some("Compressed FlateDecode Report"), 0, true);
    let mock = MockSandbox::new(vec![ok_exec_with_bytes(&pdf_bytes)]);
    let router = sandboxed_router(mock.clone(), "telegram:1").await;

    let tool = ReadTool::new().with_sandbox_router(router);
    let value = tool
        .execute(json!({
            "file_path": "/home/sandbox/media/report.PDF",
            "_session_key": "telegram:1",
        }))
        .await
        .unwrap();

    assert_eq!(value["kind"], "pdf");
    assert_eq!(value["has_text"], true);
    assert!(
        value["content"]
            .as_str()
            .unwrap()
            .contains("Compressed FlateDecode Report")
    );
}

#[tokio::test]
async fn sandbox_read_pdf_matches_unsandboxed_output_shape() {
    let pdf_bytes = multi_page_pdf(&[Some("Alpha Page One"), Some("Beta Page Two")]);
    let dir = tempfile::tempdir().unwrap();
    let host_pdf = dir.path().join("same.pdf");
    std::fs::write(&host_pdf, &pdf_bytes).unwrap();

    let host_tool = ReadTool::new();
    let host_value = host_tool
        .execute(json!({
            "file_path": host_pdf.to_str().unwrap(),
            "pages": "1-2",
        }))
        .await
        .unwrap();

    let mock = MockSandbox::new(vec![ok_exec_with_bytes(&pdf_bytes)]);
    let router = sandboxed_router(mock, "sandboxed").await;
    let sandbox_tool = ReadTool::new().with_sandbox_router(router);
    let sandbox_value = sandbox_tool
        .execute(json!({
            "file_path": "/home/sandbox/same.pdf",
            "pages": "1-2",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();

    for key in [
        "kind",
        "total_pages",
        "pages_returned",
        "start_page",
        "end_page",
        "truncated",
        "has_text",
        "content",
    ] {
        assert_eq!(
            host_value[key], sandbox_value[key],
            "field '{key}' differed between host and sandboxed PDF reads"
        );
    }
}

#[tokio::test]
async fn sandbox_read_pdf_supports_page_range_and_validates_before_bridge() {
    let pdf_bytes = multi_page_pdf(&[Some("First Page"), Some("Second Page"), Some("Third Page")]);
    let mock = MockSandbox::new(vec![
        ok_exec_with_bytes(&pdf_bytes),
        ok_exec_with_bytes(&pdf_bytes),
    ]);
    let router = sandboxed_router(mock.clone(), "sandboxed").await;
    let tool = ReadTool::new().with_sandbox_router(router);

    // Invalid page ranges must fail fast without touching the sandbox.
    assert!(
        tool.execute(json!({
            "file_path": "/home/sandbox/doc.pdf",
            "pages": "0",
            "_session_key": "sandboxed",
        }))
        .await
        .is_err()
    );
    assert!(
        tool.execute(json!({
            "file_path": "/home/sandbox/doc.pdf",
            "pages": "3-1",
            "_session_key": "sandboxed",
        }))
        .await
        .is_err()
    );
    assert!(
        mock.last_command().is_none(),
        "invalid page range must fail before invoking sandbox"
    );

    // Valid single-page slice.
    let page2 = tool
        .execute(json!({
            "file_path": "/home/sandbox/doc.pdf",
            "pages": "2",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(page2["kind"], "pdf");
    assert_eq!(page2["total_pages"], 3);
    assert_eq!(page2["pages_returned"], 1);
    assert_eq!(page2["start_page"], 2);
    assert_eq!(page2["end_page"], 2);
    assert_eq!(page2["truncated"], true);
    let content = page2["content"].as_str().unwrap();
    assert!(content.contains("Second Page"));
    assert!(!content.contains("First Page"));
    assert!(!content.contains("Third Page"));

    // Out-of-range page.
    let oob = tool
        .execute(json!({
            "file_path": "/home/sandbox/doc.pdf",
            "pages": "5",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(oob["kind"], "pdf");
    assert_eq!(oob["pages_returned"], 0);
    assert!(
        oob["error"]
            .as_str()
            .unwrap()
            .contains("exceeds total pages")
    );
}

#[tokio::test]
async fn sandbox_read_pdf_reports_scanned_pdf_without_text() {
    let scanned_pdf = minimal_valid_pdf_with_catalog_nesting(None, 0, false);
    let mock = MockSandbox::new(vec![ok_exec_with_bytes(&scanned_pdf)]);
    let router = sandboxed_router(mock, "whatsapp:1").await;

    let tool = ReadTool::new().with_sandbox_router(router);
    let value = tool
        .execute(json!({
            "file_path": "/home/sandbox/media/scan.pdf",
            "_session_key": "whatsapp:1",
        }))
        .await
        .unwrap();

    assert_eq!(value["kind"], "pdf");
    assert_eq!(value["total_pages"], 1);
    assert_eq!(value["has_text"], false);
    assert_eq!(value["content"], "");
    let msg = value["message"].as_str().unwrap().to_ascii_lowercase();
    assert!(
        msg.contains("scanned") || msg.contains("image-only"),
        "expected scan explanation, got: {msg}"
    );
}

#[tokio::test]
async fn sandbox_read_pdf_enforces_size_limits_and_host_size_limits() {
    // 1. Sandbox reports EXIT_TOO_LARGE (13).
    let mock = MockSandbox::new(vec![ExecResult {
        stdout: String::new(),
        stderr: "2048\n".to_string(),
        exit_code: 13,
    }]);
    let router = sandboxed_router(mock, "sandboxed").await;
    let tool = ReadTool::new()
        .with_sandbox_router(router)
        .with_max_read_bytes(1024);

    let value = tool
        .execute(json!({
            "file_path": "/home/sandbox/huge.pdf",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(value["kind"], "too_large");
    assert_eq!(value["bytes"], 2048);
    assert_eq!(value["max_bytes"], 1024);

    // 2. Post-read defense-in-depth cap if a sandbox returns oversized bytes.
    let pdf_bytes = minimal_valid_pdf_with_catalog_nesting(Some("Too big"), 0, false);
    let mock_oversized = MockSandbox::new(vec![ok_exec_with_bytes(&pdf_bytes)]);
    let router_oversized = sandboxed_router(mock_oversized, "sandboxed").await;
    let capped_tool = ReadTool::new()
        .with_sandbox_router(router_oversized)
        .with_max_read_bytes(64);
    let capped_value = capped_tool
        .execute(json!({
            "file_path": "/home/sandbox/oversized.pdf",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(capped_value["kind"], "too_large");
    assert!(capped_value["bytes"].as_u64().unwrap() > 64);
    assert_eq!(capped_value["max_bytes"], 64);

    // 3. Host PDF read also enforces max_read_bytes.
    let dir = tempfile::tempdir().unwrap();
    let host_pdf = dir.path().join("host-big.pdf");
    std::fs::write(&host_pdf, &pdf_bytes).unwrap();
    let host_tool = ReadTool::new().with_max_read_bytes(64);
    let host_value = host_tool
        .execute(json!({ "file_path": host_pdf.to_str().unwrap() }))
        .await
        .unwrap();
    assert_eq!(host_value["kind"], "too_large");
}

#[tokio::test]
async fn sandbox_read_pdf_enforces_path_policy_and_rejects_traversal() {
    let policy = FsPathPolicy::new(&["/data/uploads/**".to_string()], &[
        "/data/secrets/**".to_string()
    ])
    .unwrap();
    let mock = MockSandbox::new(vec![]);
    let router = sandboxed_router(mock.clone(), "sandboxed").await;

    let tool = ReadTool::new()
        .with_path_policy(policy)
        .with_sandbox_router(router);

    // Direct denied path.
    let denied = tool
        .execute(json!({
            "file_path": "/data/secrets/payroll.pdf",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(denied["kind"], "path_denied");

    // Traversal escaping allow_paths into deny_paths.
    let traversal = tool
        .execute(json!({
            "file_path": "/data/uploads/../secrets/payroll.pdf",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(traversal["kind"], "path_denied");

    // Traversal stepping through a denied directory back into allow_paths.
    let deny_prefix_traversal = tool
        .execute(json!({
            "file_path": "/data/secrets/../uploads/ok.pdf",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(deny_prefix_traversal["kind"], "path_denied");

    // Relative path traversal must error at require_absolute.
    let rel_err = tool
        .execute(json!({
            "file_path": "../secrets/payroll.pdf",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap_err();
    assert!(rel_err.to_string().contains("must be an absolute path"));

    assert!(
        mock.last_command().is_none(),
        "denied or invalid PDF paths must never reach the sandbox"
    );
}

#[tokio::test]
async fn sandbox_read_pdf_restricted_host_reads_allowed_and_blocks_traversal() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("allowed.pdf");
    std::fs::write(
        &pdf_path,
        minimal_valid_pdf_with_catalog_nesting(Some("Restricted Host PDF"), 0, true),
    )
    .unwrap();

    let backend: Arc<dyn Sandbox> = Arc::new(RestrictedHostSandbox::new(SandboxConfig::default()));
    let router = sandboxed_router(backend, "rh-pdf").await;
    let tool = ReadTool::new().with_sandbox_router(router);

    let ok = tool
        .execute(json!({
            "file_path": pdf_path.to_str().unwrap(),
            "_session_key": "rh-pdf",
        }))
        .await
        .unwrap();
    assert_eq!(ok["kind"], "pdf");
    assert!(
        ok["content"]
            .as_str()
            .unwrap()
            .contains("Restricted Host PDF")
    );

    // Path traversal escaping /tmp to /etc must be rejected by RestrictedHostSandbox.
    let err = tool
        .execute(json!({
            "file_path": "/tmp/../etc/secret.pdf",
            "_session_key": "rh-pdf",
        }))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("outside the allowed directories"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn sandbox_read_pdf_handles_corrupt_non_pdf_and_fs_errors() {
    let mock = MockSandbox::new(vec![
        ok_exec_with_bytes(b"plain text masquerading as pdf"),
        ok_exec_with_bytes(b"%PDF-1.4\n1 0 obj\n<< /Broken"),
        ok_exec_with_bytes(b""),
        ExecResult {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: 10, // EXIT_NOT_FOUND
        },
        ExecResult {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: 11, // EXIT_PERMISSION_DENIED
        },
        ExecResult {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: 12, // EXIT_NOT_REGULAR_FILE
        },
    ]);
    let router = sandboxed_router(mock, "sandboxed").await;
    let tool = ReadTool::new().with_sandbox_router(router);

    for (path, expected_kind) in [
        ("/home/sandbox/fake.pdf", "pdf_error"),
        ("/home/sandbox/corrupt.pdf", "pdf_error"),
        ("/home/sandbox/empty.pdf", "pdf_error"),
        ("/home/sandbox/missing.pdf", "not_found"),
        ("/home/sandbox/secret.pdf", "permission_denied"),
        ("/home/sandbox/folder.pdf", "not_regular_file"),
    ] {
        let value = tool
            .execute(json!({
                "file_path": path,
                "_session_key": "sandboxed",
            }))
            .await
            .unwrap();
        assert_eq!(
            value["kind"], expected_kind,
            "unexpected payload for {path}: {value}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn sandbox_read_pdf_blocks_host_symlink_escape_in_mounted_workspace() {
    use std::os::unix::fs::PermissionsExt as _;

    let temp_dir = tempfile::tempdir().unwrap();
    let host_data_dir = temp_dir.path().join("moltis-data");
    let media_dir = host_data_dir.join("media");
    let outside_dir = temp_dir.path().join("outside");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    let legit_pdf = media_dir.join("legit.pdf");
    std::fs::write(
        &legit_pdf,
        minimal_valid_pdf_with_catalog_nesting(Some("Inside Workspace PDF"), 0, false),
    )
    .unwrap();

    let secret_pdf = outside_dir.join("host-secret.pdf");
    std::fs::write(
        &secret_pdf,
        minimal_valid_pdf_with_catalog_nesting(Some("TOP SECRET HOST DATA"), 0, false),
    )
    .unwrap();

    let escape_link = media_dir.join("escape.pdf");
    std::os::unix::fs::symlink(&secret_pdf, &escape_link).unwrap();

    // Fake OCI CLI that accepts container startup (`inspect` miss -> `rm`/`run`)
    // and reports NotFound (exit 10) for any in-container `exec` fallback probe,
    // proving DockerSandbox refused the host shortcut for symlinks / `..` and
    // never read `host-secret.pdf` from the host filesystem.
    let fake_cli = temp_dir.path().join("fake-docker");
    std::fs::write(
        &fake_cli,
        "#!/bin/sh\n\
         case \"$1\" in\n\
           inspect) exit 1 ;;\n\
           rm|run) exit 0 ;;\n\
           exec) exit 10 ;;\n\
           *) exit 1 ;;\n\
         esac\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&fake_cli).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&fake_cli, perms).unwrap();
    let fake_cli_str: &'static str =
        Box::leak(fake_cli.to_string_lossy().into_owned().into_boxed_str());

    let docker = DockerSandbox::with_cli(
        SandboxConfig {
            workspace_mount: WorkspaceMount::Ro,
            host_data_dir: Some(host_data_dir),
            ..Default::default()
        },
        fake_cli_str,
    );
    let backend: Arc<dyn Sandbox> = Arc::new(docker);
    let router = sandboxed_router(backend, "symlink-test").await;
    let tool = ReadTool::new().with_sandbox_router(router);

    // Legitimate file inside the mounted workspace succeeds.
    let guest_legit = moltis_config::data_dir().join("media/legit.pdf");
    let ok = tool
        .execute(json!({
            "file_path": guest_legit.to_str().unwrap(),
            "_session_key": "symlink-test",
        }))
        .await
        .unwrap();
    assert_eq!(ok["kind"], "pdf");
    assert!(
        ok["content"]
            .as_str()
            .unwrap()
            .contains("Inside Workspace PDF")
    );

    // Symlink escaping the mount root must NEVER leak host-secret.pdf.
    let guest_escape = moltis_config::data_dir().join("media/escape.pdf");
    let escaped = tool
        .execute(json!({
            "file_path": guest_escape.to_str().unwrap(),
            "_session_key": "symlink-test",
        }))
        .await
        .unwrap();
    assert_eq!(escaped["kind"], "not_found");
    assert!(
        !escaped.to_string().contains("TOP SECRET HOST DATA"),
        "symlink escape must never expose outside host PDF content"
    );

    // Parent-dir traversal escaping the mount root must also never read from host.
    let guest_traversal = format!(
        "{}/media/../../outside/host-secret.pdf",
        moltis_config::data_dir().display()
    );
    let traversed = tool
        .execute(json!({
            "file_path": guest_traversal,
            "_session_key": "symlink-test",
        }))
        .await
        .unwrap();
    assert_eq!(traversed["kind"], "not_found");
    assert!(
        !traversed.to_string().contains("TOP SECRET HOST DATA"),
        "parent-dir traversal must never expose outside host PDF content"
    );
}

#[tokio::test]
async fn sandbox_read_image_remains_unsupported_without_claiming_pdf_unsupported() {
    let policy = FsPathPolicy::new(&["/home/sandbox/**".to_string()], &[]).unwrap();
    let mock = MockSandbox::new(vec![]);
    let router = sandboxed_router(mock, "sandboxed").await;
    let tool = ReadTool::new()
        .with_path_policy(policy)
        .with_sandbox_router(router);

    // Path traversal on image path is denied by path_policy before unsupported_in_sandbox.
    let denied = tool
        .execute(json!({
            "file_path": "/home/sandbox/../etc/photo.png",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(denied["kind"], "path_denied");

    // Allowed image path still returns unsupported_in_sandbox, mentioning only images.
    let unsupported = tool
        .execute(json!({
            "file_path": "/home/sandbox/photo.png",
            "_session_key": "sandboxed",
        }))
        .await
        .unwrap();
    assert_eq!(unsupported["kind"], "unsupported_in_sandbox");
    let err = unsupported["error"].as_str().unwrap();
    assert!(err.contains("Image"));
    assert!(
        !err.to_ascii_lowercase().contains("pdf"),
        "image unsupported_in_sandbox error should no longer claim PDFs are unsupported: {err}"
    );
}

#[tokio::test]
async fn sandbox_read_pdf_records_fs_state_without_false_loop_warning_on_paging() {
    let pdf_bytes = multi_page_pdf(&[Some("Page 1"), Some("Page 2"), Some("Page 3")]);
    let mock = MockSandbox::new(vec![
        ok_exec_with_bytes(&pdf_bytes),
        ok_exec_with_bytes(&pdf_bytes),
        ok_exec_with_bytes(&pdf_bytes),
    ]);
    let router = sandboxed_router(mock, "paged-session").await;
    let state = new_fs_state(true);
    let tool = ReadTool::new()
        .with_sandbox_router(router)
        .with_fs_state(state.clone());

    for page in ["1", "2", "3"] {
        let value = tool
            .execute(json!({
                "file_path": "/home/sandbox/book.pdf",
                "pages": page,
                "_session_key": "paged-session",
            }))
            .await
            .unwrap();
        assert_eq!(value["kind"], "pdf");
        assert!(
            value.get("loop_warning").is_none(),
            "paging through distinct PDF pages should not trigger loop_warning"
        );
    }

    let guard = state.lock().unwrap();
    assert!(guard.has_been_read(
        "paged-session",
        std::path::Path::new("/home/sandbox/book.pdf")
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn sandbox_read_pdf_rejects_symlink_dot_dot_policy_bypass_and_restricted_host_escape() {
    let dir = tempfile::tempdir().unwrap();
    let base = tokio::fs::canonicalize(dir.path()).await.unwrap();
    let uploads = base.join("uploads");
    let staging = base.join("staging");
    let private_ab = base.join("private/a/b");
    let private_uploads = base.join("private/uploads");
    std::fs::create_dir_all(&uploads).unwrap();
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::create_dir_all(&private_ab).unwrap();
    std::fs::create_dir_all(&private_uploads).unwrap();

    // Place a secret PDF in private/uploads/doc.pdf and symlink staging/link -> private/a/b.
    // Lexically, `<base>/staging/link/../../uploads/doc.pdf` collapses to `<base>/uploads/doc.pdf`,
    // whereas the OS kernel resolves it to `<base>/private/uploads/doc.pdf`.
    std::fs::write(
        private_uploads.join("doc.pdf"),
        minimal_valid_pdf_with_catalog_nesting(Some("PRIVATE OUTSIDE UPLOADS"), 0, false),
    )
    .unwrap();
    std::os::unix::fs::symlink(&private_ab, staging.join("link")).unwrap();

    let allow_glob = format!("{}/**", uploads.display());
    let policy = FsPathPolicy::new(&[allow_glob], &[]).unwrap();
    let backend: Arc<dyn Sandbox> = Arc::new(RestrictedHostSandbox::new(SandboxConfig::default()));
    let router = sandboxed_router(backend.clone(), "bypass-test").await;
    let tool = ReadTool::new()
        .with_path_policy(policy)
        .with_sandbox_router(router);

    let tricky_path = format!("{}/link/../../uploads/doc.pdf", staging.display());
    let denied = tool
        .execute(json!({
            "file_path": tricky_path,
            "_session_key": "bypass-test",
        }))
        .await
        .unwrap();
    assert_eq!(denied["kind"], "path_denied");
    assert!(!denied.to_string().contains("PRIVATE OUTSIDE UPLOADS"));

    // Without FsPathPolicy, RestrictedHostSandbox must still block symlinks
    // inside /tmp pointing outside allowed roots (e.g. /etc/passwd).
    let etc_link = base.join("escape.pdf");
    std::os::unix::fs::symlink("/etc/passwd", &etc_link).unwrap();
    let router_no_policy = sandboxed_router(backend, "rh-symlink").await;
    let tool_no_policy = ReadTool::new().with_sandbox_router(router_no_policy);
    let err = tool_no_policy
        .execute(json!({
            "file_path": etc_link.to_str().unwrap(),
            "_session_key": "rh-symlink",
        }))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("outside the allowed directories"),
        "expected restricted-host symlink rejection, got: {err}"
    );
}

#[tokio::test]
async fn sandbox_read_pdf_rejects_decompression_bomb() {
    use {
        super::pdf::{MAX_PDF_DECOMPRESSED_STREAM_BYTES, test_fixtures::build_single_stream_pdf},
        std::io::Write as _,
    };

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let chunk = vec![b'A'; 64 * 1024];
    let mut written = 0usize;
    while written <= MAX_PDF_DECOMPRESSED_STREAM_BYTES + 256 * 1024 {
        encoder.write_all(&chunk).unwrap();
        written += chunk.len();
    }
    let bomb = build_single_stream_pdf(&encoder.finish().unwrap(), " /Filter /FlateDecode", 0);

    let mock = MockSandbox::new(vec![ok_exec_with_bytes(&bomb)]);
    let router = sandboxed_router(mock, "bomb-session").await;
    let tool = ReadTool::new().with_sandbox_router(router);

    let value = tool
        .execute(json!({
            "file_path": "/home/sandbox/media/bomb.pdf",
            "_session_key": "bomb-session",
        }))
        .await
        .unwrap();
    assert_eq!(value["kind"], "pdf_error");
    assert!(
        value["error"]
            .as_str()
            .unwrap()
            .contains("maximum decompressed size")
    );
}

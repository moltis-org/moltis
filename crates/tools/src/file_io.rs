//! Shared file-reading logic for tools that read from host or sandbox filesystems.
//!
//! Used by `send_image` and `send_document` to read files consistently,
//! with sandbox routing and size validation.

use {
    std::{io::Write as _, path::Path, sync::Arc},
    tracing::warn,
};

use crate::{
    Result,
    error::Error,
    sandbox::{
        SandboxRouter,
        file_system::{SandboxReadResult, sandbox_file_system_for_session},
    },
};

/// 20 MB — Telegram's maximum file upload size.
pub const MAX_FILE_SIZE: u64 = 20 * 1024 * 1024;

/// Read a file from the host filesystem with size validation.
pub async fn read_host_file(path: &str) -> Result<Vec<u8>> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|e| Error::message(format!("cannot access '{path}': {e}")))?;

    if !meta.is_file() {
        return Err(Error::message(format!("'{path}' is not a regular file")));
    }

    if meta.len() > MAX_FILE_SIZE {
        return Err(Error::message(format!(
            "file is too large ({:.1} MB) — maximum is {:.0} MB",
            meta.len() as f64 / (1024.0 * 1024.0),
            MAX_FILE_SIZE as f64 / (1024.0 * 1024.0),
        )));
    }

    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| Error::message(format!("failed to read '{path}': {e}")))?;

    // Post-read size guard against TOCTOU races.
    if bytes.len() as u64 > MAX_FILE_SIZE {
        return Err(Error::message(format!(
            "file is too large ({:.1} MB) — maximum is {:.0} MB",
            bytes.len() as f64 / (1024.0 * 1024.0),
            MAX_FILE_SIZE as f64 / (1024.0 * 1024.0),
        )));
    }

    Ok(bytes)
}

/// Read a file from a sandbox container, returning the raw bytes.
pub async fn read_sandbox_file(
    router: &SandboxRouter,
    session_key: &str,
    path: &str,
) -> Result<Vec<u8>> {
    let sandbox_fs = sandbox_file_system_for_session(router, session_key).await?;
    let read_result = sandbox_fs
        .read_file(path, MAX_FILE_SIZE)
        .await
        .map_err(|error| Error::message(format!("cannot access '{path}' in sandbox: {error}")))?;
    let bytes = match read_result {
        SandboxReadResult::Ok(bytes) => bytes,
        SandboxReadResult::NotFound => {
            return Err(Error::message(format!(
                "cannot access '{path}' in sandbox: file does not exist"
            )));
        },
        SandboxReadResult::PermissionDenied => {
            return Err(Error::message(format!(
                "cannot access '{path}' in sandbox: insufficient permissions to access file"
            )));
        },
        SandboxReadResult::NotRegularFile => {
            return Err(Error::message(format!(
                "cannot access '{path}' in sandbox: path is not a regular file"
            )));
        },
        SandboxReadResult::TooLarge(size) => {
            return Err(Error::message(format!(
                "file is too large ({:.1} MB) — maximum is {:.0} MB",
                size as f64 / (1024.0 * 1024.0),
                MAX_FILE_SIZE as f64 / (1024.0 * 1024.0),
            )));
        },
    };

    if bytes.len() as u64 > MAX_FILE_SIZE {
        return Err(Error::message(format!(
            "file is too large ({:.1} MB) — maximum is {:.0} MB",
            bytes.len() as f64 / (1024.0 * 1024.0),
            MAX_FILE_SIZE as f64 / (1024.0 * 1024.0),
        )));
    }

    Ok(bytes)
}

/// Read a file for a session, routing through sandbox if the session is sandboxed.
pub async fn read_file_for_session(
    sandbox_router: Option<&Arc<SandboxRouter>>,
    session_key: &str,
    path: &str,
    tool_name: &str,
) -> Result<Vec<u8>> {
    let Some(router) = sandbox_router else {
        return read_host_file(path).await;
    };

    if !router.is_sandboxed(session_key).await {
        return read_host_file(path).await;
    }

    match read_sandbox_file(router, session_key, path).await {
        Ok(bytes) => Ok(bytes),
        Err(error) => {
            warn!(
                session_key,
                path,
                error = %error,
                "{tool_name} failed to read from sandbox"
            );
            Err(error)
        },
    }
}

/// Escape a string for safe use inside single quotes in a POSIX shell.
pub fn shell_single_quote(input: &str) -> String {
    crate::sandbox::file_system::shell_single_quote(input)
}

/// Normalize permissions captured from an existing regular file before applying
/// them to a replacement temporary file.
///
/// On Unix, this keeps only the standard `rwxrwxrwx` mode bits (`0o777`),
/// dropping special bits (`setuid`/`setgid`/`sticky`) and file-type bits so
/// atomic edits match POSIX `write(2)` semantics and do not fail with `EPERM`
/// on foreign-group setgid files.
pub(crate) fn preserved_permissions(perms: &std::fs::Permissions) -> std::fs::Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::Permissions::from_mode(perms.mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        perms.clone()
    }
}

/// Inspect `path` without following symlinks and return the permissions to
/// restore onto a replacement temporary file.
///
/// Returns `Ok(None)` when `path` does not exist yet or is not a regular file.
pub(crate) fn existing_file_permissions(path: &Path) -> Result<Option<std::fs::Permissions>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Error::message(format!(
                "failed to inspect permissions of '{}': {error}",
                path.display()
            )));
        },
    };

    if !meta.file_type().is_file() {
        return Ok(None);
    }

    Ok(Some(preserved_permissions(&meta.permissions())))
}

/// Create a sibling temporary file in `parent` for atomic persistence.
///
/// - When overwriting an existing file (`existing_perms.is_some()`), the temp
///   file is created with `0o600` via [`tempfile::NamedTempFile::new_in`] so
///   restricted files are never briefly exposed before permissions are
///   restored.
/// - When creating a brand-new file (`existing_perms.is_none()`), the temp file
///   is created via `OpenOptions::create_new(true)` so the OS kernel atomically
///   applies the process `umask` without a process-wide `umask(2)` race.
pub(crate) fn create_atomic_temp_file(
    parent: &Path,
    existing_perms: Option<&std::fs::Permissions>,
) -> Result<tempfile::NamedTempFile> {
    if existing_perms.is_some() {
        tempfile::NamedTempFile::new_in(parent).map_err(|e| {
            Error::message(format!(
                "failed to create temp file in '{}': {e}",
                parent.display()
            ))
        })
    } else {
        tempfile::Builder::new()
            .make_in(parent, |tmp_path| {
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(tmp_path)
            })
            .map_err(|e| {
                Error::message(format!(
                    "failed to create temp file in '{}': {e}",
                    parent.display()
                ))
            })
    }
}

/// Write `bytes` to `path` atomically via a sibling temp file + rename,
/// preserving existing regular-file permissions before `persist` and respecting
/// default `umask` permissions when creating a brand-new file.
pub(crate) fn write_atomic_preserving_permissions_blocking(
    path: &Path,
    parent: &Path,
    bytes: &[u8],
) -> Result<()> {
    let existing_perms = existing_file_permissions(path)?;
    let mut tmp = create_atomic_temp_file(parent, existing_perms.as_ref())?;
    tmp.write_all(bytes)
        .map_err(|e| Error::message(format!("failed to write temp file: {e}")))?;
    if let Some(perms) = existing_perms {
        tmp.as_file().set_permissions(perms).map_err(|e| {
            Error::message(format!(
                "failed to preserve permissions for '{}': {e}",
                path.display()
            ))
        })?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|e| Error::message(format!("failed to fsync temp file: {e}")))?;
    tmp.persist(path)
        .map_err(|e| Error::message(format!("failed to persist '{}': {e}", path.display())))?;
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {super::*, std::io::Write, tempfile};

    #[test]
    fn shell_single_quote_simple() {
        assert_eq!(shell_single_quote("hello"), "'hello'");
    }

    #[test]
    fn shell_single_quote_with_quotes() {
        assert_eq!(shell_single_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn shell_single_quote_empty() {
        assert_eq!(shell_single_quote(""), "''");
    }

    #[tokio::test]
    async fn read_host_file_success() {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(b"hello world").unwrap();

        let bytes = read_host_file(tmp.path().to_str().unwrap()).await.unwrap();
        assert_eq!(bytes, b"hello world");
    }

    #[tokio::test]
    async fn read_host_file_nonexistent() {
        let err = read_host_file("/tmp/does-not-exist-file-io-test-987654.bin")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("cannot access"));
    }

    #[tokio::test]
    async fn read_host_file_too_large() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.bin");
        let f = std::fs::File::create(&path).unwrap();
        f.set_len(MAX_FILE_SIZE + 1).unwrap();

        let err = read_host_file(path.to_str().unwrap()).await.unwrap_err();
        assert!(err.to_string().contains("too large"));
    }

    #[tokio::test]
    async fn read_host_file_not_regular() {
        let dir = tempfile::tempdir().unwrap();
        let err = read_host_file(dir.path().to_str().unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not a regular file"));
    }

    #[cfg(unix)]
    #[test]
    fn preserved_permissions_masks_special_bits() {
        use std::os::unix::fs::PermissionsExt as _;

        for (raw, expected) in [
            (0o644, 0o644),
            (0o755, 0o755),
            (0o640, 0o640),
            (0o600, 0o600),
            (0o4755, 0o755),
            (0o2755, 0o755),
            (0o1644, 0o644),
            (0o100644, 0o644),
        ] {
            let perms = std::fs::Permissions::from_mode(raw);
            let normalized = preserved_permissions(&perms);
            assert_eq!(normalized.mode(), expected, "raw mode {raw:06o}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn existing_file_permissions_ignores_missing_dirs_and_symlinks() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.txt");
        assert!(existing_file_permissions(&missing).unwrap().is_none());
        assert!(existing_file_permissions(dir.path()).unwrap().is_none());

        let real = dir.path().join("real.sh");
        std::fs::write(&real, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();

        let link = dir.path().join("link.sh");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(existing_file_permissions(&link).unwrap().is_none());

        let perms = existing_file_permissions(&real).unwrap().unwrap();
        assert_eq!(perms.mode(), 0o755);
    }
}

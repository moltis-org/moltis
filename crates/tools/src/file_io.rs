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

/// File permissions (and, on Unix, group ownership) captured from an existing
/// regular file so an atomic temp-file replacement can restore them safely.
#[derive(Debug, Clone)]
pub(crate) struct ExistingFileMetadata {
    permissions: std::fs::Permissions,
    #[cfg(unix)]
    gid: u32,
}

impl ExistingFileMetadata {
    fn from_metadata(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;

        Self {
            permissions: preserved_permissions(&meta.permissions()),
            #[cfg(unix)]
            gid: meta.gid(),
        }
    }

    #[cfg(unix)]
    pub(crate) fn from_raw_mode_and_gid(raw_mode: u32, gid: u32) -> Self {
        use std::os::unix::fs::PermissionsExt as _;

        Self {
            permissions: std::fs::Permissions::from_mode(raw_mode & 0o777),
            gid,
        }
    }

    #[cfg(test)]
    pub(crate) fn permissions(&self) -> &std::fs::Permissions {
        &self.permissions
    }

    #[cfg(all(test, unix))]
    pub(crate) fn gid(&self) -> u32 {
        self.gid
    }
}

/// Inspect `path` without following symlinks and return the permissions (and on
/// Unix, group ownership) to restore onto a replacement temporary file.
///
/// Returns `Ok(None)` when `path` does not exist yet or is not a regular file.
pub(crate) fn existing_file_metadata(path: &Path) -> Result<Option<ExistingFileMetadata>> {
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

    Ok(Some(ExistingFileMetadata::from_metadata(&meta)))
}

/// Create a sibling temporary file in `parent` with owner-only (`0o600`)
/// permissions for atomic persistence.
///
/// Both overwrites and brand-new files start at `0o600` so restricted files are
/// never briefly exposed before metadata restoration and newly created
/// agent-written files (such as `.env` files, keys, or tokens) are never
/// world-readable by default.
pub(crate) fn create_atomic_temp_file(parent: &Path) -> Result<tempfile::NamedTempFile> {
    tempfile::NamedTempFile::new_in(parent).map_err(|e| {
        Error::message(format!(
            "failed to create temp file in '{}': {e}",
            parent.display()
        ))
    })
}

/// Returns `true` when POSIX group permission bits differ from world ("other")
/// permission bits, meaning a file's group ID affects access-control decisions.
#[cfg(unix)]
fn group_differs_from_other(mode: u32) -> bool {
    let group_bits = (mode >> 3) & 0o7;
    let other_bits = mode & 0o7;
    group_bits != other_bits
}

#[cfg(unix)]
fn restore_unix_group_and_mode_with<FChown, FChmod>(
    tmp_gid: u32,
    orig_gid: u32,
    mode: u32,
    display_path: &str,
    mut fchown_group: FChown,
    mut fchmod_mode: FChmod,
) -> Result<()>
where
    FChown: FnMut(u32) -> std::io::Result<()>,
    FChmod: FnMut(u32) -> std::io::Result<()>,
{
    let sanitized_mode = mode & 0o777;
    if tmp_gid != orig_gid
        && let Err(error) = fchown_group(orig_gid)
        && group_differs_from_other(sanitized_mode)
    {
        return Err(Error::message(format!(
            "failed to preserve group ownership (gid {orig_gid}) before restoring mode {sanitized_mode:04o} for '{display_path}': {error}"
        )));
    }
    fchmod_mode(sanitized_mode).map_err(|error| {
        Error::message(format!(
            "failed to preserve permissions for '{display_path}': {error}"
        ))
    })
}

/// Restore existing file permissions (and on Unix, group ownership when the
/// temporary file inherited a different group) onto an open `0o600` temporary
/// file descriptor before `sync_all` and atomic rename.
///
/// On Unix, if the original file's group differs from the temp file's inherited
/// group, `fchown` is attempted before applying mode bits so a group-restricted
/// file (such as `0640`) can never grant access to an unintended group. When
/// `fchown` fails and the group bits differ from the world bits, this fails
/// closed without widening the temporary file's `0o600` mode.
pub(crate) fn apply_preserved_metadata(
    file: &std::fs::File,
    existing: &ExistingFileMetadata,
    display_path: &str,
) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let mode = existing.permissions.mode() & 0o777;
        let tmp_stat = rustix::fs::fstat(file).map_err(|error| {
            Error::message(format!(
                "failed to inspect temporary file metadata for '{display_path}': {error}"
            ))
        })?;
        restore_unix_group_and_mode_with(
            tmp_stat.st_gid,
            existing.gid,
            mode,
            display_path,
            |target_gid| {
                if target_gid == u32::MAX {
                    return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
                }
                rustix::fs::fchown(file, None, Some(rustix::fs::Gid::from_raw(target_gid)))
                    .map_err(std::io::Error::from)
            },
            |target_mode| file.set_permissions(std::fs::Permissions::from_mode(target_mode)),
        )
    }
    #[cfg(not(unix))]
    {
        file.set_permissions(existing.permissions.clone())
            .map_err(|error| {
                Error::message(format!(
                    "failed to preserve permissions for '{display_path}': {error}"
                ))
            })
    }
}

/// Write `bytes` to `path` atomically via a sibling temp file + rename,
/// preserving existing regular-file permissions (and group ownership on Unix)
/// before `persist` and creating brand-new files owner-only (`0o600`).
pub(crate) fn write_atomic_preserving_permissions_blocking(
    path: &Path,
    parent: &Path,
    bytes: &[u8],
) -> Result<()> {
    let existing_meta = existing_file_metadata(path)?;
    let mut tmp = create_atomic_temp_file(parent)?;
    tmp.write_all(bytes)
        .map_err(|e| Error::message(format!("failed to write temp file: {e}")))?;
    if let Some(ref existing) = existing_meta {
        apply_preserved_metadata(tmp.as_file(), existing, &path.display().to_string())?;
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
    fn existing_file_metadata_ignores_missing_dirs_and_symlinks() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.txt");
        assert!(existing_file_metadata(&missing).unwrap().is_none());
        assert!(existing_file_metadata(dir.path()).unwrap().is_none());

        let real = dir.path().join("real.sh");
        std::fs::write(&real, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();

        let link = dir.path().join("link.sh");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(existing_file_metadata(&link).unwrap().is_none());

        let meta = existing_file_metadata(&real).unwrap().unwrap();
        assert_eq!(meta.permissions().mode(), 0o755);
        assert_eq!(meta.gid(), std::fs::metadata(&real).unwrap().gid());
    }

    #[cfg(unix)]
    fn user_gids() -> Vec<u32> {
        let Ok(output) = std::process::Command::new("id").arg("-G").output() else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .filter_map(|s| s.parse::<u32>().ok())
            .collect()
    }

    #[cfg(unix)]
    fn secondary_gid_different_from(base_gid: u32) -> Option<u32> {
        user_gids().into_iter().find(|&gid| gid != base_gid)
    }

    #[cfg(unix)]
    #[test]
    fn restore_unix_group_and_mode_enforces_group_safety_on_mismatch() {
        use std::cell::RefCell;

        // Same gid skips fchown and applies mode directly.
        let events = RefCell::new(Vec::new());
        restore_unix_group_and_mode_with(
            20,
            20,
            0o640,
            "/tmp/same.conf",
            |gid| {
                events.borrow_mut().push(format!("chown:{gid}"));
                Ok(())
            },
            |mode| {
                events.borrow_mut().push(format!("chmod:{mode:04o}"));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*events.borrow(), vec!["chmod:0640"]);

        // Different gid calls fchown BEFORE fchmod.
        let events = RefCell::new(Vec::new());
        restore_unix_group_and_mode_with(
            20,
            80,
            0o2640,
            "/tmp/group.conf",
            |gid| {
                events.borrow_mut().push(format!("chown:{gid}"));
                Ok(())
            },
            |mode| {
                events.borrow_mut().push(format!("chmod:{mode:04o}"));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*events.borrow(), vec!["chown:80", "chmod:0640"]);

        // When fchown fails with EPERM and group bits differ from other bits,
        // fail closed without ever invoking fchmod.
        for mode in [0o640, 0o660, 0o664, 0o750, 0o775, 0o440, 0o604, 0o2640] {
            let mut chmod_called = false;
            let err = restore_unix_group_and_mode_with(
                20,
                999,
                mode,
                "/tmp/restricted.conf",
                |_| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                |_| {
                    chmod_called = true;
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(
                !chmod_called,
                "fchmod must not be called when fchown fails for mode {mode:04o}"
            );
            assert!(
                err.to_string()
                    .contains("failed to preserve group ownership"),
                "unexpected error for mode {mode:04o}: {err}"
            );
        }

        // When fchown fails with EPERM but group bits equal other bits, gid
        // cannot grant extra group access, so applying the masked mode is safe.
        for (raw_mode, expected) in [
            (0o600, 0o600),
            (0o644, 0o644),
            (0o755, 0o755),
            (0o444, 0o444),
            (0o000, 0o000),
            (0o4755, 0o755),
        ] {
            let mut applied_mode = None;
            restore_unix_group_and_mode_with(
                20,
                999,
                raw_mode,
                "/tmp/non-group-restricted.conf",
                |_| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                |mode| {
                    applied_mode = Some(mode);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(applied_mode, Some(expected));
        }
    }

    #[cfg(unix)]
    #[test]
    fn apply_preserved_metadata_fails_safely_when_group_cannot_be_restored() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let tmp = create_atomic_temp_file(dir.path()).unwrap();

        // Invalid sentinel gid fails closed on every user (including root) and
        // leaves the temp file at 0600.
        let invalid = ExistingFileMetadata::from_raw_mode_and_gid(0o640, u32::MAX);
        let err =
            apply_preserved_metadata(tmp.as_file(), &invalid, "/tmp/sentinel.conf").unwrap_err();
        assert!(
            err.to_string()
                .contains("failed to preserve group ownership")
        );
        assert_eq!(
            tmp.as_file().metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );

        // When unprivileged, also exercise real kernel EPERM from fchown on a
        // foreign gid outside the process's supplementary groups.
        let gids = user_gids();
        if !gids.is_empty()
            && let Some(foreign_gid) = (1..65_534u32).find(|g| !gids.contains(g))
        {
            let foreign = ExistingFileMetadata::from_raw_mode_and_gid(0o640, foreign_gid);
            if rustix::fs::fchown(
                tmp.as_file(),
                None,
                Some(rustix::fs::Gid::from_raw(foreign_gid)),
            )
            .is_err()
            {
                let err = apply_preserved_metadata(tmp.as_file(), &foreign, "/tmp/foreign.conf")
                    .unwrap_err();
                assert!(
                    err.to_string()
                        .contains("failed to preserve group ownership")
                );
                assert_eq!(
                    tmp.as_file().metadata().unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn write_atomic_new_file_defaults_to_0600() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("secret.env");
        write_atomic_preserving_permissions_blocking(&target, dir.path(), b"API_KEY=secret\n")
            .unwrap();
        let actual = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            actual, 0o600,
            "brand-new file must default to 0600, got {actual:04o}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn write_atomic_preserves_original_group_on_group_restricted_file() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

        let dir = tempfile::tempdir().unwrap();
        let probe = dir.path().join("probe.txt");
        std::fs::write(&probe, b"p").unwrap();
        let inherited_gid = std::fs::metadata(&probe).unwrap().gid();
        let Some(alt_gid) = secondary_gid_different_from(inherited_gid) else {
            return;
        };

        let target = dir.path().join("group-secret.conf");
        std::fs::write(&target, b"old").unwrap();
        let f = std::fs::File::open(&target).unwrap();
        rustix::fs::fchown(&f, None, Some(rustix::fs::Gid::from_raw(alt_gid))).unwrap();
        drop(f);
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();

        assert_eq!(std::fs::metadata(&target).unwrap().gid(), alt_gid);

        write_atomic_preserving_permissions_blocking(&target, dir.path(), b"updated").unwrap();

        let meta = std::fs::metadata(&target).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o640);
        assert_eq!(
            meta.gid(),
            alt_gid,
            "replacement 0640 file changed group from {alt_gid} to {}",
            meta.gid()
        );
    }
}

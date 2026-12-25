//! Rooted, symlink-safe host file writes for mounted sandbox paths.
//!
//! When a container backend shortcuts a guest write onto a host bind mount
//! (`workspace_mount = "rw"` or home persistence), an agent executing inside
//! the container could attempt a TOCTOU symlink-swap race on a subdirectory
//! under the shared bind mount between path validation and file persistence.
//!
//! On Unix, [`native_host_write_file_within_root`] eliminates that race by
//! opening the mount root directory descriptor and traversing every child
//! component strictly with `openat(..., O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`,
//! creating the temporary file inside the pinned parent directory descriptor,
//! checking the target with `statat(..., AT_SYMLINK_NOFOLLOW)`, and committing
//! via `renameat` on the same directory descriptor.

use {
    serde_json::Value,
    std::path::{Component, Path},
};

use crate::{
    Result, error::Error, fs::protected_paths::protected_fs_mutation_reason,
    sandbox::file_system::path_denied_payload,
};

#[derive(Debug)]
enum RootedWriteOutcome {
    Written,
    SymlinkDenied,
    ProtectedDenied(&'static str),
}

/// Write `content` to `host_root.join(relative_path)` without following any
/// symbolic links beneath `host_root`.
///
/// Returns `Ok(None)` on success, `Ok(Some(payload))` when blocked by symlink
/// or protected-path policy, or `Err(_)` on I/O failures (allowing container
/// backends to fall back when a translated host path is inaccessible).
pub(crate) async fn native_host_write_file_within_root(
    host_root: &Path,
    relative_path: &Path,
    display_path: &str,
    content: &[u8],
) -> Result<Option<Value>> {
    let components: Vec<std::ffi::OsString> = relative_path
        .components()
        .map(|component| match component {
            Component::Normal(part) => Some(part.to_os_string()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            Error::message(format!(
                "refusing rooted host write for '{display_path}': relative path contains non-normal components"
            ))
        })?;

    if components.is_empty() {
        return Err(Error::message(format!(
            "refusing rooted host write for '{display_path}': path points to mount root directory"
        )));
    }

    let joined = host_root.join(relative_path);
    if let Some(reason) = protected_fs_mutation_reason(&joined) {
        return Ok(Some(path_denied_payload(display_path, reason)));
    }

    let root = host_root.to_path_buf();
    let rel = relative_path.to_path_buf();
    let display = display_path.to_string();
    let bytes = content.to_vec();

    let outcome = tokio::task::spawn_blocking(move || -> Result<RootedWriteOutcome> {
        write_within_root_blocking(&root, &rel, &components, &display, &bytes)
    })
    .await
    .map_err(|error| Error::message(format!("blocking rooted write task failed: {error}")))??;

    match outcome {
        RootedWriteOutcome::Written => Ok(None),
        RootedWriteOutcome::SymlinkDenied => Ok(Some(path_denied_payload(
            display_path,
            "native host write rejects symlinks within mounted sandbox root",
        ))),
        RootedWriteOutcome::ProtectedDenied(reason) => {
            Ok(Some(path_denied_payload(display_path, reason)))
        },
    }
}

#[cfg(unix)]
fn write_within_root_blocking(
    host_root: &Path,
    relative_path: &Path,
    components: &[std::ffi::OsString],
    display_path: &str,
    bytes: &[u8],
) -> Result<RootedWriteOutcome> {
    use {
        rustix::{
            fd::OwnedFd,
            fs::{AtFlags, CWD, FileType, Mode, OFlags, openat, renameat, statat, unlinkat},
            io::Errno,
        },
        std::io::Write as _,
    };

    struct TempAtGuard<'a> {
        dir_fd: &'a OwnedFd,
        name: String,
        armed: bool,
    }

    impl Drop for TempAtGuard<'_> {
        fn drop(&mut self) {
            if self.armed {
                let _ = unlinkat(self.dir_fd, &self.name, AtFlags::empty());
            }
        }
    }

    let Some((file_name, parent_components)) = components.split_last() else {
        return Err(Error::message(format!(
            "cannot resolve file name for '{display_path}'"
        )));
    };

    // Open the trusted mount root directory. OS-level symlinks above the root
    // (such as `/var -> /private/var` on macOS) are allowed; every component
    // beneath `root_fd` is traversed strictly with `O_NOFOLLOW`.
    let mut current_fd = openat(
        CWD,
        host_root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| match error {
        Errno::NOENT => Error::message(format!(
            "cannot resolve mount root of '{display_path}': directory does not exist on host"
        )),
        Errno::NOTDIR => Error::message(format!(
            "cannot resolve mount root of '{display_path}': mount root is not a directory on host"
        )),
        other => Error::message(format!(
            "failed to open mount root '{}' for '{display_path}': {other}",
            host_root.display()
        )),
    })?;

    // Re-check protected-path policy against the canonical mount root plus the
    // strictly-normal relative path (guaranteed symlink-free after the walk).
    let canonical_root =
        std::fs::canonicalize(host_root).unwrap_or_else(|_| host_root.to_path_buf());
    if let Some(reason) = protected_fs_mutation_reason(&canonical_root.join(relative_path)) {
        return Ok(RootedWriteOutcome::ProtectedDenied(reason));
    }

    for component in parent_components {
        match openat(
            &current_fd,
            component.as_os_str(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(next_fd) => current_fd = next_fd,
            Err(Errno::LOOP) => return Ok(RootedWriteOutcome::SymlinkDenied),
            Err(Errno::NOTDIR) => {
                // Some Unix kernels return ENOTDIR instead of ELOOP for
                // `O_DIRECTORY | O_NOFOLLOW` on a symlink; distinguish them.
                if let Ok(st) = statat(
                    &current_fd,
                    component.as_os_str(),
                    AtFlags::SYMLINK_NOFOLLOW,
                ) && FileType::from_raw_mode(st.st_mode) == FileType::Symlink
                {
                    return Ok(RootedWriteOutcome::SymlinkDenied);
                }
                return Err(Error::message(format!(
                    "cannot resolve parent of '{display_path}': parent is not a directory on host"
                )));
            },
            Err(Errno::NOENT) => {
                return Err(Error::message(format!(
                    "cannot resolve parent of '{display_path}': directory does not exist on host"
                )));
            },
            Err(other) => {
                return Err(Error::message(format!(
                    "failed to inspect parent of '{display_path}': {other}"
                )));
            },
        }
    }

    // Reject if the target path already exists as a symbolic link, and capture
    // existing regular-file permissions and group ownership so the replacement
    // preserves them safely.
    let existing_meta = match statat(
        &current_fd,
        file_name.as_os_str(),
        AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(st) => {
            let file_type = FileType::from_raw_mode(st.st_mode);
            if file_type == FileType::Symlink {
                return Ok(RootedWriteOutcome::SymlinkDenied);
            }
            if file_type == FileType::RegularFile {
                Some(crate::file_io::ExistingFileMetadata::from_raw_mode_and_gid(
                    u32::from(st.st_mode),
                    st.st_gid,
                ))
            } else {
                None
            }
        },
        Err(Errno::NOENT) => None,
        Err(other) => {
            return Err(Error::message(format!(
                "failed to inspect target '{display_path}': {other}"
            )));
        },
    };

    // Create a unique temp file directly inside the pinned parent directory fd
    // with owner-only (`0o600`) permissions. Both overwrites (before metadata
    // restoration) and brand-new files start owner-only so restricted or
    // secret-bearing files are never world-readable.
    let (tmp_name, tmp_fd) = {
        let mut created = None;
        for _ in 0..8 {
            let candidate = format!(".moltis-tmp-{}", uuid::Uuid::new_v4().simple());
            match openat(
                &current_fd,
                &candidate,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            ) {
                Ok(fd) => {
                    created = Some((candidate, fd));
                    break;
                },
                Err(Errno::EXIST) => continue,
                Err(other) => {
                    return Err(Error::message(format!(
                        "failed to create temp file for '{display_path}': {other}"
                    )));
                },
            }
        }
        created.ok_or_else(|| {
            Error::message(format!(
                "failed to allocate unique temp file for '{display_path}'"
            ))
        })?
    };

    let mut guard = TempAtGuard {
        dir_fd: &current_fd,
        name: tmp_name,
        armed: true,
    };

    let mut file = std::fs::File::from(tmp_fd);
    file.write_all(bytes)
        .map_err(|error| Error::message(format!("failed to write temp file: {error}")))?;

    // Re-check destination right before applying metadata and atomic renameat
    // to reject concurrent symlink swaps, without adopting permissions from a
    // racing file created after the initial check.
    match statat(
        &current_fd,
        file_name.as_os_str(),
        AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::Symlink => {
            return Ok(RootedWriteOutcome::SymlinkDenied);
        },
        Ok(_) | Err(Errno::NOENT) => {},
        Err(other) => {
            return Err(Error::message(format!(
                "failed to inspect target '{display_path}': {other}"
            )));
        },
    }
    if let Some(ref existing) = existing_meta {
        crate::file_io::apply_preserved_metadata(&file, existing, display_path)?;
    }
    file.sync_all()
        .map_err(|error| Error::message(format!("failed to fsync temp file: {error}")))?;
    drop(file);

    renameat(&current_fd, &guard.name, &current_fd, file_name.as_os_str()).map_err(|error| {
        Error::message(format!("failed to persist file '{display_path}': {error}"))
    })?;
    guard.armed = false;

    Ok(RootedWriteOutcome::Written)
}

#[cfg(not(unix))]
fn write_within_root_blocking(
    host_root: &Path,
    relative_path: &Path,
    _components: &[std::ffi::OsString],
    display_path: &str,
    bytes: &[u8],
) -> Result<RootedWriteOutcome> {
    use std::io::Write as _;

    let target = host_root.join(relative_path);
    let parent = target.parent().ok_or_else(|| {
        Error::message(format!(
            "cannot resolve parent of '{display_path}': directory does not exist on host"
        ))
    })?;
    if !parent.is_dir() {
        return Err(Error::message(format!(
            "cannot resolve parent of '{display_path}': directory does not exist on host"
        )));
    }
    if !crate::sandbox::paths::host_path_stays_within_root(host_root, &target) {
        return Ok(RootedWriteOutcome::SymlinkDenied);
    }
    if let Some(reason) = protected_fs_mutation_reason(&target) {
        return Ok(RootedWriteOutcome::ProtectedDenied(reason));
    }

    let existing_meta = crate::file_io::existing_file_metadata(&target)?;
    let mut tmp = crate::file_io::create_atomic_temp_file(parent)?;
    tmp.write_all(bytes)
        .map_err(|error| Error::message(format!("failed to write temp file: {error}")))?;
    if let Some(ref existing) = existing_meta {
        crate::file_io::apply_preserved_metadata(
            tmp.as_file(),
            existing,
            &target.display().to_string(),
        )?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|error| Error::message(format!("failed to fsync temp file: {error}")))?;

    if !crate::sandbox::paths::host_path_stays_within_root(host_root, &target) {
        return Ok(RootedWriteOutcome::SymlinkDenied);
    }
    if let Some(reason) = protected_fs_mutation_reason(&target) {
        return Ok(RootedWriteOutcome::ProtectedDenied(reason));
    }
    if std::fs::symlink_metadata(&target)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Ok(RootedWriteOutcome::SymlinkDenied);
    }

    tmp.persist(&target).map_err(|error| {
        Error::message(format!(
            "failed to persist file '{}': {error}",
            target.display()
        ))
    })?;
    Ok(RootedWriteOutcome::Written)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(all(test, unix))]
mod tests {
    use {super::*, std::os::unix::fs::PermissionsExt as _};

    #[tokio::test]
    async fn native_host_write_file_within_root_preserves_modes_and_defaults_new_0600() {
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

            let outcome = native_host_write_file_within_root(
                dir.path(),
                Path::new(name),
                target.to_str().unwrap(),
                b"new",
            )
            .await
            .unwrap();
            assert!(outcome.is_none());
            assert_eq!(std::fs::read(&target).unwrap(), b"new");
            let actual = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                actual, mode,
                "native_host_write_file_within_root changed permissions on {name}: expected {mode:04o}, got {actual:04o}"
            );
        }

        let outcome = native_host_write_file_within_root(
            dir.path(),
            Path::new("brand-new.txt"),
            "/guest/brand-new.txt",
            b"hello",
        )
        .await
        .unwrap();
        assert!(outcome.is_none());
        let actual = std::fs::metadata(dir.path().join("brand-new.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            actual, 0o600,
            "native_host_write_file_within_root new file should default to 0600, got {actual:04o}"
        );

        // Symlink inside the mount root is still denied and target untouched.
        let real = dir.path().join("real.txt");
        std::fs::write(&real, b"keep").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let denied = native_host_write_file_within_root(
            dir.path(),
            Path::new("link.txt"),
            "/guest/link.txt",
            b"overwrite",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(denied["kind"], "path_denied");
        assert_eq!(std::fs::read(&real).unwrap(), b"keep");
    }

    #[tokio::test]
    async fn native_host_write_file_within_root_preserves_original_group_on_0640_file() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = tempfile::tempdir().unwrap();
        let probe = dir.path().join("probe.txt");
        std::fs::write(&probe, b"p").unwrap();
        let inherited_gid = std::fs::metadata(&probe).unwrap().gid();

        let output = std::process::Command::new("id").arg("-G").output().unwrap();
        let alt_gid = String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .filter_map(|s| s.parse::<u32>().ok())
            .find(|&gid| gid != inherited_gid);
        let Some(alt_gid) = alt_gid else {
            return;
        };

        let target = dir.path().join("group-secret.conf");
        std::fs::write(&target, b"old").unwrap();
        let f = std::fs::File::open(&target).unwrap();
        rustix::fs::fchown(&f, None, Some(rustix::fs::Gid::from_raw(alt_gid))).unwrap();
        drop(f);
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();

        let outcome = native_host_write_file_within_root(
            dir.path(),
            Path::new("group-secret.conf"),
            "/guest/group-secret.conf",
            b"new",
        )
        .await
        .unwrap();
        assert!(outcome.is_none());

        let meta = std::fs::metadata(&target).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o640);
        assert_eq!(
            meta.gid(),
            alt_gid,
            "rooted host writer changed 0640 file group from {alt_gid} to {}",
            meta.gid()
        );
    }

    #[tokio::test]
    async fn native_host_write_file_within_root_fails_safely_on_unrestorable_0640_group() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = tempfile::tempdir().unwrap();
        let probe = dir.path().join("probe.txt");
        std::fs::write(&probe, b"p").unwrap();
        let inherited_gid = std::fs::metadata(&probe).unwrap().gid();

        // Attempt to stage a file that inherits a different group we cannot
        // chown to (e.g., `/tmp` on macOS inherits `wheel` gid 0 while tempdir
        // under `/var/folders` inherits `staff` gid 20). Skip gracefully when
        // running as root or on filesystems where cross-dir rename / different
        // inherited gid is unavailable; deterministic failure coverage also
        // lives in `file_io::tests`.
        let Ok(tmp_dir) = tempfile::tempdir_in("/tmp") else {
            return;
        };
        let foreign_src = tmp_dir.path().join("foreign-0640.conf");
        std::fs::write(&foreign_src, b"original-secret").unwrap();
        let foreign_gid = std::fs::metadata(&foreign_src).unwrap().gid();
        if foreign_gid == inherited_gid {
            return;
        }
        let target = dir.path().join("foreign-0640.conf");
        if std::fs::rename(&foreign_src, &target).is_err() {
            return;
        }
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();

        // Confirm this process actually lacks permission to chown to foreign_gid.
        let probe_file = std::fs::File::open(&probe).unwrap();
        if rustix::fs::fchown(
            &probe_file,
            None,
            Some(rustix::fs::Gid::from_raw(foreign_gid)),
        )
        .is_ok()
        {
            return;
        }
        drop(probe_file);

        let err = native_host_write_file_within_root(
            dir.path(),
            Path::new("foreign-0640.conf"),
            "/guest/foreign-0640.conf",
            b"replacement-secret",
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("failed to preserve group ownership"),
            "unexpected error: {err}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"original-secret");
        let meta = std::fs::metadata(&target).unwrap();
        assert_eq!(meta.gid(), foreign_gid);
        assert_eq!(meta.permissions().mode() & 0o777, 0o640);
    }
}

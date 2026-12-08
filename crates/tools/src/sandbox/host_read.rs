//! Rooted, symlink-safe host file reads and directory listings for sandbox
//! paths constrained by `tools.exec.sandbox.fs_allow_paths`.
//!
//! Checking a path with `canonicalize` and then opening it with plain
//! `tokio::fs::read` / `std::fs::read_dir` leaves a TOCTOU window where an
//! intermediate directory or target file beneath an allowed root can be swapped
//! for a symlink pointing outside `fs_allow_paths`.
//!
//! On Unix, [`native_host_read_file_within_root`] and
//! [`native_host_list_files_within_root`] eliminate that race by opening the
//! canonicalized allowed root directory descriptor and traversing every
//! descendant component strictly with `openat(..., O_NOFOLLOW | O_CLOEXEC)`
//! (and `O_DIRECTORY` for directory hops), reading from or iterating the
//! resulting pinned file descriptor.

use std::path::{Component, Path, PathBuf};

use crate::{
    Result,
    error::Error,
    sandbox::file_system::{SandboxListFilesResult, SandboxReadResult},
};

/// Read `host_root.join(relative_path)` without following any symbolic links
/// beneath `host_root`.
pub(crate) async fn native_host_read_file_within_root(
    host_root: &Path,
    relative_path: &Path,
    display_path: &str,
    max_bytes: u64,
) -> Result<SandboxReadResult> {
    let components = collect_normal_components(relative_path, display_path, "read")?;
    let root = host_root.to_path_buf();
    let display = display_path.to_string();

    tokio::task::spawn_blocking(move || {
        read_within_root_blocking(&root, &components, &display, max_bytes)
    })
    .await
    .map_err(|error| Error::message(format!("blocking rooted read task failed: {error}")))?
}

/// Recursively list regular files under `host_root.join(relative_path)` without
/// following any symbolic links beneath `host_root`.
pub(crate) async fn native_host_list_files_within_root(
    host_root: &Path,
    relative_path: &Path,
    display_root: &str,
) -> Result<SandboxListFilesResult> {
    let components = collect_normal_components(relative_path, display_root, "list_files")?;
    let root = host_root.to_path_buf();
    let display = display_root.to_string();

    tokio::task::spawn_blocking(move || {
        list_files_within_root_blocking(&root, &components, &display)
    })
    .await
    .map_err(|error| Error::message(format!("blocking rooted list_files task failed: {error}")))?
}

fn collect_normal_components(
    relative_path: &Path,
    display_path: &str,
    op: &str,
) -> Result<Vec<std::ffi::OsString>> {
    relative_path
        .components()
        .map(|component| match component {
            Component::Normal(part) => Some(part.to_os_string()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            Error::message(format!(
                "refusing rooted host {op} for '{display_path}': relative path contains non-normal components"
            ))
        })
}

#[cfg(unix)]
fn read_within_root_blocking(
    host_root: &Path,
    components: &[std::ffi::OsString],
    display_path: &str,
    max_bytes: u64,
) -> Result<SandboxReadResult> {
    use rustix::{
        fs::{AtFlags, CWD, FileType, Mode, OFlags, openat, statat},
        io::Errno,
    };

    if components.is_empty() {
        // Explicit single-file allowlist entry (or directory root).
        let fd = match openat(
            CWD,
            host_root,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT | Errno::NOTDIR) => return Ok(SandboxReadResult::NotFound),
            Err(Errno::ACCESS | Errno::PERM) => return Ok(SandboxReadResult::PermissionDenied),
            Err(Errno::LOOP) => {
                return Err(Error::message(format!(
                    "restricted-host sandbox: path '{display_path}' traverses a symbolic link"
                )));
            },
            Err(other) => {
                return Err(Error::message(format!(
                    "failed to open '{display_path}': {other}"
                )));
            },
        };
        return read_from_pinned_fd(fd, max_bytes);
    }

    let Some((file_name, parent_components)) = components.split_last() else {
        return Ok(SandboxReadResult::NotFound);
    };

    let mut current_fd = match openat(
        CWD,
        host_root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT | Errno::NOTDIR) => return Ok(SandboxReadResult::NotFound),
        Err(Errno::ACCESS | Errno::PERM) => return Ok(SandboxReadResult::PermissionDenied),
        Err(other) => {
            return Err(Error::message(format!(
                "failed to open allowed root '{}' for '{display_path}': {other}",
                host_root.display()
            )));
        },
    };

    for component in parent_components {
        match openat(
            &current_fd,
            component.as_os_str(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(next_fd) => current_fd = next_fd,
            Err(Errno::LOOP) => {
                return Err(Error::message(format!(
                    "restricted-host sandbox: path '{display_path}' traverses a symbolic link"
                )));
            },
            Err(Errno::NOTDIR) => {
                if let Ok(st) = statat(
                    &current_fd,
                    component.as_os_str(),
                    AtFlags::SYMLINK_NOFOLLOW,
                ) && FileType::from_raw_mode(st.st_mode) == FileType::Symlink
                {
                    return Err(Error::message(format!(
                        "restricted-host sandbox: path '{display_path}' traverses a symbolic link"
                    )));
                }
                return Ok(SandboxReadResult::NotFound);
            },
            Err(Errno::NOENT) => return Ok(SandboxReadResult::NotFound),
            Err(Errno::ACCESS | Errno::PERM) => return Ok(SandboxReadResult::PermissionDenied),
            Err(other) => {
                return Err(Error::message(format!(
                    "failed to inspect parent of '{display_path}': {other}"
                )));
            },
        }
    }

    let file_fd = match openat(
        &current_fd,
        file_name.as_os_str(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::LOOP) => {
            return Err(Error::message(format!(
                "restricted-host sandbox: path '{display_path}' traverses a symbolic link"
            )));
        },
        Err(Errno::NOENT | Errno::NOTDIR) => return Ok(SandboxReadResult::NotFound),
        Err(Errno::ACCESS | Errno::PERM) => return Ok(SandboxReadResult::PermissionDenied),
        Err(other) => {
            return Err(Error::message(format!(
                "failed to open '{display_path}': {other}"
            )));
        },
    };

    read_from_pinned_fd(file_fd, max_bytes)
}

#[cfg(unix)]
fn read_from_pinned_fd(fd: rustix::fd::OwnedFd, max_bytes: u64) -> Result<SandboxReadResult> {
    use {
        rustix::fs::{FileType, fstat},
        std::io::Read as _,
    };

    let st = fstat(&fd).map_err(|error| Error::message(format!("fstat failed: {error}")))?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Ok(SandboxReadResult::NotRegularFile);
    }
    let size = u64::try_from(st.st_size).unwrap_or(0);
    if size > max_bytes {
        return Ok(SandboxReadResult::TooLarge(size));
    }

    let file = std::fs::File::from(fd);
    let mut bytes = Vec::new();
    let limit = max_bytes.saturating_add(1);
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|error| Error::message(format!("failed to read file: {error}")))?;
    if bytes.len() as u64 > max_bytes {
        return Ok(SandboxReadResult::TooLarge(bytes.len() as u64));
    }
    Ok(SandboxReadResult::Ok(bytes))
}

#[cfg(unix)]
fn list_files_within_root_blocking(
    host_root: &Path,
    components: &[std::ffi::OsString],
    display_root: &str,
) -> Result<SandboxListFilesResult> {
    use {
        rustix::{
            fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, openat, statat},
            io::Errno,
        },
        std::os::unix::ffi::OsStrExt as _,
    };

    let mut current_fd = match openat(
        CWD,
        host_root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(SandboxListFilesResult::complete(Vec::new())),
        Err(Errno::NOTDIR) if components.is_empty() => {
            if let Ok(st) = statat(CWD, host_root, AtFlags::SYMLINK_NOFOLLOW) {
                match FileType::from_raw_mode(st.st_mode) {
                    FileType::RegularFile => {
                        return Ok(SandboxListFilesResult::complete(vec![
                            display_root.to_string(),
                        ]));
                    },
                    FileType::Symlink => {
                        return Err(Error::message(format!(
                            "restricted-host sandbox: path '{display_root}' traverses a symbolic link"
                        )));
                    },
                    _ => {},
                }
            }
            return Ok(SandboxListFilesResult::complete(Vec::new()));
        },
        Err(Errno::NOTDIR) => return Ok(SandboxListFilesResult::complete(Vec::new())),
        Err(other) => {
            return Err(Error::message(format!(
                "sandbox list_files '{display_root}' failed: {other}"
            )));
        },
    };

    for (idx, component) in components.iter().enumerate() {
        let is_last = idx + 1 == components.len();
        match openat(
            &current_fd,
            component.as_os_str(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(next_fd) => current_fd = next_fd,
            Err(Errno::LOOP) => {
                return Err(Error::message(format!(
                    "restricted-host sandbox: path '{display_root}' traverses a symbolic link"
                )));
            },
            Err(Errno::NOTDIR) => {
                if let Ok(st) = statat(
                    &current_fd,
                    component.as_os_str(),
                    AtFlags::SYMLINK_NOFOLLOW,
                ) {
                    match FileType::from_raw_mode(st.st_mode) {
                        FileType::Symlink => {
                            return Err(Error::message(format!(
                                "restricted-host sandbox: path '{display_root}' traverses a symbolic link"
                            )));
                        },
                        FileType::RegularFile if is_last => {
                            return Ok(SandboxListFilesResult::complete(vec![
                                display_root.to_string(),
                            ]));
                        },
                        _ => {},
                    }
                }
                return Ok(SandboxListFilesResult::complete(Vec::new()));
            },
            Err(Errno::NOENT) => return Ok(SandboxListFilesResult::complete(Vec::new())),
            Err(other) => {
                return Err(Error::message(format!(
                    "sandbox list_files '{display_root}' failed: {other}"
                )));
            },
        }
    }

    struct DirFrame {
        dir_fd: rustix::fd::OwnedFd,
        dir_display: PathBuf,
        pending_children: Vec<std::ffi::OsString>,
    }

    let collect_dir_entries = |dir_fd: &rustix::fd::OwnedFd,
                               dir_display: &Path,
                               files: &mut Vec<String>|
     -> Result<Vec<std::ffi::OsString>> {
        let mut child_dirs: Vec<std::ffi::OsString> = Vec::new();
        let dir = Dir::read_from(dir_fd).map_err(|error| {
            Error::message(format!(
                "sandbox list_files '{}' failed: {error}",
                dir_display.display()
            ))
        })?;
        for entry_res in dir {
            let entry = entry_res.map_err(|error| {
                Error::message(format!(
                    "sandbox list_files '{}' failed: {error}",
                    dir_display.display()
                ))
            })?;
            let name_bytes = entry.file_name().to_bytes();
            if name_bytes == b"." || name_bytes == b".." {
                continue;
            }
            let name_os = std::ffi::OsStr::from_bytes(name_bytes).to_os_string();
            let mut ftype = entry.file_type();
            if ftype == FileType::Unknown {
                match statat(dir_fd, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(st) => ftype = FileType::from_raw_mode(st.st_mode),
                    Err(Errno::NOENT) => continue,
                    Err(other) => {
                        return Err(Error::message(format!(
                            "sandbox list_files '{}' failed: {other}",
                            dir_display.join(&name_os).display()
                        )));
                    },
                }
            }
            match ftype {
                FileType::Symlink => continue,
                FileType::Directory => child_dirs.push(name_os),
                FileType::RegularFile => {
                    files.push(dir_display.join(&name_os).display().to_string());
                },
                _ => {},
            }
        }
        Ok(child_dirs)
    };

    // Depth-first walk holding at most one open directory fd per ancestor
    // level (O(depth) instead of O(width)), so wide workspaces never exhaust
    // process file descriptors while still opening every child strictly via
    // `openat(..., O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`.
    let mut files = Vec::new();
    let root_display = PathBuf::from(display_root);
    let root_children = collect_dir_entries(&current_fd, &root_display, &mut files)?;
    let mut stack: Vec<DirFrame> = if root_children.is_empty() {
        Vec::new()
    } else {
        vec![DirFrame {
            dir_fd: current_fd,
            dir_display: root_display,
            pending_children: root_children,
        }]
    };

    while let Some(frame) = stack.last_mut() {
        let Some(child_name) = frame.pending_children.pop() else {
            stack.pop();
            continue;
        };
        let child_display = frame.dir_display.join(&child_name);
        match openat(
            &frame.dir_fd,
            child_name.as_os_str(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(child_fd) => {
                let grandchildren = collect_dir_entries(&child_fd, &child_display, &mut files)?;
                if !grandchildren.is_empty() {
                    stack.push(DirFrame {
                        dir_fd: child_fd,
                        dir_display: child_display,
                        pending_children: grandchildren,
                    });
                }
            },
            // Skip entries concurrently deleted or swapped for a symlink/file.
            Err(Errno::LOOP | Errno::NOTDIR | Errno::NOENT) => continue,
            Err(other) => {
                return Err(Error::message(format!(
                    "sandbox list_files '{}' failed: {other}",
                    child_display.display()
                )));
            },
        }
    }

    files.sort();
    Ok(SandboxListFilesResult::complete(files))
}

#[cfg(not(unix))]
fn read_within_root_blocking(
    host_root: &Path,
    components: &[std::ffi::OsString],
    display_path: &str,
    max_bytes: u64,
) -> Result<SandboxReadResult> {
    use std::io::Read as _;

    let mut target = host_root.to_path_buf();
    for component in components {
        target.push(component);
    }
    if !crate::sandbox::paths::host_path_stays_within_root(host_root, &target) {
        return Err(Error::message(format!(
            "restricted-host sandbox: path '{display_path}' traverses a symbolic link"
        )));
    }
    let meta = match std::fs::symlink_metadata(&target) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SandboxReadResult::NotFound);
        },
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Ok(SandboxReadResult::PermissionDenied);
        },
        Err(error) => {
            return Err(Error::message(format!(
                "failed to inspect '{display_path}': {error}"
            )));
        },
    };
    if meta.file_type().is_symlink() {
        return Err(Error::message(format!(
            "restricted-host sandbox: path '{display_path}' traverses a symbolic link"
        )));
    }
    if !meta.is_file() {
        return Ok(SandboxReadResult::NotRegularFile);
    }
    if meta.len() > max_bytes {
        return Ok(SandboxReadResult::TooLarge(meta.len()));
    }

    let file = std::fs::File::open(&target)
        .map_err(|error| Error::message(format!("failed to open '{display_path}': {error}")))?;
    let mut bytes = Vec::new();
    let limit = max_bytes.saturating_add(1);
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|error| Error::message(format!("failed to read '{display_path}': {error}")))?;
    if bytes.len() as u64 > max_bytes {
        return Ok(SandboxReadResult::TooLarge(bytes.len() as u64));
    }
    Ok(SandboxReadResult::Ok(bytes))
}

#[cfg(not(unix))]
fn list_files_within_root_blocking(
    host_root: &Path,
    components: &[std::ffi::OsString],
    display_root: &str,
) -> Result<SandboxListFilesResult> {
    let mut target = host_root.to_path_buf();
    for component in components {
        target.push(component);
    }
    if !crate::sandbox::paths::host_path_stays_within_root(host_root, &target) {
        return Err(Error::message(format!(
            "restricted-host sandbox: path '{display_root}' traverses a symbolic link"
        )));
    }
    let mut stack = vec![target];
    let mut files = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                files.push(path.display().to_string());
            }
        }
    }
    files.sort();
    Ok(SandboxListFilesResult::complete(files))
}

//! Path resolution, mount detection, and home persistence directories.

use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::{Mutex, OnceLock},
};

use tracing::warn;

use {
    super::{
        containers::{is_cli_available, is_docker_daemon_available, should_use_docker_backend},
        types::{
            HomePersistence, ManagedFilesMount, SANDBOX_FILES_DIR, SANDBOX_HOME_DIR, SandboxConfig,
            SandboxId, WorkspaceMount, sanitize_path_component,
        },
    },
    crate::error::Result,
};

pub(crate) static HOST_DATA_DIR_CACHE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ManagedFilesPath {
    Unmanaged,
    Unavailable,
    ReadOnly(PathBuf),
    ReadWrite(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkspaceHostPath {
    Unmounted,
    ReadOnly(PathBuf),
    ReadWrite(PathBuf),
}

pub(crate) fn configured_host_data_dir(config: &SandboxConfig) -> Option<PathBuf> {
    let guest_data_dir = moltis_config::data_dir();
    let path = config
        .host_data_dir
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())?;
    if path.is_absolute() {
        return Some(path.clone());
    }
    Some(guest_data_dir.join(path))
}

pub(crate) fn host_data_dir_cache() -> &'static Mutex<HashMap<String, PathBuf>> {
    HOST_DATA_DIR_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn detect_host_data_dir(cli: &str, guest_data_dir: &FsPath) -> Option<PathBuf> {
    let cache_key = format!("{cli}:{}", guest_data_dir.display());
    {
        let guard = host_data_dir_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(cached) = guard.get(&cache_key) {
            return Some(cached.clone());
        }
    }

    let detected = moltis_config::container_mounts::detect_host_data_dir_with_references(
        cli,
        guest_data_dir,
        &moltis_config::container_mounts::current_container_references(),
    );

    if let Some(path) = detected.clone() {
        let mut guard = host_data_dir_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.insert(cache_key, path);
    }
    detected
}

pub(crate) fn detected_container_cli(config: &SandboxConfig) -> Option<&'static str> {
    match config.backend.as_str() {
        "docker" => Some("docker"),
        "podman" => Some("podman"),
        "auto" => {
            if is_cli_available("podman") {
                Some("podman")
            } else if should_use_docker_backend(
                is_cli_available("docker"),
                is_docker_daemon_available(),
            ) || is_cli_available("docker")
            {
                Some("docker")
            } else {
                None
            }
        },
        _ => None,
    }
}

pub(crate) fn host_visible_data_dir(config: &SandboxConfig, cli: Option<&str>) -> PathBuf {
    let guest_data_dir = moltis_config::data_dir();
    if let Some(configured) = configured_host_data_dir(config) {
        return configured;
    }
    if let Some(cli) = cli
        && let Some(detected) = detect_host_data_dir(cli, &guest_data_dir)
    {
        return detected;
    }
    guest_data_dir
}

pub(crate) fn host_visible_path(
    config: &SandboxConfig,
    cli: Option<&str>,
    path: &FsPath,
) -> PathBuf {
    let guest_data_dir = moltis_config::data_dir();
    let Ok(relative_path) = path.strip_prefix(&guest_data_dir) else {
        return path.to_path_buf();
    };
    let host_data_dir = host_visible_data_dir(config, cli);
    if relative_path.as_os_str().is_empty() {
        host_data_dir
    } else {
        host_data_dir.join(relative_path)
    }
}

pub(crate) fn host_visible_managed_files_dir(config: &SandboxConfig, cli: Option<&str>) -> PathBuf {
    host_visible_path(config, cli, &moltis_config::managed_files_dir())
}

pub(crate) fn ensure_managed_files_host_dir(
    config: &SandboxConfig,
    cli: Option<&str>,
) -> Result<PathBuf> {
    std::fs::create_dir_all(moltis_config::managed_files_dir())?;
    Ok(host_visible_managed_files_dir(config, cli))
}

#[cfg(target_os = "macos")]
pub(crate) fn ensure_managed_files_none_mask_host_dir(
    config: &SandboxConfig,
    cli: Option<&str>,
) -> Result<PathBuf> {
    let guest_visible = moltis_config::data_dir()
        .join("sandbox")
        .join("masks")
        .join("managed-files-none");
    std::fs::create_dir_all(&guest_visible)?;
    Ok(host_visible_path(config, cli, &guest_visible))
}

fn normalize_guest_path(path: &FsPath) -> PathBuf {
    use std::path::Component;

    path.components()
        .fold(PathBuf::new(), |mut normalized, component| {
            match component {
                Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
                Component::RootDir => normalized.push(FsPath::new(std::path::MAIN_SEPARATOR_STR)),
                Component::CurDir => {},
                Component::ParentDir => {
                    normalized.pop();
                },
                Component::Normal(part) => normalized.push(part),
            }
            normalized
        })
}

pub(crate) fn resolve_managed_files_guest_path_on_host(
    config: &SandboxConfig,
    cli: Option<&str>,
    guest_path: &FsPath,
) -> ManagedFilesPath {
    let normalized = normalize_guest_path(guest_path);
    let canonical_guest_dir = FsPath::new(SANDBOX_FILES_DIR);
    let legacy_guest_dir = moltis_config::managed_files_dir();
    let relative = normalized
        .strip_prefix(canonical_guest_dir)
        .or_else(|_| normalized.strip_prefix(&legacy_guest_dir));
    let Ok(relative) = relative else {
        return ManagedFilesPath::Unmanaged;
    };

    if config.managed_files_mount == ManagedFilesMount::None {
        return ManagedFilesPath::Unavailable;
    }

    let host_path = host_visible_managed_files_dir(config, cli).join(relative);
    match config.managed_files_mount {
        ManagedFilesMount::None => ManagedFilesPath::Unavailable,
        ManagedFilesMount::Ro => ManagedFilesPath::ReadOnly(host_path),
        ManagedFilesMount::Rw => ManagedFilesPath::ReadWrite(host_path),
    }
}

fn relative_is_strictly_normal(path: &FsPath) -> bool {
    use std::path::Component;
    path.components()
        .all(|component| matches!(component, Component::Normal(_)))
}

/// Verify that `candidate` does not escape `root` via symlinks on the host.
///
/// When `root` does not exist on disk (e.g. a translated Docker-in-Docker host
/// path), there are no local symlinks to follow so lexical containment suffices.
/// When `root` exists, the deepest existing ancestor of `candidate` must
/// canonicalize inside `canonicalize(root)`, and no intermediate component may
/// resolve outside `root`.
pub(crate) fn host_path_stays_within_root(root: &FsPath, candidate: &FsPath) -> bool {
    let Ok(canon_root) = std::fs::canonicalize(root) else {
        return candidate.starts_with(root);
    };

    let mut cur = candidate;
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        if let Ok(canon) = std::fs::canonicalize(cur) {
            let mut resolved = canon;
            for part in tail.into_iter().rev() {
                resolved.push(part);
            }
            return resolved.starts_with(&canon_root);
        }
        let Some(name) = cur.file_name() else {
            return false;
        };
        tail.push(name);
        let Some(parent) = cur.parent() else {
            return false;
        };
        cur = parent;
    }
}

pub(crate) fn resolve_workspace_guest_path_policy(
    config: &SandboxConfig,
    cli: Option<&str>,
    guest_path: &FsPath,
) -> WorkspaceHostPath {
    if config.workspace_mount == WorkspaceMount::None {
        return WorkspaceHostPath::Unmounted;
    }
    let normalized = normalize_guest_path(guest_path);
    let guest_workspace_dir = normalize_guest_path(&moltis_config::data_dir());
    let Ok(relative_path) = normalized.strip_prefix(&guest_workspace_dir) else {
        return WorkspaceHostPath::Unmounted;
    };
    if !relative_is_strictly_normal(relative_path) {
        return WorkspaceHostPath::Unmounted;
    }
    let host_workspace_dir = host_visible_data_dir(config, cli);
    let host_path = if relative_path.as_os_str().is_empty() {
        host_workspace_dir.clone()
    } else {
        host_workspace_dir.join(relative_path)
    };
    if !host_path_stays_within_root(&host_workspace_dir, &host_path) {
        return WorkspaceHostPath::Unmounted;
    }
    match config.workspace_mount {
        WorkspaceMount::None => WorkspaceHostPath::Unmounted,
        WorkspaceMount::Ro => WorkspaceHostPath::ReadOnly(host_path),
        WorkspaceMount::Rw => WorkspaceHostPath::ReadWrite(host_path),
    }
}

fn contains_parent_dir(path: &FsPath) -> bool {
    use std::path::Component;
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

/// A guest path resolved to a host bind-mount root plus its strictly-normal
/// relative path beneath that root, enabling TOCTOU-free `openat(..., O_NOFOLLOW)`
/// writes that cannot escape the mount root via concurrent symlink swaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MountedHostPath {
    pub(crate) root: PathBuf,
    pub(crate) relative: PathBuf,
    pub(crate) full: PathBuf,
}

pub(crate) fn resolve_workspace_guest_path_rooted(
    config: &SandboxConfig,
    cli: Option<&str>,
    guest_path: &FsPath,
) -> Option<MountedHostPath> {
    // Do not lexically fold `..` on host bind-mount shortcuts: if a prefix
    // segment is a symlink inside the container, removing `link/..` lexically
    // would target a different file than the container kernel. Fall back to
    // in-container execution instead.
    if contains_parent_dir(guest_path) {
        return None;
    }
    if config.workspace_mount == WorkspaceMount::None {
        return None;
    }
    let normalized = normalize_guest_path(guest_path);
    let guest_workspace_dir = normalize_guest_path(&moltis_config::data_dir());
    let relative_path = normalized.strip_prefix(&guest_workspace_dir).ok()?;
    if !relative_is_strictly_normal(relative_path) {
        return None;
    }
    let host_workspace_dir = host_visible_data_dir(config, cli);
    let host_path = if relative_path.as_os_str().is_empty() {
        host_workspace_dir.clone()
    } else {
        host_workspace_dir.join(relative_path)
    };
    if !host_path_stays_within_root(&host_workspace_dir, &host_path) {
        return None;
    }
    Some(MountedHostPath {
        root: host_workspace_dir,
        relative: relative_path.to_path_buf(),
        full: host_path,
    })
}

#[cfg(test)]
pub(crate) fn resolve_workspace_guest_path_on_host(
    config: &SandboxConfig,
    cli: Option<&str>,
    guest_path: &FsPath,
) -> Option<PathBuf> {
    resolve_workspace_guest_path_rooted(config, cli, guest_path).map(|target| target.full)
}

/// Enforce protected control-plane paths and read-only workspace mounts before
/// any sandbox backend performs a host-side write.
pub(crate) fn check_sandbox_host_write_policy(
    config: &SandboxConfig,
    cli: Option<&str>,
    file_path: &str,
) -> Option<serde_json::Value> {
    if let Some(payload) =
        crate::fs::protected_paths::enforce_protected_mutation_path(FsPath::new(file_path))
    {
        return Some(payload);
    }

    match resolve_workspace_guest_path_policy(config, cli, FsPath::new(file_path)) {
        WorkspaceHostPath::ReadOnly(_) => {
            Some(crate::sandbox::file_system::permission_denied_payload(
                file_path,
                "workspace is mounted read-only in this sandbox",
            ))
        },
        WorkspaceHostPath::ReadWrite(host_path) => {
            crate::fs::protected_paths::enforce_protected_mutation_path(&host_path)
        },
        WorkspaceHostPath::Unmounted => None,
    }
}

/// Mount arguments that shield host hook/checkpoint directories and existing
/// control-plane files read-only inside containers when `workspace_mount = "rw"`.
pub(crate) fn protected_workspace_ro_mask_args(
    host_workspace_dir: &FsPath,
    guest_workspace_dir: &FsPath,
) -> Vec<String> {
    let mut args = vec![
        "--tmpfs".to_string(),
        format!(
            "{}:ro,nosuid,nodev,noexec,size=64k",
            guest_workspace_dir.join("hooks").display()
        ),
        "--tmpfs".to_string(),
        format!(
            "{}:ro,nosuid,nodev,noexec,size=64k",
            guest_workspace_dir.join(".moltis").join("hooks").display()
        ),
        "--tmpfs".to_string(),
        format!(
            "{}:ro,nosuid,nodev,noexec,size=64k",
            guest_workspace_dir.join("checkpoints").display()
        ),
    ];

    for file in crate::fs::protected_paths::PROTECTED_DATA_FILES {
        let guest_file = guest_workspace_dir.join(file);
        let host_file = host_workspace_dir.join(file);
        if guest_file.is_file() || host_file.is_file() {
            args.push("-v".to_string());
            args.push(format!(
                "{}:{}:ro",
                host_file.display(),
                guest_file.display()
            ));
        } else if cfg!(unix) && crate::fs::protected_paths::ALWAYS_MASKED_DATA_FILES.contains(file)
        {
            args.push("-v".to_string());
            args.push(format!("/dev/null:{}:ro", guest_file.display()));
        }
    }

    args
}

pub(crate) fn sandbox_home_persistence_base_dir(
    config: &SandboxConfig,
    cli: Option<&str>,
) -> PathBuf {
    host_visible_path(
        config,
        cli,
        &moltis_config::data_dir().join("sandbox").join("home"),
    )
}

pub(crate) fn default_shared_home_dir(config: &SandboxConfig, cli: Option<&str>) -> PathBuf {
    sandbox_home_persistence_base_dir(config, cli).join("shared")
}

pub(crate) fn resolve_shared_home_dir(config: &SandboxConfig, cli: Option<&str>) -> PathBuf {
    let Some(path) = config
        .shared_home_dir
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())
    else {
        return default_shared_home_dir(config, cli);
    };
    if path.is_absolute() {
        return host_visible_path(config, cli, path);
    }
    host_visible_path(config, cli, &moltis_config::data_dir().join(path))
}

/// Effective host path used when shared home persistence is enabled.
pub fn shared_home_dir_path(config: &SandboxConfig) -> PathBuf {
    resolve_shared_home_dir(config, detected_container_cli(config))
}

pub(crate) fn sandbox_home_persistence_host_dir(
    config: &SandboxConfig,
    cli: Option<&str>,
    id: &SandboxId,
) -> Option<PathBuf> {
    let base = sandbox_home_persistence_base_dir(config, cli);
    match config.home_persistence {
        HomePersistence::Off => None,
        HomePersistence::Shared => Some(resolve_shared_home_dir(config, cli)),
        HomePersistence::Session => {
            Some(base.join("session").join(sanitize_path_component(&id.key)))
        },
    }
}

pub(crate) fn resolve_home_persistence_guest_path_rooted(
    config: &SandboxConfig,
    cli: Option<&str>,
    id: &SandboxId,
    guest_path: &FsPath,
) -> Option<MountedHostPath> {
    // Reject paths containing `..` from taking the host bind-mount shortcut:
    // lexical normalization cannot know whether a preceding component is a
    // symlink inside the container, so falling back to in-container execution
    // prevents both host-escape traversal and silently targeting the wrong file.
    if contains_parent_dir(guest_path) {
        return None;
    }
    let normalized = normalize_guest_path(guest_path);
    let guest_home_dir = FsPath::new(SANDBOX_HOME_DIR);
    let relative_path = normalized.strip_prefix(guest_home_dir).ok()?;
    if !relative_is_strictly_normal(relative_path) {
        return None;
    }
    let host_home_dir = sandbox_home_persistence_host_dir(config, cli, id)?;
    let host_path = if relative_path.as_os_str().is_empty() {
        host_home_dir.clone()
    } else {
        host_home_dir.join(relative_path)
    };
    if !host_path_stays_within_root(&host_home_dir, &host_path) {
        return None;
    }
    Some(MountedHostPath {
        root: host_home_dir,
        relative: relative_path.to_path_buf(),
        full: host_path,
    })
}

#[cfg(test)]
pub(crate) fn resolve_home_persistence_guest_path_on_host(
    config: &SandboxConfig,
    cli: Option<&str>,
    id: &SandboxId,
    guest_path: &FsPath,
) -> Option<PathBuf> {
    resolve_home_persistence_guest_path_rooted(config, cli, id, guest_path)
        .map(|target| target.full)
}

pub(crate) fn guest_visible_sandbox_home_persistence_host_dir(
    config: &SandboxConfig,
    id: &SandboxId,
) -> Option<PathBuf> {
    let base = moltis_config::data_dir().join("sandbox").join("home");
    match config.home_persistence {
        HomePersistence::Off => None,
        HomePersistence::Shared => Some(
            config
                .shared_home_dir
                .as_ref()
                .filter(|path| !path.as_os_str().is_empty())
                .map(|path| {
                    if path.is_absolute() {
                        path.clone()
                    } else {
                        moltis_config::data_dir().join(path)
                    }
                })
                .unwrap_or_else(|| base.join("shared")),
        ),
        HomePersistence::Session => {
            Some(base.join("session").join(sanitize_path_component(&id.key)))
        },
    }
}

pub(crate) fn ensure_sandbox_home_persistence_host_dir(
    config: &SandboxConfig,
    cli: Option<&str>,
    id: &SandboxId,
) -> Result<Option<PathBuf>> {
    let Some(path) = sandbox_home_persistence_host_dir(config, cli, id) else {
        return Ok(None);
    };
    let guest_visible_path = guest_visible_sandbox_home_persistence_host_dir(config, id);
    if let Err(error) = std::fs::create_dir_all(&path) {
        if guest_visible_path.as_ref() == Some(&path) {
            return Err(error.into());
        }
        warn!(
            path = %path.display(),
            %error,
            "could not pre-create translated sandbox persistence path; runtime may create it"
        );
    }
    Ok(Some(path))
}

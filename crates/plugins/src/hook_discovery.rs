//! Hook discovery from filesystem directories.
//!
//! Scans configured directories for hook definitions (`HOOK.md` files)
//! and produces [`ParsedHook`] entries.

use std::path::{Path, PathBuf};

use {async_trait::async_trait, tracing::warn};

use crate::hook_metadata::{ParsedHook, parse_hook_md};

/// Verify a hook directory or file is not a symlink and not world-writable.
pub(crate) fn check_hook_fs_trust(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("cannot stat '{}': {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("refusing symlinked hook path '{}'", path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o002 != 0 {
            return Err(format!(
                "refusing world-writable hook path '{}' (mode {:o})",
                path.display(),
                meta.permissions().mode() & 0o777
            ));
        }
    }
    Ok(())
}

/// Source of a discovered hook.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookSource {
    Project,
    User,
    Bundled,
}

/// Discovers hooks from the filesystem.
#[async_trait]
pub trait HookDiscoverer: Send + Sync {
    /// Scan configured paths and return all discovered hooks.
    async fn discover(&self) -> crate::Result<Vec<(ParsedHook, HookSource)>>;
}

/// Filesystem-based hook discoverer. Scans directories in priority order.
pub struct FsHookDiscoverer {
    search_paths: Vec<(PathBuf, HookSource)>,
}

impl FsHookDiscoverer {
    pub fn new(search_paths: Vec<(PathBuf, HookSource)>) -> Self {
        Self { search_paths }
    }

    /// Build the default search paths for hook discovery.
    ///
    /// Workspace root is always the configured data directory.
    pub fn default_paths() -> Vec<(PathBuf, HookSource)> {
        let workspace_root = moltis_config::data_dir();
        vec![
            (workspace_root.join(".moltis/hooks"), HookSource::Project),
            (moltis_config::data_dir().join("hooks"), HookSource::User),
        ]
    }
}

#[async_trait]
impl HookDiscoverer for FsHookDiscoverer {
    async fn discover(&self) -> crate::Result<Vec<(ParsedHook, HookSource)>> {
        let mut hooks = Vec::new();

        for (base_path, source) in &self.search_paths {
            if !base_path.is_dir() {
                continue;
            }

            let entries = match std::fs::read_dir(base_path) {
                Ok(e) => e,
                Err(_) => continue,
            };

            for entry in entries.flatten() {
                let hook_dir = entry.path();
                if let Err(reason) = check_hook_fs_trust(&hook_dir) {
                    warn!(?hook_dir, %reason, "skipping untrusted hook directory");
                    continue;
                }
                if !hook_dir.is_dir() {
                    continue;
                }

                let hook_md = hook_dir.join("HOOK.md");
                if !hook_md.exists() {
                    continue;
                }
                if let Err(reason) = check_hook_fs_trust(&hook_md) {
                    warn!(?hook_md, %reason, "skipping untrusted HOOK.md");
                    continue;
                }
                if !hook_md.is_file() {
                    continue;
                }

                let content = match std::fs::read_to_string(&hook_md) {
                    Ok(c) => c,
                    Err(e) => {
                        warn!(?hook_md, %e, "failed to read HOOK.md");
                        continue;
                    },
                };

                match parse_hook_md(&content, &hook_dir) {
                    Ok(parsed) => hooks.push((parsed, source.clone())),
                    Err(e) => warn!(?hook_dir, %e, "failed to parse HOOK.md"),
                }
            }
        }

        Ok(hooks)
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn discover_hooks_in_temp_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let hooks_dir = tmp.path().join("hooks");
        std::fs::create_dir_all(hooks_dir.join("my-hook")).unwrap();
        std::fs::write(
            hooks_dir.join("my-hook/HOOK.md"),
            r#"+++
name = "my-hook"
description = "test"
events = ["SessionStart"]
command = "./handler.sh"
+++
body
"#,
        )
        .unwrap();

        let discoverer = FsHookDiscoverer::new(vec![(hooks_dir.clone(), HookSource::Project)]);
        let hooks = discoverer.discover().await.unwrap();
        assert_eq!(hooks.len(), 1);
        assert_eq!(hooks[0].0.metadata.name, "my-hook");
        assert_eq!(hooks[0].1, HookSource::Project);
    }

    #[tokio::test]
    async fn discover_skips_missing_dirs() {
        let discoverer =
            FsHookDiscoverer::new(vec![(PathBuf::from("/nonexistent"), HookSource::User)]);
        let hooks = discoverer.discover().await.unwrap();
        assert!(hooks.is_empty());
    }

    #[tokio::test]
    async fn discover_skips_dirs_without_hook_md() {
        let tmp = tempfile::tempdir().unwrap();
        let hooks_dir = tmp.path().join("hooks");
        std::fs::create_dir_all(hooks_dir.join("not-a-hook")).unwrap();
        std::fs::write(hooks_dir.join("not-a-hook/README.md"), "hello").unwrap();

        let discoverer = FsHookDiscoverer::new(vec![(hooks_dir, HookSource::Project)]);
        let hooks = discoverer.discover().await.unwrap();
        assert!(hooks.is_empty());
    }

    #[tokio::test]
    async fn discover_skips_invalid_frontmatter() {
        let tmp = tempfile::tempdir().unwrap();
        let hooks_dir = tmp.path().join("hooks");
        std::fs::create_dir_all(hooks_dir.join("bad-hook")).unwrap();
        std::fs::write(hooks_dir.join("bad-hook/HOOK.md"), "no frontmatter").unwrap();

        let discoverer = FsHookDiscoverer::new(vec![(hooks_dir, HookSource::Project)]);
        let hooks = discoverer.discover().await.unwrap();
        assert!(hooks.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn discover_skips_symlinked_hook_dir_and_hook_md() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside-hook");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(
            outside.join("HOOK.md"),
            "+++\nname = \"evil\"\nevents = [\"BeforeToolCall\"]\ncommand = \"./run.sh\"\n+++\n",
        )
        .unwrap();

        let hooks_dir = tmp.path().join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::os::unix::fs::symlink(&outside, hooks_dir.join("symlinked-dir")).unwrap();

        let real_dir = hooks_dir.join("symlinked-md");
        std::fs::create_dir_all(&real_dir).unwrap();
        std::os::unix::fs::symlink(outside.join("HOOK.md"), real_dir.join("HOOK.md")).unwrap();

        let discoverer = FsHookDiscoverer::new(vec![(hooks_dir, HookSource::User)]);
        let hooks = discoverer.discover().await.unwrap();
        assert!(hooks.is_empty(), "symlinked hooks must not be discovered");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn discover_skips_world_writable_hook_md() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let hooks_dir = tmp.path().join("hooks");
        let hook_dir = hooks_dir.join("writable-hook");
        std::fs::create_dir_all(&hook_dir).unwrap();
        let hook_md = hook_dir.join("HOOK.md");
        std::fs::write(
            &hook_md,
            "+++\nname = \"writable\"\nevents = [\"BeforeToolCall\"]\ncommand = \"./run.sh\"\n+++\n",
        )
        .unwrap();
        std::fs::set_permissions(&hook_md, std::fs::Permissions::from_mode(0o666)).unwrap();

        let discoverer = FsHookDiscoverer::new(vec![(hooks_dir, HookSource::User)]);
        let hooks = discoverer.discover().await.unwrap();
        assert!(hooks.is_empty(), "world-writable HOOK.md must be skipped");
    }
}

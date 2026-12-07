//! Hard-protected Moltis control-plane paths that agent file-mutation tools
//! must never write, edit, or restore into.
//!
//! Hook scripts (`~/.moltis/hooks/*`, `~/.moltis/.moltis/hooks/*`) execute on
//! the gateway host via `sh -c` on lifecycle events such as `BeforeToolCall`.
//! Config/auth files (`moltis.toml`, `mcp-servers.json`, `credentials.json`,
//! `disabled_hooks.json`, `provider_keys.json`) control hook execution, MCP
//! server spawning, and authentication. Allowing an agent's file-mutation tools
//! to modify these paths turns any file write (including indirect prompt
//! injection) into unsandboxed host code execution.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

/// Sensitive files inside `data_dir()` / `~/.moltis` that control host execution
/// or authentication and must not be mutated by agent fs tools.
pub(crate) const PROTECTED_DATA_FILES: &[&str] = &[
    "disabled_hooks.json",
    "moltis.toml",
    "moltis.yaml",
    "moltis.yml",
    "moltis.json",
    "mcp-servers.json",
    "credentials.json",
    "provider_keys.json",
];

/// Data-dir control files masked read-only inside `workspace_mount = "rw"`
/// containers even before they exist on the host (via `/dev/null` on Unix),
/// preventing a sandboxed process from creating them on disk.
pub(crate) const ALWAYS_MASKED_DATA_FILES: &[&str] =
    &["disabled_hooks.json", "moltis.toml", "mcp-servers.json"];

/// Normalize `.` and `..` lexically without touching the filesystem.
#[must_use]
pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(Path::new(std::path::MAIN_SEPARATOR_STR)),
            Component::CurDir => {},
            Component::ParentDir => {
                out.pop();
            },
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

/// Resolve the deepest existing ancestor via `std::fs::canonicalize` and append
/// the remaining path tail. Returns `None` if no ancestor can be canonicalized.
fn canonicalize_deepest_ancestor(path: &Path) -> Option<PathBuf> {
    let normalized = normalize_lexical(path);
    let mut cur = normalized.as_path();
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        if let Ok(canon) = std::fs::canonicalize(cur) {
            let mut resolved = canon;
            for part in tail.into_iter().rev() {
                resolved.push(part);
            }
            return Some(resolved);
        }
        let name = cur.file_name()?;
        tail.push(name);
        cur = cur.parent()?;
    }
}

/// Expand a base directory into both its lexical normalized form and (if it
/// exists on disk) its canonicalized form, so symlinked roots like `/var` →
/// `/private/var` match reliably.
fn root_variants(base: &Path) -> Vec<PathBuf> {
    let norm = normalize_lexical(base);
    let mut variants = vec![norm.clone()];
    if let Ok(canon) = std::fs::canonicalize(base)
        && canon != norm
    {
        variants.push(canon);
    }
    variants
}

fn check_candidate(candidate: &Path, include_checkpoints: bool) -> Option<&'static str> {
    let data_dir = moltis_config::data_dir();
    for base in root_variants(&data_dir) {
        if candidate.starts_with(base.join("hooks"))
            || candidate.starts_with(base.join(".moltis").join("hooks"))
        {
            return Some("writing to Moltis hooks directory is prohibited");
        }
        if include_checkpoints && candidate.starts_with(base.join("checkpoints")) {
            return Some("writing directly to Moltis checkpoints directory is prohibited");
        }
        for file in PROTECTED_DATA_FILES {
            if candidate == base.join(file) {
                return Some("writing to Moltis control or configuration files is prohibited");
            }
        }
    }

    if let Some(config_dir) = moltis_config::config_dir() {
        for base in root_variants(&config_dir) {
            if candidate.starts_with(&base) {
                return Some("writing to Moltis configuration directory is prohibited");
            }
        }
    }

    if let Some(home) = moltis_config::home_dir() {
        for base in root_variants(&home) {
            let dot_moltis = base.join(".moltis");
            if candidate.starts_with(dot_moltis.join("hooks"))
                || candidate.starts_with(dot_moltis.join(".moltis").join("hooks"))
            {
                return Some("writing to Moltis hooks directory is prohibited");
            }
            if include_checkpoints && candidate.starts_with(dot_moltis.join("checkpoints")) {
                return Some("writing directly to Moltis checkpoints directory is prohibited");
            }
            for file in PROTECTED_DATA_FILES {
                if candidate == dot_moltis.join(file) {
                    return Some("writing to Moltis control or configuration files is prohibited");
                }
            }
            if candidate.starts_with(base.join(".config").join("moltis")) {
                return Some("writing to Moltis configuration directory is prohibited");
            }
        }
    }

    None
}

/// Return a denial reason if `path` targets a protected Moltis hook, config, or
/// control-plane location (including `checkpoints/` for direct agent fs writes).
#[must_use]
pub fn protected_fs_mutation_reason(path: &Path) -> Option<&'static str> {
    let normalized = normalize_lexical(path);
    if let Some(reason) = check_candidate(&normalized, true) {
        return Some(reason);
    }
    if let Some(resolved) = canonicalize_deepest_ancestor(path)
        && resolved != normalized
        && let Some(reason) = check_candidate(&resolved, true)
    {
        return Some(reason);
    }
    None
}

/// Return a denial reason if `path` targets a protected Moltis hook or config
/// location (excludes `checkpoints/` itself so checkpoint restore validation
/// checks the target path accurately).
#[must_use]
pub fn protected_control_path_reason(path: &Path) -> Option<&'static str> {
    let normalized = normalize_lexical(path);
    if let Some(reason) = check_candidate(&normalized, false) {
        return Some(reason);
    }
    if let Some(resolved) = canonicalize_deepest_ancestor(path)
        && resolved != normalized
        && let Some(reason) = check_candidate(&resolved, false)
    {
        return Some(reason);
    }
    None
}

/// Enforce protected control-plane path rules and return a typed `path_denied`
/// payload if the target path is protected.
#[must_use]
pub fn enforce_protected_mutation_path(path: &Path) -> Option<Value> {
    let reason = protected_fs_mutation_reason(path)?;
    Some(json!({
        "kind": "path_denied",
        "file_path": path.to_string_lossy(),
        "error": "path is protected and cannot be modified by agent filesystem tools",
        "detail": reason,
    }))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_hooks_and_control_files_under_data_dir() {
        let data_dir = moltis_config::data_dir();
        assert!(
            protected_fs_mutation_reason(&data_dir.join("hooks/dcg-guard/handler.sh")).is_some()
        );
        assert!(protected_fs_mutation_reason(&data_dir.join("hooks/evil/HOOK.md")).is_some());
        assert!(
            protected_fs_mutation_reason(&data_dir.join(".moltis/hooks/evil/HOOK.md")).is_some()
        );
        assert!(
            protected_fs_mutation_reason(&data_dir.join("memory/../hooks/dcg-guard/handler.sh"))
                .is_some()
        );
        assert!(protected_fs_mutation_reason(&data_dir.join("disabled_hooks.json")).is_some());
        assert!(protected_fs_mutation_reason(&data_dir.join("moltis.toml")).is_some());
        assert!(protected_fs_mutation_reason(&data_dir.join("mcp-servers.json")).is_some());
        assert!(protected_fs_mutation_reason(&data_dir.join("credentials.json")).is_some());
        assert!(
            protected_fs_mutation_reason(&data_dir.join("checkpoints/abc/manifest.json")).is_some()
        );
    }

    #[test]
    fn blocks_config_dir_writes() {
        if let Some(cfg_dir) = moltis_config::config_dir() {
            assert!(protected_fs_mutation_reason(&cfg_dir.join("moltis.toml")).is_some());
            assert!(protected_fs_mutation_reason(&cfg_dir.join("mcp-servers.json")).is_some());
        }
    }

    #[test]
    fn allows_regular_workspace_and_memory_files() {
        let data_dir = moltis_config::data_dir();
        assert!(protected_fs_mutation_reason(&data_dir.join("MEMORY.md")).is_none());
        assert!(protected_fs_mutation_reason(&data_dir.join("memory/notes.md")).is_none());
        assert!(protected_fs_mutation_reason(&data_dir.join("notes/todo.txt")).is_none());
        assert!(protected_fs_mutation_reason(Path::new("/tmp/regular-work.txt")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn detects_symlink_pointing_into_hooks_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = moltis_config::data_dir();
        let hooks_dir = data_dir.join("hooks");
        if std::fs::create_dir_all(&hooks_dir).is_ok() {
            let link = tmp.path().join("sneaky-link");
            std::os::unix::fs::symlink(&hooks_dir, &link).unwrap();
            assert!(
                protected_fs_mutation_reason(&link.join("dcg-guard/handler.sh")).is_some(),
                "symlink into hooks directory must be blocked"
            );
        }
    }
}

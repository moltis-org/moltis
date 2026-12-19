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

/// Additional sensitive files stored in `config_dir()` that must remain
/// protected even when `config_dir()` equals or encloses `data_dir()`.
const PROTECTED_CONFIG_ONLY_FILES: &[&str] = &[
    "oauth_tokens.json",
    "oauth_providers.json",
    "mcp_oauth_registrations.json",
    "kimi_device_id",
    "disabled-models.json",
    "local-llm.json",
    "projects.toml",
];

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

fn check_control_dir(
    candidate: &Path,
    base: &Path,
    include_checkpoints: bool,
) -> Option<&'static str> {
    if candidate.starts_with(base.join("hooks"))
        || candidate.starts_with(base.join(".moltis").join("hooks"))
    {
        return Some("writing to Moltis hooks directory is prohibited");
    }
    if candidate.starts_with(base.join("certs")) {
        return Some("writing to Moltis TLS certificates directory is prohibited");
    }
    if include_checkpoints && candidate.starts_with(base.join("checkpoints")) {
        return Some("writing directly to Moltis checkpoints directory is prohibited");
    }
    for file in PROTECTED_DATA_FILES {
        if candidate == base.join(file) {
            return Some("writing to Moltis control or configuration files is prohibited");
        }
    }
    None
}

fn check_config_dir(
    candidate: &Path,
    config_dir: &Path,
    data_variants: &[PathBuf],
    include_checkpoints: bool,
) -> Option<&'static str> {
    let cfg_variants = root_variants(config_dir);

    // Find any relative path where `data_dir` equals or sits inside `config_dir`.
    let mut data_rels_in_cfg: Vec<PathBuf> = Vec::new();
    for data_base in data_variants {
        for cfg_base in &cfg_variants {
            if let Ok(rel) = data_base.strip_prefix(cfg_base) {
                let rel_buf = rel.to_path_buf();
                if !data_rels_in_cfg.contains(&rel_buf) {
                    data_rels_in_cfg.push(rel_buf);
                }
            }
        }
    }

    if data_rels_in_cfg.is_empty() {
        // Distinct config directory (or `config_dir` nested inside `data_dir`):
        // block writes anywhere under `config_dir`.
        if cfg_variants.iter().any(|base| candidate.starts_with(base)) {
            return Some("writing to Moltis configuration directory is prohibited");
        }
        return None;
    }

    // `config_dir` equals or encloses `data_dir`: keep control files, OAuth
    // state, hooks, and checkpoints protected without blocking ordinary
    // workspace files under `data_dir`.
    for base in &cfg_variants {
        if let Some(reason) = check_control_dir(candidate, base, include_checkpoints) {
            return Some(reason);
        }
        for file in PROTECTED_CONFIG_ONLY_FILES {
            if candidate == base.join(file) {
                return Some("writing to Moltis control or configuration files is prohibited");
            }
        }
    }

    // If `data_dir` is a strict subdirectory of `config_dir`, still block
    // writes under `config_dir` outside `data_dir`.
    let same_dir = data_rels_in_cfg
        .iter()
        .any(|rel| rel.as_os_str().is_empty());
    if !same_dir {
        for cfg_base in &cfg_variants {
            if let Ok(rel_candidate) = candidate.strip_prefix(cfg_base) {
                let inside_data = data_rels_in_cfg
                    .iter()
                    .any(|data_rel| rel_candidate.starts_with(data_rel));
                if !inside_data {
                    return Some("writing to Moltis configuration directory is prohibited");
                }
            }
        }
    }

    None
}

fn check_candidate_with_dirs(
    candidate: &Path,
    data_dir: &Path,
    config_dir: Option<&Path>,
    home_dir: Option<&Path>,
    include_checkpoints: bool,
) -> Option<&'static str> {
    let data_variants = root_variants(data_dir);
    for base in &data_variants {
        if let Some(reason) = check_control_dir(candidate, base, include_checkpoints) {
            return Some(reason);
        }
    }

    if let Some(cfg_dir) = config_dir
        && let Some(reason) =
            check_config_dir(candidate, cfg_dir, &data_variants, include_checkpoints)
    {
        return Some(reason);
    }

    if let Some(home) = home_dir {
        for base in root_variants(home) {
            let dot_moltis = base.join(".moltis");
            if let Some(reason) = check_control_dir(candidate, &dot_moltis, include_checkpoints) {
                return Some(reason);
            }
            let default_cfg = base.join(".config").join("moltis");
            if let Some(reason) =
                check_config_dir(candidate, &default_cfg, &data_variants, include_checkpoints)
            {
                return Some(reason);
            }
        }
    }

    None
}

pub(crate) fn protected_reason_with_dirs(
    path: &Path,
    data_dir: &Path,
    config_dir: Option<&Path>,
    home_dir: Option<&Path>,
    include_checkpoints: bool,
) -> Option<&'static str> {
    let normalized = normalize_lexical(path);
    if let Some(reason) = check_candidate_with_dirs(
        &normalized,
        data_dir,
        config_dir,
        home_dir,
        include_checkpoints,
    ) {
        return Some(reason);
    }
    if let Some(resolved) = canonicalize_deepest_ancestor(path)
        && resolved != normalized
        && let Some(reason) = check_candidate_with_dirs(
            &resolved,
            data_dir,
            config_dir,
            home_dir,
            include_checkpoints,
        )
    {
        return Some(reason);
    }
    None
}

/// Return a denial reason if `path` targets a protected Moltis hook, config, or
/// control-plane location (including `checkpoints/` for direct agent fs writes).
#[must_use]
pub fn protected_fs_mutation_reason(path: &Path) -> Option<&'static str> {
    let data_dir = moltis_config::data_dir();
    let config_dir = moltis_config::config_dir();
    let home_dir = moltis_config::home_dir();
    protected_reason_with_dirs(
        path,
        &data_dir,
        config_dir.as_deref(),
        home_dir.as_deref(),
        true,
    )
}

/// Return a denial reason if `path` targets a protected Moltis hook or config
/// location (excludes `checkpoints/` itself so checkpoint restore validation
/// checks the target path accurately).
#[must_use]
pub fn protected_control_path_reason(path: &Path) -> Option<&'static str> {
    let data_dir = moltis_config::data_dir();
    let config_dir = moltis_config::config_dir();
    let home_dir = moltis_config::home_dir();
    protected_reason_with_dirs(
        path,
        &data_dir,
        config_dir.as_deref(),
        home_dir.as_deref(),
        false,
    )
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

    #[test]
    fn shared_config_and_data_dir_allows_workspace_while_protecting_control_files() {
        let tmp = tempfile::tempdir().unwrap();
        let shared = tmp.path().join("moltis");
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&shared).unwrap();

        // Ordinary workspace files remain writable and restorable.
        for allowed in [
            "MEMORY.md",
            "memory/notes.md",
            "notes/todo.txt",
            "AGENTS.md",
        ] {
            let path = shared.join(allowed);
            assert!(
                protected_reason_with_dirs(&path, &shared, Some(&shared), Some(&home), true)
                    .is_none(),
                "expected workspace file '{allowed}' to be allowed in shared dir"
            );
            assert!(
                protected_reason_with_dirs(&path, &shared, Some(&shared), Some(&home), false)
                    .is_none(),
                "expected checkpoint restore target '{allowed}' to be allowed in shared dir"
            );
        }

        // Control files, OAuth/local-LLM state, TLS certs, hooks, and checkpoints remain protected.
        for blocked in [
            "moltis.toml",
            "moltis.yaml",
            "mcp-servers.json",
            "credentials.json",
            "provider_keys.json",
            "disabled_hooks.json",
            "oauth_tokens.json",
            "oauth_providers.json",
            "mcp_oauth_registrations.json",
            "kimi_device_id",
            "disabled-models.json",
            "local-llm.json",
            "projects.toml",
            "certs/ca-key.pem",
            "certs/ca.pem",
            "certs/server-key.pem",
            "certs/server.pem",
            "hooks/guard/handler.sh",
            "memory/../hooks/guard/handler.sh",
            "memory/../certs/server-key.pem",
            ".moltis/hooks/guard/HOOK.md",
            "checkpoints/abc/manifest.json",
        ] {
            let path = shared.join(blocked);
            assert!(
                protected_reason_with_dirs(&path, &shared, Some(&shared), Some(&home), true)
                    .is_some(),
                "expected '{blocked}' to be blocked in shared dir"
            );
        }

        // Checkpoint directory itself is only excluded when `include_checkpoints == false`,
        // while control files remain blocked even during checkpoint restore.
        assert!(
            protected_reason_with_dirs(
                &shared.join("checkpoints/abc/manifest.json"),
                &shared,
                Some(&shared),
                Some(&home),
                false,
            )
            .is_none()
        );
        assert!(
            protected_reason_with_dirs(
                &shared.join("moltis.toml"),
                &shared,
                Some(&shared),
                Some(&home),
                false,
            )
            .is_some()
        );
    }

    #[test]
    fn nested_data_dir_inside_config_dir_allows_data_workspace_only() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("moltis");
        let data = cfg.join("data");
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&data).unwrap();

        // Workspace files inside nested `data_dir` are allowed.
        assert!(
            check_candidate_with_dirs(
                &data.join("MEMORY.md"),
                &data,
                Some(&cfg),
                Some(&home),
                true,
            )
            .is_none()
        );
        // Control files & hooks inside nested `data_dir` remain blocked.
        assert!(
            check_candidate_with_dirs(
                &data.join("hooks/x/handler.sh"),
                &data,
                Some(&cfg),
                Some(&home),
                true,
            )
            .is_some()
        );
        assert!(
            check_candidate_with_dirs(
                &data.join("moltis.toml"),
                &data,
                Some(&cfg),
                Some(&home),
                true,
            )
            .is_some()
        );
        // Anything in `config_dir` outside `data_dir` remains blocked.
        assert!(
            check_candidate_with_dirs(
                &cfg.join("moltis.toml"),
                &data,
                Some(&cfg),
                Some(&home),
                true,
            )
            .is_some()
        );
        assert!(
            check_candidate_with_dirs(
                &cfg.join("custom-setting.json"),
                &data,
                Some(&cfg),
                Some(&home),
                true,
            )
            .is_some()
        );
    }

    #[test]
    fn nested_config_dir_inside_data_dir_still_blocks_all_config_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("moltis");
        let cfg = data.join("config");
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&cfg).unwrap();

        assert!(
            check_candidate_with_dirs(
                &data.join("MEMORY.md"),
                &data,
                Some(&cfg),
                Some(&home),
                true,
            )
            .is_none()
        );
        assert!(
            check_candidate_with_dirs(
                &cfg.join("anything.txt"),
                &data,
                Some(&cfg),
                Some(&home),
                true,
            )
            .is_some()
        );
    }

    #[test]
    fn data_dir_matching_default_home_config_dir_allows_workspace_files() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let default_cfg = home.join(".config").join("moltis");
        std::fs::create_dir_all(&default_cfg).unwrap();

        assert!(
            check_candidate_with_dirs(
                &default_cfg.join("MEMORY.md"),
                &default_cfg,
                Some(&default_cfg),
                Some(&home),
                true,
            )
            .is_none()
        );
        assert!(
            check_candidate_with_dirs(
                &default_cfg.join("oauth_tokens.json"),
                &default_cfg,
                Some(&default_cfg),
                Some(&home),
                true,
            )
            .is_some()
        );
        assert!(
            check_candidate_with_dirs(
                &default_cfg.join("moltis.toml"),
                &default_cfg,
                Some(&default_cfg),
                Some(&home),
                true,
            )
            .is_some()
        );
    }

    #[cfg(unix)]
    #[test]
    fn shared_config_and_data_dir_via_symlink_allows_workspace_and_blocks_control_files() {
        let tmp = tempfile::tempdir().unwrap();
        let real_dir = tmp.path().join("real-moltis");
        let alias_dir = tmp.path().join("alias-moltis");
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&real_dir).unwrap();
        std::os::unix::fs::symlink(&real_dir, &alias_dir).unwrap();

        assert!(
            protected_reason_with_dirs(
                &alias_dir.join("MEMORY.md"),
                &real_dir,
                Some(&alias_dir),
                Some(&home),
                true,
            )
            .is_none()
        );
        assert!(
            protected_reason_with_dirs(
                &real_dir.join("MEMORY.md"),
                &real_dir,
                Some(&alias_dir),
                Some(&home),
                true,
            )
            .is_none()
        );
        assert!(
            protected_reason_with_dirs(
                &alias_dir.join("moltis.toml"),
                &real_dir,
                Some(&alias_dir),
                Some(&home),
                true,
            )
            .is_some()
        );
        assert!(
            protected_reason_with_dirs(
                &real_dir.join("oauth_tokens.json"),
                &real_dir,
                Some(&alias_dir),
                Some(&home),
                true,
            )
            .is_some()
        );
    }
}

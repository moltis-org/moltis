//! Lightweight platform-specific sandbox backends.

use async_trait::async_trait;
#[cfg(target_os = "linux")]
use tracing::debug;

use {
    super::types::{Sandbox, SandboxConfig, SandboxId, truncate_output_for_display},
    crate::{
        error::{Error, Result},
        exec::{ExecOpts, ExecResult},
        sandbox::file_system::{
            SandboxGrepOptions, SandboxListFilesResult, SandboxReadResult, command_grep,
            native_host_list_files, native_host_read_file, native_host_write_file,
        },
    },
};

/// Cgroup v2 sandbox using `systemd-run --user --scope` (Linux only, no root required).
#[cfg(target_os = "linux")]
pub struct CgroupSandbox {
    pub config: SandboxConfig,
}

#[cfg(target_os = "linux")]
impl CgroupSandbox {
    pub fn new(config: SandboxConfig) -> Self {
        Self { config }
    }

    pub(crate) fn scope_name(&self, id: &SandboxId) -> String {
        let prefix = self
            .config
            .container_prefix
            .as_deref()
            .unwrap_or("moltis-sandbox");
        format!("{}-{}", prefix, id.key)
    }

    pub(crate) fn property_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        let limits = &self.config.resource_limits;
        if let Some(ref mem) = limits.memory_limit {
            args.extend(["--property".to_string(), format!("MemoryMax={mem}")]);
        }
        if let Some(cpu) = limits.cpu_quota {
            let pct = (cpu * 100.0) as u64;
            args.extend(["--property".to_string(), format!("CPUQuota={pct}%")]);
        }
        if let Some(pids) = limits.pids_max {
            args.extend(["--property".to_string(), format!("TasksMax={pids}")]);
        }
        args
    }
}

#[cfg(target_os = "linux")]
#[async_trait]
impl Sandbox for CgroupSandbox {
    fn backend_name(&self) -> &'static str {
        "cgroup"
    }

    fn provides_fs_isolation(&self) -> bool {
        false
    }

    async fn ensure_ready(&self, _id: &SandboxId, _image_override: Option<&str>) -> Result<()> {
        let output = tokio::process::Command::new("systemd-run")
            .arg("--version")
            .output()
            .await;
        match output {
            Ok(o) if o.status.success() => {
                debug!("systemd-run available");
                Ok(())
            },
            _ => {
                return Err(Error::message(
                    "systemd-run not found; cgroup sandbox requires systemd",
                ));
            },
        }
    }

    async fn exec(&self, id: &SandboxId, command: &str, opts: &ExecOpts) -> Result<ExecResult> {
        let scope = self.scope_name(id);

        let mut args = vec![
            "--user".to_string(),
            "--scope".to_string(),
            "--unit".to_string(),
            scope,
        ];
        args.extend(self.property_args());
        args.extend(["sh".to_string(), "-c".to_string(), command.to_string()]);

        let mut cmd = tokio::process::Command::new("systemd-run");
        cmd.args(&args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(std::process::Stdio::null());

        if let Some(ref dir) = opts.working_dir {
            cmd.current_dir(dir);
        }
        for (k, v) in &opts.env {
            cmd.env(k, v);
        }

        let child = cmd.spawn()?;
        let result = tokio::time::timeout(opts.timeout, child.wait_with_output()).await;

        match result {
            Ok(Ok(output)) => {
                let mut stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();

                truncate_output_for_display(&mut stdout, opts.max_output_bytes);
                truncate_output_for_display(&mut stderr, opts.max_output_bytes);

                Ok(ExecResult {
                    stdout,
                    stderr,
                    exit_code: output.status.code().unwrap_or(-1),
                })
            },
            Ok(Err(e)) => {
                return Err(Error::message(format!("systemd-run exec failed: {e}")));
            },
            Err(_) => {
                return Err(Error::message(format!(
                    "systemd-run exec timed out after {}s",
                    opts.timeout.as_secs()
                )));
            },
        }
    }

    async fn read_file(
        &self,
        _id: &SandboxId,
        file_path: &str,
        max_bytes: u64,
    ) -> Result<SandboxReadResult> {
        check_restricted_host_path(file_path)?;
        native_host_read_file(file_path, max_bytes).await
    }

    async fn write_file(
        &self,
        _id: &SandboxId,
        file_path: &str,
        content: &[u8],
    ) -> Result<Option<serde_json::Value>> {
        check_restricted_host_write_path(file_path)?;
        native_host_write_file(file_path, content).await
    }

    async fn list_files(&self, _id: &SandboxId, root: &str) -> Result<SandboxListFilesResult> {
        check_restricted_host_path(root)?;
        let mut result = native_host_list_files(root).await?;
        result
            .files
            .retain(|path| check_restricted_host_path(path).is_ok());
        Ok(result)
    }

    async fn grep(&self, id: &SandboxId, opts: SandboxGrepOptions) -> Result<serde_json::Value> {
        check_restricted_host_path(&opts.path)?;
        let result = command_grep(self, id, opts).await?;
        Ok(filter_restricted_host_grep_result(result))
    }

    async fn cleanup(&self, id: &SandboxId) -> Result<()> {
        let scope = self.scope_name(id);
        let _ = tokio::process::Command::new("systemctl")
            .args(["--user", "stop", &format!("{scope}.scope")])
            .output()
            .await;
        Ok(())
    }
}

/// Restricted host sandbox providing OS-level isolation (env clearing,
/// restricted PATH, rlimits) without containers or WASM. Commands run on the
/// host via `sh -c` with sanitised environment and ulimit wrappers.
pub struct RestrictedHostSandbox {
    config: SandboxConfig,
}

impl RestrictedHostSandbox {
    pub fn new(config: SandboxConfig) -> Self {
        Self { config }
    }

    /// Wrap a command with shell `ulimit` calls for resource isolation.
    fn build_ulimit_wrapped_command(&self, command: &str) -> String {
        let limits = &self.config.resource_limits;
        let mut preamble = Vec::new();

        // Max user processes.
        let nproc = limits.pids_max.map(u64::from).unwrap_or(256);
        preamble.push(format!("ulimit -u {nproc} 2>/dev/null"));

        // Max open file descriptors.
        preamble.push("ulimit -n 1024 2>/dev/null".to_string());

        // CPU time in seconds.
        let cpu_secs = limits
            .cpu_quota
            .map(|q| q.ceil() as u64 * 60)
            .unwrap_or(300);
        preamble.push(format!("ulimit -t {cpu_secs} 2>/dev/null"));

        // Virtual memory (in KB for ulimit -v).
        let mem_bytes = limits
            .memory_limit
            .as_deref()
            .and_then(parse_memory_limit)
            .unwrap_or(512 * 1024 * 1024);
        let mem_kb = mem_bytes / 1024;
        preamble.push(format!("ulimit -v {mem_kb} 2>/dev/null"));

        format!("{}; {command}", preamble.join("; "))
    }
}

/// Parse a human-readable memory limit like "512M" or "1G" into bytes.
pub(crate) fn parse_memory_limit(s: &str) -> Option<u64> {
    let s = s.trim();
    let (num_part, multiplier) =
        if let Some(n) = s.strip_suffix('G').or_else(|| s.strip_suffix('g')) {
            (n, 1024 * 1024 * 1024)
        } else if let Some(n) = s.strip_suffix('M').or_else(|| s.strip_suffix('m')) {
            (n, 1024 * 1024)
        } else if let Some(n) = s.strip_suffix('K').or_else(|| s.strip_suffix('k')) {
            (n, 1024)
        } else {
            (s, 1)
        };
    num_part.trim().parse::<u64>().ok().map(|n| n * multiplier)
}

#[async_trait]
impl Sandbox for RestrictedHostSandbox {
    fn backend_name(&self) -> &'static str {
        "restricted-host"
    }

    fn is_real(&self) -> bool {
        true
    }

    fn provides_fs_isolation(&self) -> bool {
        false
    }

    async fn ensure_ready(&self, _id: &SandboxId, _image_override: Option<&str>) -> Result<()> {
        Ok(())
    }

    async fn exec(&self, _id: &SandboxId, command: &str, opts: &ExecOpts) -> Result<ExecResult> {
        // Wrap the command with shell ulimit calls for resource isolation.
        let wrapped = self.build_ulimit_wrapped_command(command);

        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", &wrapped]);

        // Scrub all inherited env vars for isolation.
        cmd.env_clear();

        // Set minimal safe environment.
        cmd.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        cmd.env("HOME", "/tmp");
        cmd.env("LANG", "C.UTF-8");

        // Apply user-specified env vars.
        for (k, v) in &opts.env {
            cmd.env(k, v);
        }

        if let Some(ref dir) = opts.working_dir {
            cmd.current_dir(dir);
        }

        cmd.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(std::process::Stdio::null());

        let child = cmd.spawn()?;
        let result = tokio::time::timeout(opts.timeout, child.wait_with_output()).await;

        match result {
            Ok(Ok(output)) => {
                let mut stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();

                truncate_output_for_display(&mut stdout, opts.max_output_bytes);
                truncate_output_for_display(&mut stderr, opts.max_output_bytes);

                Ok(ExecResult {
                    stdout,
                    stderr,
                    exit_code: output.status.code().unwrap_or(-1),
                })
            },
            Ok(Err(e)) => {
                return Err(Error::message(format!(
                    "restricted-host sandbox exec failed: {e}"
                )));
            },
            Err(_) => {
                return Err(Error::message(format!(
                    "restricted-host sandbox exec timed out after {}s",
                    opts.timeout.as_secs()
                )));
            },
        }
    }

    async fn read_file(
        &self,
        _id: &SandboxId,
        file_path: &str,
        max_bytes: u64,
    ) -> Result<SandboxReadResult> {
        check_restricted_host_path(file_path)?;
        native_host_read_file(file_path, max_bytes).await
    }

    async fn write_file(
        &self,
        _id: &SandboxId,
        file_path: &str,
        content: &[u8],
    ) -> Result<Option<serde_json::Value>> {
        check_restricted_host_write_path(file_path)?;
        native_host_write_file(file_path, content).await
    }

    async fn list_files(&self, _id: &SandboxId, root: &str) -> Result<SandboxListFilesResult> {
        check_restricted_host_path(root)?;
        let mut result = native_host_list_files(root).await?;
        result
            .files
            .retain(|path| check_restricted_host_path(path).is_ok());
        Ok(result)
    }

    async fn grep(&self, id: &SandboxId, opts: SandboxGrepOptions) -> Result<serde_json::Value> {
        check_restricted_host_path(&opts.path)?;
        let result = command_grep(self, id, opts).await?;
        Ok(filter_restricted_host_grep_result(result))
    }

    async fn cleanup(&self, _id: &SandboxId) -> Result<()> {
        Ok(())
    }
}

/// Validate that a file path is permitted for host writes in the
/// restricted-host / cgroup sandbox. In addition to the base directory
/// allowlist, writes to Moltis hooks, configuration, and control-plane files
/// are unconditionally blocked.
pub(crate) fn check_restricted_host_write_path(path: &str) -> Result<()> {
    if let Some(reason) =
        crate::fs::protected_paths::protected_fs_mutation_reason(std::path::Path::new(path))
    {
        return Err(Error::message(format!(
            "restricted-host sandbox: {reason} ('{path}')"
        )));
    }
    check_restricted_host_path(path)
}

/// Strip any entries referencing blocked credential/config paths from a
/// restricted-host grep response.
pub(crate) fn filter_restricted_host_grep_result(
    mut value: serde_json::Value,
) -> serde_json::Value {
    if let Some(files) = value.get_mut("files").and_then(|v| v.as_array_mut()) {
        files.retain(|entry| {
            entry
                .as_str()
                .is_some_and(|p| check_restricted_host_path(p).is_ok())
        });
    }
    for key in ["counts", "matches"] {
        if let Some(entries) = value.get_mut(key).and_then(|v| v.as_array_mut()) {
            entries.retain(|entry| {
                entry
                    .get("path")
                    .and_then(|v| v.as_str())
                    .is_some_and(|p| check_restricted_host_path(p).is_ok())
            });
        }
    }
    value
}

/// Exact filenames (lowercase) that hold Moltis credentials, keys, databases,
/// or configuration and must never be accessible from the restricted-host
/// sandbox.
const RESTRICTED_HOST_DENIED_FILENAMES: &[&str] = &[
    "credentials.json",
    "provider_keys.json",
    "oauth_tokens.json",
    "mcp-servers.json",
    "moltis.toml",
    "moltis.yaml",
    "moltis.yml",
    "moltis.json",
    "moltis.db",
    "moltis.db-wal",
    "moltis.db-shm",
    "moltis.db-journal",
    "push_subscriptions.json",
    "vapid.json",
    "vapid_keys.json",
    "pairing.db",
    "pairing.json",
    "vault",
    "vault.db",
    "vault.json",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
];

/// Subdirectory names inside Moltis data/home directories that store private
/// keys, TLS certificates, browser session cookies, or vault secrets.
const RESTRICTED_HOST_DENIED_SUBDIRS: &[&str] = &[
    "certs", "browser", "ssh", "ssh_keys", "secrets", "keys", "vault",
];

fn is_sensitive_credential_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if RESTRICTED_HOST_DENIED_FILENAMES.contains(&lower.as_str()) {
        return true;
    }
    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    if lower.starts_with("credentials.") {
        return true;
    }
    matches!(
        std::path::Path::new(&lower)
            .extension()
            .and_then(|e| e.to_str()),
        Some("key" | "pem" | "p12" | "pfx")
    )
}

fn path_matches_dir(target: &std::path::Path, dir: &std::path::Path) -> bool {
    let norm_dir = normalize_path(dir);
    if target.starts_with(&norm_dir) {
        return true;
    }
    if let Ok(canon_dir) = std::fs::canonicalize(&norm_dir)
        && target.starts_with(&canon_dir)
    {
        return true;
    }
    false
}

fn is_denied_moltis_credential_path(
    target: &std::path::Path,
    data_dir: &std::path::Path,
    config_dirs: &[std::path::PathBuf],
    home_dir: Option<&std::path::Path>,
) -> bool {
    let norm_data = normalize_path(data_dir);
    let canon_data = std::fs::canonicalize(&norm_data).ok();

    // Always block the Moltis config directory (and user-global ~/.config/moltis)
    // whenever it is distinct from data_dir. Even if config_dir is under /tmp or
    // nested inside data_dir, it holds provider_keys.json, moltis.toml, and
    // oauth_tokens.json.
    for cfg_dir in config_dirs {
        let norm_cfg = normalize_path(cfg_dir);
        let same_as_data = norm_cfg == norm_data
            || canon_data
                .as_ref()
                .is_some_and(|cd| std::fs::canonicalize(&norm_cfg).ok().as_ref() == Some(cd));
        if !same_as_data && path_matches_dir(target, &norm_cfg) {
            return true;
        }
    }

    // Check relative path inside data_dir or ~/.moltis for sensitive credential
    // files and secret subdirectories.
    let mut moltis_roots = vec![norm_data];
    if let Some(cd) = canon_data {
        moltis_roots.push(cd);
    }
    if let Some(home) = home_dir {
        let dot_moltis = normalize_path(&home.join(".moltis"));
        if let Ok(canon_dot) = std::fs::canonicalize(&dot_moltis) {
            moltis_roots.push(canon_dot);
        }
        moltis_roots.push(dot_moltis);
    }

    for root in &moltis_roots {
        if let Ok(rel) = target.strip_prefix(root) {
            for component in rel.components() {
                if let std::path::Component::Normal(part) = component {
                    let s = part.to_string_lossy();
                    let lower = s.to_ascii_lowercase();
                    if RESTRICTED_HOST_DENIED_SUBDIRS.contains(&lower.as_str())
                        || is_sensitive_credential_filename(&s)
                    {
                        return true;
                    }
                }
            }
        }
    }

    false
}

fn is_allowed_host_prefix(target: &std::path::Path, data_dir: &std::path::Path) -> bool {
    if path_matches_dir(target, data_dir) {
        return true;
    }

    // Allow hardcoded temp directory prefixes. Do NOT use std::env::temp_dir()
    // here — it reads TMPDIR which could be set to a sensitive directory,
    // bypassing the allowlist.
    target.starts_with("/tmp")
        || target.starts_with("/private/tmp")
        || target.starts_with("/var/tmp")
        || target.starts_with("/private/var/tmp")
        || target.starts_with("/var/folders/")
        || target.starts_with("/private/var/folders/")
}

/// Resolve symlinks on the nearest existing ancestor of `normalized` and
/// re-append any non-existent trailing segments. Prevents symlinks inside
/// `/tmp` or `data_dir()` from pointing to `~/.config/moltis/provider_keys.json`
/// or `/etc/passwd`.
fn canonicalize_with_existing_ancestor(normalized: &std::path::Path) -> Option<std::path::PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(normalized) {
        return Some(canon);
    }

    let mut suffix = Vec::new();
    let mut current = normalized;
    while let Some(parent) = current.parent() {
        if let Some(name) = current.file_name() {
            suffix.push(name.to_os_string());
        }
        if parent.as_os_str().is_empty() {
            break;
        }
        if let Ok(mut canon) = std::fs::canonicalize(parent) {
            for part in suffix.into_iter().rev() {
                canon.push(part);
            }
            return Some(canon);
        }
        current = parent;
    }
    None
}

/// Validate that a file path is within the allowed set for the restricted-host
/// sandbox. Without container-level filesystem isolation, we restrict access
/// to non-sensitive paths under the Moltis data directory and temp directories
/// to prevent sandbox escapes and credential leaks.
pub(crate) fn check_restricted_host_path(path: &str) -> Result<()> {
    let data_dir = moltis_config::data_dir();
    let config_dirs: Vec<std::path::PathBuf> = [
        moltis_config::config_dir(),
        moltis_config::user_global_config_dir(),
    ]
    .into_iter()
    .flatten()
    .collect();
    let home_dir = moltis_config::home_dir();
    check_restricted_host_path_with_dirs(path, &data_dir, &config_dirs, home_dir.as_deref())
}

pub(crate) fn check_restricted_host_path_with_dirs(
    path: &str,
    data_dir: &std::path::Path,
    config_dirs: &[std::path::PathBuf],
    home_dir: Option<&std::path::Path>,
) -> Result<()> {
    let normalized = normalize_path(std::path::Path::new(path));
    let canonical = canonicalize_with_existing_ancestor(&normalized);

    // Check both the lexically normalized path and the symlink-resolved path
    // against the credential/config denylist first.
    if is_denied_moltis_credential_path(&normalized, data_dir, config_dirs, home_dir)
        || canonical
            .as_deref()
            .is_some_and(|c| is_denied_moltis_credential_path(c, data_dir, config_dirs, home_dir))
    {
        return Err(Error::message(format!(
            "restricted-host sandbox: access to credential or configuration path '{}' is denied.",
            path
        )));
    }

    // Both lexical and symlink-resolved targets must remain within allowed dirs.
    let lexical_ok = is_allowed_host_prefix(&normalized, data_dir);
    let canonical_ok = canonical
        .as_deref()
        .is_none_or(|c| is_allowed_host_prefix(c, data_dir));
    if lexical_ok && canonical_ok {
        return Ok(());
    }

    Err(Error::message(format!(
        "restricted-host sandbox: path '{}' is outside the allowed directories \
         (Moltis data directory and /tmp). Install a container runtime \
         (Docker, Podman, or Apple Container) for full filesystem isolation.",
        path
    )))
}

/// Normalize a path by resolving `.` and `..` components without hitting the
/// filesystem (no symlink resolution). This prevents path traversal attacks
/// like `/tmp/../etc/passwd` bypassing prefix checks.
fn normalize_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            },
            Component::CurDir => {},
            other => out.push(other),
        }
    }
    out
}

/// Returns `true` when the WASM sandbox feature is compiled in.
#[cfg(feature = "wasm")]
pub fn is_wasm_sandbox_available() -> bool {
    true
}

#[cfg(not(feature = "wasm"))]
pub fn is_wasm_sandbox_available() -> bool {
    false
}

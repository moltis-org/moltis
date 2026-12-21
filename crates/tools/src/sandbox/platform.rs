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
        // `systemd-run --user --scope` spawns commands via the systemd user
        // manager (PID 1 / user@UID) over D-Bus, so a `pre_exec` Landlock hook
        // on the `systemd-run` client would not restrict the spawned process.
        // Fail closed rather than running unrestricted when `fs_allow_paths` is
        // explicitly configured.
        if !self.config.fs_allow_paths.is_empty() {
            tracing::error!(
                "tools.exec.sandbox.fs_allow_paths cannot be enforced on backend = \"cgroup\"; \
                 refusing to run systemd-run command without Landlock isolation"
            );
            return Err(Error::message(
                "cgroup sandbox: tools.exec.sandbox.fs_allow_paths cannot be enforced via \
                 systemd-run (commands are spawned outside the caller's Landlock domain); \
                 use backend = \"restricted-host\" for Linux Landlock VFS isolation or a \
                 container sandbox backend",
            ));
        }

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
        read_restricted_host_file(file_path, max_bytes, &self.config.fs_allow_paths).await
    }

    async fn write_file(
        &self,
        _id: &SandboxId,
        file_path: &str,
        content: &[u8],
    ) -> Result<Option<serde_json::Value>> {
        write_restricted_host_file(file_path, content, &self.config.fs_allow_paths).await
    }

    async fn list_files(&self, _id: &SandboxId, root: &str) -> Result<SandboxListFilesResult> {
        list_restricted_host_files(root, &self.config.fs_allow_paths).await
    }

    async fn grep(&self, id: &SandboxId, opts: SandboxGrepOptions) -> Result<serde_json::Value> {
        grep_restricted_host(self, id, opts, &self.config.fs_allow_paths).await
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

        super::landlock::apply_landlock_if_configured(&mut cmd, &self.config.fs_allow_paths)?;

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
        read_restricted_host_file(file_path, max_bytes, &self.config.fs_allow_paths).await
    }

    async fn write_file(
        &self,
        _id: &SandboxId,
        file_path: &str,
        content: &[u8],
    ) -> Result<Option<serde_json::Value>> {
        write_restricted_host_file(file_path, content, &self.config.fs_allow_paths).await
    }

    async fn list_files(&self, _id: &SandboxId, root: &str) -> Result<SandboxListFilesResult> {
        list_restricted_host_files(root, &self.config.fs_allow_paths).await
    }

    async fn grep(&self, id: &SandboxId, opts: SandboxGrepOptions) -> Result<serde_json::Value> {
        grep_restricted_host(self, id, opts, &self.config.fs_allow_paths).await
    }

    async fn cleanup(&self, _id: &SandboxId) -> Result<()> {
        Ok(())
    }
}

async fn read_restricted_host_file(
    file_path: &str,
    max_bytes: u64,
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<SandboxReadResult> {
    if !fs_allow_paths.is_empty() {
        let (root, rel) = resolve_fs_allow_root_and_relative(file_path, fs_allow_paths)?;
        return super::host_read::native_host_read_file_within_root(
            &root, &rel, file_path, max_bytes,
        )
        .await;
    }
    let checked = check_restricted_host_path(file_path)?;
    native_host_read_file(&checked.to_string_lossy(), max_bytes).await
}

async fn write_restricted_host_file(
    file_path: &str,
    content: &[u8],
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<Option<serde_json::Value>> {
    if !fs_allow_paths.is_empty() {
        check_restricted_host_write_path_with_extra(file_path, fs_allow_paths)?;
        let (root, rel) = resolve_fs_allow_root_and_relative(file_path, fs_allow_paths)?;
        if rel.as_os_str().is_empty()
            && !root.is_dir()
            && let (Some(parent), Some(name)) = (root.parent(), root.file_name())
        {
            return super::host_write::native_host_write_file_within_root(
                parent,
                std::path::Path::new(name),
                file_path,
                content,
            )
            .await;
        }
        return super::host_write::native_host_write_file_within_root(
            &root, &rel, file_path, content,
        )
        .await;
    }
    let checked = check_restricted_host_write_path(file_path)?;
    let target = checked_write_target(file_path, &checked);
    native_host_write_file(&target, content).await
}

async fn list_restricted_host_files(
    root: &str,
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<SandboxListFilesResult> {
    if !fs_allow_paths.is_empty() {
        let (allowed_root, rel) = resolve_fs_allow_root_and_relative(root, fs_allow_paths)?;
        return super::host_read::native_host_list_files_within_root(&allowed_root, &rel, root)
            .await;
    }
    let checked = check_restricted_host_path(root)?;
    let target = checked_list_target(root, &checked);
    let mut result = native_host_list_files(&target).await?;
    result
        .files
        .retain(|path| check_restricted_host_path(path).is_ok());
    Ok(result)
}

async fn grep_restricted_host<S: Sandbox + ?Sized>(
    sandbox: &S,
    id: &SandboxId,
    mut opts: SandboxGrepOptions,
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<serde_json::Value> {
    if !fs_allow_paths.is_empty() {
        check_fs_allow_paths(&opts.path, fs_allow_paths)?;
        return command_grep(sandbox, id, opts).await;
    }
    let checked = check_restricted_host_path(&opts.path)?;
    opts.path = checked.to_string_lossy().into_owned();
    let result = command_grep(sandbox, id, opts).await?;
    Ok(filter_restricted_host_grep_result(result))
}

/// Resolve `path` to a `(canonical_allowed_root, relative_path)` pair within
/// `fs_allow_paths` so native file operations can open the allowed root fd and
/// traverse every descendant component with `O_NOFOLLOW`, closing TOCTOU
/// symlink-swap races.
///
/// Parent traversal (`..`) components are rejected outright when
/// `fs_allow_paths` is configured so lexical folding cannot redirect
/// `/allowed/link/../file` to `/allowed/file` instead of the symlink's real
/// parent.
fn resolve_fs_allow_root_and_relative(
    path: &str,
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<(std::path::PathBuf, std::path::PathBuf)> {
    let raw = std::path::Path::new(path);
    if raw
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(Error::message(format!(
            "restricted-host sandbox: path '{path}' must not contain '..' components when \
             tools.exec.sandbox.fs_allow_paths is configured"
        )));
    }
    check_fs_allow_paths(path, fs_allow_paths)?;
    let target = normalize_path(raw);
    let mut best_match: Option<(usize, std::path::PathBuf, std::path::PathBuf)> = None;

    for dir in fs_allow_paths {
        let norm_dir = normalize_path(dir);
        let canon_dir = std::fs::canonicalize(dir)
            .unwrap_or_else(|_| crate::exec::fs_deny::resolve_real_path_components(dir));
        let rel = target
            .strip_prefix(&norm_dir)
            .or_else(|_| target.strip_prefix(&canon_dir));
        if let Ok(rel_path) = rel {
            let depth = norm_dir.components().count();
            if best_match
                .as_ref()
                .is_none_or(|(best_depth, ..)| depth > *best_depth)
            {
                best_match = Some((depth, canon_dir, rel_path.to_path_buf()));
            }
        }
    }

    best_match.map(|(_, root, rel)| (root, rel)).ok_or_else(|| {
        Error::message(format!(
            "restricted-host sandbox: path '{path}' is outside tools.exec.sandbox.fs_allow_paths"
        ))
    })
}

fn check_restricted_host_write_path_with_extra(
    path: &str,
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<()> {
    let raw = std::path::Path::new(path);
    if let Some(reason) = crate::fs::protected_paths::protected_fs_mutation_reason(raw) {
        return Err(Error::message(format!(
            "restricted-host sandbox: {reason} ('{path}')"
        )));
    }
    let resolved = crate::exec::fs_deny::resolve_real_path_components(raw);
    if let Some(reason) = crate::fs::protected_paths::protected_fs_mutation_reason(&resolved) {
        return Err(Error::message(format!(
            "restricted-host sandbox: {reason} ('{path}')"
        )));
    }
    check_fs_allow_paths(path, fs_allow_paths)
}

fn check_fs_allow_paths(path: &str, fs_allow_paths: &[std::path::PathBuf]) -> Result<()> {
    let raw = std::path::Path::new(path);
    let target = normalize_path(raw);
    // Resolve symlinks left-to-right on both the target and configured
    // allowed roots so a symlink inside an allowed directory pointing
    // outside cannot escape via native read_file/list_files/write_file.
    let resolved_target = crate::exec::fs_deny::resolve_real_path_components(raw);
    let lexical_ok = fs_allow_paths
        .iter()
        .any(|dir| target.starts_with(normalize_path(dir)));
    let resolved_ok = fs_allow_paths.iter().any(|dir| {
        let resolved_dir = crate::exec::fs_deny::resolve_real_path_components(dir);
        resolved_target.starts_with(&resolved_dir)
    });
    if lexical_ok && resolved_ok {
        return Ok(());
    }
    Err(Error::message(format!(
        "restricted-host sandbox: path '{path}' is outside tools.exec.sandbox.fs_allow_paths"
    )))
}

/// Validate that a file path is permitted for host writes in the
/// restricted-host / cgroup sandbox. In addition to the base directory
/// allowlist and credential denylist, writes to Moltis hooks, configuration,
/// and control-plane files are unconditionally blocked (both before and after
/// symlink resolution).
pub(crate) fn check_restricted_host_write_path(path: &str) -> Result<std::path::PathBuf> {
    let data_dir = moltis_config::data_dir();
    let config_dir = moltis_config::config_dir();
    let user_global_config_dir = moltis_config::user_global_config_dir();
    let home_dir = moltis_config::home_dir();
    check_restricted_host_write_path_with_dirs(
        path,
        &data_dir,
        config_dir.as_deref(),
        user_global_config_dir.as_deref(),
        home_dir.as_deref(),
    )
}

pub(crate) fn check_restricted_host_write_path_with_dirs(
    path: &str,
    data_dir: &std::path::Path,
    config_dir: Option<&std::path::Path>,
    user_global_config_dir: Option<&std::path::Path>,
    home_dir: Option<&std::path::Path>,
) -> Result<std::path::PathBuf> {
    if let Some(reason) = crate::fs::protected_paths::protected_reason_with_dirs(
        std::path::Path::new(path),
        data_dir,
        config_dir,
        home_dir,
        true,
    ) {
        return Err(Error::message(format!(
            "restricted-host sandbox: {reason} ('{path}')"
        )));
    }
    let config_dirs: Vec<std::path::PathBuf> = [config_dir, user_global_config_dir]
        .into_iter()
        .flatten()
        .map(std::path::Path::to_path_buf)
        .collect();
    let checked = check_restricted_host_path_with_dirs(path, data_dir, &config_dirs, home_dir)?;
    if let Some(reason) = crate::fs::protected_paths::protected_reason_with_dirs(
        &checked, data_dir, config_dir, home_dir, true,
    ) {
        return Err(Error::message(format!(
            "restricted-host sandbox: {reason} ('{path}')"
        )));
    }
    Ok(checked)
}

/// Preserve leaf-symlink detection in `native_host_write_file` (which returns a
/// typed `path_denied` payload rather than writing through a symlink), while
/// otherwise writing directly to the symlink-resolved checked path.
fn checked_write_target(raw_path: &str, checked: &std::path::Path) -> String {
    if std::fs::symlink_metadata(raw_path).is_ok_and(|m| m.file_type().is_symlink()) {
        raw_path.to_string()
    } else {
        checked.to_string_lossy().into_owned()
    }
}

/// Use the resolved checked path for `list_files`, except on macOS where
/// `/var` and `/tmp` are system symlinks to `/private/var` and `/private/tmp`
/// and callers expect listed entries to keep the caller's `/var` or `/tmp`
/// prefix when no `..` traversal or user symlink was involved.
fn checked_list_target(raw_root: &str, checked: &std::path::Path) -> String {
    let raw = std::path::Path::new(raw_root);
    let has_parent_dir = raw
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir));
    if !has_parent_dir
        && checked
            .to_str()
            .and_then(|s| s.strip_prefix("/private"))
            .is_some_and(|stripped| stripped == raw_root)
    {
        return raw_root.to_string();
    }
    checked.to_string_lossy().into_owned()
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
    "oauth_providers.json",
    "mcp_oauth_registrations.json",
    "kimi_device_id",
    "local-llm.json",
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
    let mut data_variants = vec![norm_data.clone()];
    if let Some(ref cd) = canon_data
        && cd != &norm_data
    {
        data_variants.push(cd.clone());
    }

    // Always block the Moltis config directory (and user-global ~/.config/moltis)
    // whenever it does not enclose data_dir. Even if config_dir is under /tmp or
    // nested inside data_dir, it holds provider_keys.json, moltis.toml, certs/,
    // and oauth_tokens.json. When config_dir equals or encloses data_dir, keep
    // paths in config_dir outside data_dir blocked while relying on the
    // sensitive file/subdir checks below for paths inside data_dir.
    for cfg_dir in config_dirs {
        let norm_cfg = normalize_path(cfg_dir);
        let canon_cfg = std::fs::canonicalize(&norm_cfg).ok();
        let mut cfg_variants = vec![norm_cfg.clone()];
        if let Some(ref cc) = canon_cfg
            && cc != &norm_cfg
        {
            cfg_variants.push(cc.clone());
        }

        let mut data_rels_in_cfg: Vec<std::path::PathBuf> = Vec::new();
        for data_base in &data_variants {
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
            if path_matches_dir(target, &norm_cfg) {
                return true;
            }
            continue;
        }

        let same_as_data = data_rels_in_cfg
            .iter()
            .any(|rel| rel.as_os_str().is_empty());
        if !same_as_data {
            for cfg_base in &cfg_variants {
                if let Ok(rel_target) = target.strip_prefix(cfg_base) {
                    let inside_data = data_rels_in_cfg
                        .iter()
                        .any(|data_rel| rel_target.starts_with(data_rel));
                    if !inside_data {
                        return true;
                    }
                }
            }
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

/// Resolve a host path component-by-component following symlinks on every
/// existing prefix *before* applying `..` (matching OS path resolution).
///
/// Unlike lexical normalization followed by canonicalization, this prevents
/// symlink + `..` bypasses such as `/tmp/link/../etc/passwd` (where `/tmp/link`
/// points to `/`) from collapsing lexically to `/tmp/etc/passwd`.
fn resolve_path_with_symlinks(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};

    // Fast path: if the full raw path exists on disk, let the OS resolve all
    // symlinks and `..` components in kernel order.
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }

    // Walk component-by-component from the raw path, canonicalizing any
    // existing prefix before applying `..` so symlinks are resolved first.
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(p) => current.push(p.as_os_str()),
            Component::RootDir => current.push(component.as_os_str()),
            Component::CurDir => {},
            Component::ParentDir => {
                if let Ok(canon) = std::fs::canonicalize(&current) {
                    current = canon;
                }
                current.pop();
            },
            Component::Normal(part) => {
                current.push(part);
                if let Ok(canon) = std::fs::canonicalize(&current) {
                    current = canon;
                }
            },
        }
    }
    current
}

/// Validate that a file path is within the allowed set for the restricted-host
/// sandbox and return the symlink-resolved checked path so callers operate on
/// the exact target that was validated.
pub(crate) fn check_restricted_host_path(path: &str) -> Result<std::path::PathBuf> {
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
) -> Result<std::path::PathBuf> {
    let raw = std::path::Path::new(path);
    // Resolve symlinks on the raw path BEFORE collapsing `..` components so
    // `/tmp/link/../etc/passwd` (with `/tmp/link -> /`) resolves to `/etc/passwd`.
    let resolved = resolve_path_with_symlinks(raw);
    let lexical = normalize_path(raw);

    // Check both the symlink-resolved target and the lexically normalized path
    // against the credential/config denylist first.
    if is_denied_moltis_credential_path(&resolved, data_dir, config_dirs, home_dir)
        || is_denied_moltis_credential_path(&lexical, data_dir, config_dirs, home_dir)
    {
        return Err(Error::message(format!(
            "restricted-host sandbox: access to credential or configuration path '{}' is denied.",
            path
        )));
    }

    // The symlink-resolved target must stay within allowed directories, and
    // lexically traversing outside allowed directories is also rejected.
    if is_allowed_host_prefix(&resolved, data_dir) && is_allowed_host_prefix(&lexical, data_dir) {
        return Ok(resolved);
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

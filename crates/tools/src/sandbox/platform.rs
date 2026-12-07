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
        check_restricted_host_path_with_extra(&opts.path, &self.config.fs_allow_paths)?;
        command_grep(self, id, opts).await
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
        check_restricted_host_path_with_extra(&opts.path, &self.config.fs_allow_paths)?;
        command_grep(self, id, opts).await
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
    check_restricted_host_path_with_extra(file_path, fs_allow_paths)?;
    native_host_read_file(file_path, max_bytes).await
}

async fn write_restricted_host_file(
    file_path: &str,
    content: &[u8],
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<Option<serde_json::Value>> {
    check_restricted_host_write_path_with_extra(file_path, fs_allow_paths)?;
    if !fs_allow_paths.is_empty() {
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
    native_host_write_file(file_path, content).await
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
    check_restricted_host_path_with_extra(root, fs_allow_paths)?;
    native_host_list_files(root).await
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
    check_restricted_host_path_with_extra(path, fs_allow_paths)?;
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

/// Validate that a file path is permitted for host writes in the
/// restricted-host / cgroup sandbox. In addition to the base directory
/// allowlist, writes to Moltis hooks, configuration, and control-plane files
/// are unconditionally blocked.
fn check_restricted_host_write_path_with_extra(
    path: &str,
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<()> {
    if let Some(reason) =
        crate::fs::protected_paths::protected_fs_mutation_reason(std::path::Path::new(path))
    {
        return Err(Error::message(format!(
            "restricted-host sandbox: {reason} ('{path}')"
        )));
    }
    check_restricted_host_path_with_extra(path, fs_allow_paths)
}

/// Validate that a file path is within the allowed set for the restricted-host
/// sandbox. Without container-level filesystem isolation, we restrict access
/// to the Moltis data directory and temp directories to prevent sandbox escapes.
#[cfg(test)]
pub(crate) fn check_restricted_host_path(path: &str) -> Result<()> {
    check_restricted_host_path_with_extra(path, &[])
}

fn check_restricted_host_path_with_extra(
    path: &str,
    fs_allow_paths: &[std::path::PathBuf],
) -> Result<()> {
    let raw = std::path::Path::new(path);
    let target = normalize_path(raw);

    if !fs_allow_paths.is_empty() {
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
        return Err(Error::message(format!(
            "restricted-host sandbox: path '{path}' is outside tools.exec.sandbox.fs_allow_paths"
        )));
    }

    let data_dir = moltis_config::data_dir();
    if target.starts_with(&data_dir) {
        return Ok(());
    }

    // Allow hardcoded temp directory prefixes. Do NOT use std::env::temp_dir()
    // here — it reads TMPDIR which could be set to a sensitive directory,
    // bypassing the allowlist.
    if target.starts_with("/tmp")
        || target.starts_with("/private/tmp")
        || target.starts_with("/var/tmp")
        || target.starts_with("/var/folders/")
    {
        return Ok(());
    }

    // Allow access to Moltis-specific config/data subdirectories under $HOME.
    if let Some(home) = moltis_config::home_dir() {
        let moltis_config_dir = home.join(".config").join("moltis");
        let moltis_home_dir = home.join(".moltis");
        if target.starts_with(&moltis_config_dir) || target.starts_with(&moltis_home_dir) {
            return Ok(());
        }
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

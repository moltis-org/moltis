//! Argv-based filesystem deny policy for container-less `exec` deployments.
//!
//! When Moltis runs without a container/VM/WASM filesystem namespace (e.g.
//! `NoSandbox`, `RestrictedHostSandbox`, or `CgroupSandbox`), `[tools.exec].fs_deny_paths`
//! provides a pre-spawn check mirroring `[tools.fs].deny_paths`:
//!
//! 1. Checks `working_dir` itself against the deny glob set.
//! 2. Detects opaque shell constructs (`$(...)`, backticks, `<(...)`, `${VAR}`,
//!    `$VAR`, `$'...'`, `eval`, `base64 -d`) outside single quotes and applies
//!    `on_opaque` (`allow` | `warn` | `deny`).
//! 3. Tokenizes the command with a shell-aware scanner that separates operators
//!    (`;`, `&`, `|`, `<`, `>`, `(`, `)`, newlines) and `key=value` flags,
//!    expands `~`, resolves relative paths against `working_dir`, normalizes
//!    `..` and canonicalizes existing path prefixes to resolve symlinks.
//! 4. Rejects execution if any candidate path matches `fs_deny_paths`.
//!
//! Note: Static argv inspection is defense-in-depth against unintended or naive
//! host reads/writes, not a kernel isolation boundary. For kernel-enforced VFS
//! isolation on Linux without containers, pair with `[tools.exec.sandbox].fs_allow_paths`
//! (Landlock) or run inside a container runtime.

use std::path::{Component, Path, PathBuf};

use {
    globset::{GlobBuilder, GlobSet, GlobSetBuilder},
    tracing::warn,
};

pub use moltis_config::schema::ExecOpaquePolicy;

use crate::{Result, error::Error};

/// Compiled argv-based path deny policy for host `exec` commands.
#[derive(Debug, Clone)]
pub struct ExecFsDenyPolicy {
    deny: GlobSet,
    /// Absolute literal path prefixes extracted from `fs_deny_paths` (e.g.
    /// `/data/secrets` from `/data/secrets/**`). Used to block recursive tools
    /// (`grep -r`, `rg`, `tar`, `cp -r`, `find`, `ls -R`, `rsync`, etc.) from
    /// descending into a denied subtree via an ancestor directory like `/data`.
    deny_roots: Vec<PathBuf>,
    on_opaque: ExecOpaquePolicy,
    /// When set, the policy failed to compile from configuration and refuses
    /// all host `exec` commands (fail-closed) rather than silently disabling
    /// protection.
    fail_closed_reason: Option<String>,
}

impl ExecFsDenyPolicy {
    /// Construct a fail-closed policy that denies every host `exec` command
    /// with `reason`. Used when configured `fs_deny_paths` globs fail to compile
    /// so a single malformed pattern cannot silently disable host protection.
    #[must_use]
    pub fn fail_closed(reason: String) -> Self {
        Self {
            deny: GlobSet::empty(),
            deny_roots: Vec::new(),
            on_opaque: ExecOpaquePolicy::Deny,
            fail_closed_reason: Some(reason),
        }
    }

    /// Compile a new [`ExecFsDenyPolicy`] from glob patterns and opaque-construct policy.
    ///
    /// Returns `Ok(None)` when `patterns` is empty.
    pub fn new(
        patterns: &[String],
        on_opaque: ExecOpaquePolicy,
    ) -> std::result::Result<Option<Self>, String> {
        if patterns.is_empty() {
            return Ok(None);
        }
        let mut builder = GlobSetBuilder::new();
        let mut deny_roots = Vec::new();
        for pattern in patterns {
            let glob = build_deny_glob(pattern).map_err(|e| {
                format!("invalid glob in tools.exec.fs_deny_paths '{pattern}': {e}")
            })?;
            builder.add(glob);
            // Also block the directory itself when a pattern uses a `/**` suffix
            // (e.g. `/data/secrets/**` also denies `ls /data/secrets` or
            // `working_dir = "/data/secrets"`).
            if let Some(dir_pattern) = pattern.strip_suffix("/**")
                && !dir_pattern.is_empty()
                && let Ok(dir_glob) = build_deny_glob(dir_pattern)
            {
                builder.add(dir_glob);
            }
            if let Some(root) = extract_absolute_deny_root(pattern) {
                let lexical = normalize_lexical(&root);
                if !deny_roots.contains(&lexical) {
                    deny_roots.push(lexical);
                }
                let resolved = resolve_real_path_components(&root);
                if !deny_roots.contains(&resolved) {
                    deny_roots.push(resolved);
                }
            }
        }
        let deny = builder
            .build()
            .map_err(|e| format!("failed to compile tools.exec.fs_deny_paths: {e}"))?;
        Ok(Some(Self {
            deny,
            deny_roots,
            on_opaque,
            fail_closed_reason: None,
        }))
    }

    /// Evaluate `command` and optional `working_dir` against `fs_deny_paths`,
    /// expanding `~` against the configured host home directory.
    pub fn check(&self, command: &str, working_dir: Option<&Path>) -> Result<()> {
        let host_home = moltis_config::home_dir();
        self.check_with_home(command, working_dir, host_home.as_deref())
    }

    /// Evaluate `command`, optional `working_dir`, and the child shell's
    /// effective `HOME` directory (`home_dir`) against `fs_deny_paths`.
    ///
    /// Pass the exact `HOME` the target execution backend will inject (for
    /// example `/tmp` for `RestrictedHostSandbox`, or `moltis_config::home_dir()`
    /// for unsandboxed host execution) so `~` and bare `cd` expand to the same
    /// path the child shell actually opens.
    pub fn check_with_home(
        &self,
        command: &str,
        working_dir: Option<&Path>,
        home_dir: Option<&Path>,
    ) -> Result<()> {
        if let Some(ref reason) = self.fail_closed_reason {
            return Err(Error::message(format!(
                "exec denied: invalid tools.exec.fs_deny_paths configuration ({reason})"
            )));
        }

        if let Some(dir) = working_dir
            && self.matches_path(dir)
        {
            return Err(Error::message(format!(
                "exec denied: working directory '{}' matches tools.exec.fs_deny_paths",
                dir.display()
            )));
        }

        let tokens = tokenize_shell_words(command);

        if let Some(reason) = detect_opaque_construct(command, &tokens) {
            match self.on_opaque {
                ExecOpaquePolicy::Deny => {
                    return Err(Error::message(format!(
                        "exec denied: command contains opaque shell construct ({reason}) \
                         while tools.exec.fs_deny_paths is configured (on_opaque=deny)"
                    )));
                },
                ExecOpaquePolicy::Warn => {
                    warn!(
                        reason,
                        "exec command contains opaque shell construct; static fs_deny_paths \
                         check cannot resolve indirect paths"
                    );
                },
                ExecOpaquePolicy::Allow => {},
            }
        }

        let mut candidate_dirs: Vec<Option<PathBuf>> = vec![working_dir.map(Path::to_path_buf)];
        let mut candidate_homes: Vec<Option<PathBuf>> = vec![home_dir.map(Path::to_path_buf)];
        let mut budget = MAX_CANDIDATE_CHECKS;

        for segment in split_command_segments(&tokens) {
            // Record `HOME=...` assignments (leading `HOME=... cmd` and
            // `export`/`declare`/`typeset`/`readonly`/`local HOME=...`) before
            // inspecting arguments in the same or subsequent segments.
            self.record_home_assignments(segment, &candidate_dirs, &mut candidate_homes)?;
            let is_recursive = segment_is_recursive_traversal(segment);
            for token in segment {
                let uses_tilde = token.value.contains('~');
                for dir in &candidate_dirs {
                    if uses_tilde {
                        for home in &candidate_homes {
                            self.check_token(
                                token,
                                dir.as_deref(),
                                home.as_deref(),
                                is_recursive,
                                &mut budget,
                            )?;
                        }
                    } else {
                        self.check_token(token, dir.as_deref(), None, is_recursive, &mut budget)?;
                    }
                }
            }
            if is_recursive && segment_defaults_to_cwd(segment) {
                for dir in candidate_dirs.iter().flatten() {
                    self.consume_budget(&mut budget)?;
                    self.check_recursive_ancestor(dir)?;
                }
            }
            self.record_dir_change(segment, &mut candidate_dirs, &candidate_homes, &mut budget)?;
        }

        Ok(())
    }

    fn consume_budget(&self, budget: &mut usize) -> Result<()> {
        if *budget == 0 {
            return Err(Error::message(
                "exec denied: command exceeds path-inspection budget while \
                 tools.exec.fs_deny_paths is configured",
            ));
        }
        *budget -= 1;
        Ok(())
    }

    /// Track `HOME=<path>` assignments (leading env prefixes and
    /// `export`/`declare`/`typeset`/`readonly`/`local HOME=<path>`) so `~` /
    /// `~/...` and bare `cd` in the same or later segments are also checked
    /// against the overridden home directory.
    fn record_home_assignments(
        &self,
        segment: &[ShellToken],
        candidate_dirs: &[Option<PathBuf>],
        candidate_homes: &mut Vec<Option<PathBuf>>,
    ) -> Result<()> {
        let mut new_homes: Vec<Option<PathBuf>> = Vec::new();
        let mut raw_home_values: Vec<&str> = Vec::new();
        for tok in segment {
            if !tok.is_command_pos {
                break;
            }
            if let Some(rhs) = tok.value.strip_prefix("HOME=")
                && !rhs.is_empty()
            {
                raw_home_values.push(rhs);
            }
        }
        if let Some((bin, args)) = resolve_effective_command(segment)
            && matches!(bin, "export" | "declare" | "typeset" | "readonly" | "local")
        {
            for tok in args {
                if tok.is_redirect_target {
                    continue;
                }
                if let Some(rhs) = tok.value.strip_prefix("HOME=")
                    && !rhs.is_empty()
                {
                    raw_home_values.push(rhs);
                }
            }
        }
        for rhs in raw_home_values {
            for dir in candidate_dirs {
                for home in candidate_homes.iter() {
                    if let Some(resolved) =
                        resolve_candidate_path(rhs, dir.as_deref(), home.as_deref(), true)?
                    {
                        for candidate in [
                            resolve_real_path_components(&resolved),
                            normalize_lexical(&resolved),
                        ] {
                            let entry = Some(candidate);
                            if !candidate_homes.contains(&entry) && !new_homes.contains(&entry) {
                                if candidate_homes.len() + new_homes.len() >= MAX_TRACKED_DIRS {
                                    return Err(Error::message(
                                        "exec denied: command exceeds tracked HOME limit while \
                                         tools.exec.fs_deny_paths is configured",
                                    ));
                                }
                                new_homes.push(entry);
                            }
                        }
                    }
                }
            }
        }
        candidate_homes.extend(new_homes);
        Ok(())
    }

    /// Track working-directory changes from `cd` / `pushd` segments so
    /// subsequent relative paths in the same compound command (e.g.
    /// `cd /data; cat secrets/key`) are resolved against every reachable
    /// working directory.
    fn record_dir_change(
        &self,
        segment: &[ShellToken],
        candidate_dirs: &mut Vec<Option<PathBuf>>,
        candidate_homes: &[Option<PathBuf>],
        budget: &mut usize,
    ) -> Result<()> {
        let Some((bin, args)) = resolve_effective_command(segment) else {
            return Ok(());
        };
        if !matches!(bin, "cd" | "pushd") {
            return Ok(());
        }

        let mut new_dirs: Vec<Option<PathBuf>> = Vec::new();
        match extract_cd_target(bin, args) {
            CdTarget::Home => {
                for home in candidate_homes {
                    if let Some(dir) = home {
                        self.check_candidate(dir, false, budget)?;
                        let entry = Some(dir.clone());
                        if !candidate_dirs.contains(&entry) && !new_dirs.contains(&entry) {
                            if candidate_dirs.len() + new_dirs.len() >= MAX_TRACKED_DIRS {
                                return Err(Error::message(
                                    "exec denied: command exceeds tracked working-directory \
                                     limit while tools.exec.fs_deny_paths is configured",
                                ));
                            }
                            new_dirs.push(entry);
                        }
                    } else {
                        return Err(Error::message(
                            "exec denied: cannot resolve target home directory for bare `cd` \
                             while tools.exec.fs_deny_paths is configured",
                        ));
                    }
                }
            },
            CdTarget::Path(raw_target) => {
                for dir in candidate_dirs.iter() {
                    for home in candidate_homes {
                        if let Some(resolved) = resolve_candidate_path(
                            raw_target,
                            dir.as_deref(),
                            home.as_deref(),
                            true,
                        )? {
                            for candidate in [
                                resolve_real_path_components(&resolved),
                                normalize_lexical(&resolved),
                            ] {
                                self.check_candidate(&candidate, false, budget)?;
                                let entry = Some(candidate);
                                if !candidate_dirs.contains(&entry) && !new_dirs.contains(&entry) {
                                    if candidate_dirs.len() + new_dirs.len() >= MAX_TRACKED_DIRS {
                                        return Err(Error::message(
                                            "exec denied: command exceeds tracked working-directory \
                                             limit while tools.exec.fs_deny_paths is configured",
                                        ));
                                    }
                                    new_dirs.push(entry);
                                }
                            }
                        }
                    }
                }
            },
            CdTarget::Opaque => {
                // Opaque navigation (`cd -`, `pushd +N`, bare `pushd`) is
                // already caught by `detect_opaque_construct` under
                // `on_opaque = deny`. Retain existing candidate_dirs.
            },
        }

        candidate_dirs.extend(new_dirs);

        Ok(())
    }

    fn check_candidate(
        &self,
        candidate: &Path,
        is_recursive: bool,
        budget: &mut usize,
    ) -> Result<()> {
        self.consume_budget(budget)?;
        if self.matches_path(candidate) {
            return Err(Error::message(format!(
                "exec denied: path '{}' matches tools.exec.fs_deny_paths",
                candidate.display()
            )));
        }
        if is_recursive {
            self.check_recursive_ancestor(candidate)?;
        }
        Ok(())
    }

    /// Block recursive traversal commands (`grep -r`, `rg`, `tar`, `cp -r`,
    /// `find`, `ls -R`, `rsync`, etc.) targeting an ancestor directory of any
    /// absolute `fs_deny_paths` root (e.g. `grep -r . /data` when
    /// `/data/secrets/**` is denied).
    fn check_recursive_ancestor(&self, candidate: &Path) -> Result<()> {
        if self.deny_roots.is_empty() {
            return Ok(());
        }
        let resolved = resolve_real_path_components(candidate);
        let lexical = normalize_lexical(candidate);
        for root in &self.deny_roots {
            if (resolved.is_absolute() && path_starts_with_platform(root, &resolved))
                || (lexical.is_absolute() && path_starts_with_platform(root, &lexical))
            {
                return Err(Error::message(format!(
                    "exec denied: recursive command targets ancestor '{}' of denied path '{}' \
                     in tools.exec.fs_deny_paths",
                    candidate.display(),
                    root.display()
                )));
            }
        }
        Ok(())
    }

    /// Inspect a single tokenized shell word against `fs_deny_paths`, streaming
    /// candidate paths one at a time without accumulating a growing `Vec`.
    fn check_token(
        &self,
        token: &ShellToken,
        working_dir: Option<&Path>,
        home_dir: Option<&Path>,
        is_recursive: bool,
        budget: &mut usize,
    ) -> Result<()> {
        let val = token.value.as_str();
        if val.is_empty() {
            return Ok(());
        }

        // For `key=value` or `--flag=value` (e.g. `dd if=/etc/shadow`,
        // `--file=/data/secrets/key`, `-F upload=@/data/secrets/key`),
        // inspect the value portion as a candidate path.
        if let Some((_, rhs)) = val.split_once('=')
            && !rhs.is_empty()
        {
            self.check_value_candidates(rhs, working_dir, home_dir, true, is_recursive, budget)?;
        }

        // Command names like `cat` or `git` without `/` are executables, not paths.
        if token.is_command_pos && !looks_explicitly_path_like(val) {
            return Ok(());
        }

        // Handle option tokens starting with `-` (unless this is a redirect target):
        // short options can carry attached path values without whitespace or `=`
        // (e.g. `grep -f/data/secrets/patterns`, `grep -nnnnnnnnf.env`,
        // `grep -f../secrets/key`, `tar -C/data/secrets`, `curl -d@/data/secrets/key`).
        if !token.is_redirect_target && val.starts_with('-') {
            return self.check_attached_option_paths(
                val,
                working_dir,
                home_dir,
                is_recursive,
                budget,
            );
        }

        self.check_value_candidates(
            val,
            working_dir,
            home_dir,
            token.is_redirect_target,
            is_recursive,
            budget,
        )
    }

    /// Check a candidate argument value, also inspecting `@<path>` / `<<path>`
    /// file-read prefixes (used by `curl --data-binary @/path`, `curl -F k=@/path`,
    /// `curl -F k=</path`, compiler `@argsfile`) and `:`-separated path specs
    /// (such as bind mounts `/data/secrets:/x` or `scp /data/secrets/key host:/tmp`).
    fn check_value_candidates(
        &self,
        val: &str,
        working_dir: Option<&Path>,
        home_dir: Option<&Path>,
        allow_bare_name: bool,
        is_recursive: bool,
        budget: &mut usize,
    ) -> Result<()> {
        if let Some(p) = resolve_candidate_path(val, working_dir, home_dir, allow_bare_name)? {
            self.check_candidate(&p, is_recursive, budget)?;
        }
        if let Some(stripped) = val.strip_prefix('@').or_else(|| val.strip_prefix('<'))
            && !stripped.is_empty()
            && let Some(p) = resolve_candidate_path(stripped, working_dir, home_dir, true)?
        {
            self.check_candidate(&p, is_recursive, budget)?;
        }
        if !is_url_like(val) && strip_file_url_prefix(val).is_none() && val.contains(':') {
            for part in val.split(':') {
                let part = part.strip_prefix('@').unwrap_or(part);
                if looks_explicitly_path_like(part)
                    && let Some(p) = resolve_candidate_path(part, working_dir, home_dir, true)?
                {
                    self.check_candidate(&p, is_recursive, budget)?;
                }
            }
        }
        Ok(())
    }

    /// Stream-check path values attached directly to CLI options while keeping
    /// peak memory O(PATH_MAX) and failing closed on oversized single-dash options
    /// whose splits exceed `MAX_OPTION_PATH_BYTES`.
    fn check_attached_option_paths(
        &self,
        val: &str,
        working_dir: Option<&Path>,
        home_dir: Option<&Path>,
        is_recursive: bool,
        budget: &mut usize,
    ) -> Result<()> {
        if val.starts_with('-') && !val.starts_with("--") {
            if val.len() > MAX_OPTION_PATH_BYTES {
                return Err(Error::message(
                    "exec denied: single-dash option argument exceeds path-inspection length \
                     limit while tools.exec.fs_deny_paths is configured",
                ));
            }
            for (idx, ch) in val.char_indices().skip(1) {
                if !ch.is_ascii_alphanumeric() {
                    break;
                }
                let rest_start = idx + ch.len_utf8();
                let rest = &val[rest_start..];
                if rest.is_empty() {
                    break;
                }
                self.check_value_candidates(
                    rest,
                    working_dir,
                    home_dir,
                    true,
                    is_recursive,
                    budget,
                )?;
            }
        }

        // Also inspect any `-...` token containing `/` starting from `/`, `./`,
        // `../`, or `~/`.
        if let Some(slash_idx) = val.find('/') {
            let candidate_slice = if slash_idx >= 2 && val[..slash_idx].ends_with("..") {
                &val[slash_idx - 2..]
            } else if slash_idx >= 1
                && (val[..slash_idx].ends_with('.') || val[..slash_idx].ends_with('~'))
            {
                &val[slash_idx - 1..]
            } else {
                &val[slash_idx..]
            };
            if candidate_slice.len() > MAX_OPTION_PATH_BYTES {
                return Err(Error::message(
                    "exec denied: option path argument exceeds path-inspection length limit \
                     while tools.exec.fs_deny_paths is configured",
                ));
            }
            if let Some(p) = resolve_candidate_path(candidate_slice, working_dir, home_dir, true)? {
                self.check_candidate(&p, is_recursive, budget)?;
            }
        }

        Ok(())
    }

    fn matches_path(&self, raw: &Path) -> bool {
        // 1. Resolve symlinks left-to-right BEFORE folding `..` so paths like
        //    `/tmp/symlink_to_secrets_sub/../key` resolve to `/data/secrets/key`
        //    just like the OS kernel VFS does (even if `key` does not exist yet).
        let kernel_resolved = resolve_real_path_components(raw);
        if self.deny.is_match(&kernel_resolved) {
            return true;
        }

        // 2. Also match pure lexical normalization (for non-existent paths with
        //    `..` like `/tmp/../etc/shadow`) and ancestor canonicalization.
        let lexical = normalize_lexical(raw);
        if lexical != kernel_resolved && self.deny.is_match(&lexical) {
            return true;
        }
        if let Some(canonical) = canonicalize_with_ancestor(&lexical)
            && canonical != lexical
            && canonical != kernel_resolved
            && self.deny.is_match(&canonical)
        {
            return true;
        }
        false
    }
}

#[path = "fs_deny_scan.rs"]
mod scan;

use scan::{
    CdTarget, ShellToken, detect_opaque_construct, extract_cd_target, resolve_effective_command,
    split_command_segments, tokenize_shell_words,
};

/// Maximum byte length for a single-dash option or attached option path to
/// inspect (matches POSIX/Linux `PATH_MAX` = 4096). Larger single-dash options
/// fail closed instead of allocating unbounded memory or skipping suffix checks.
const MAX_OPTION_PATH_BYTES: usize = 4096;

/// Maximum number of distinct reachable working directories tracked across
/// `cd` / `pushd` segments within a single command.
const MAX_TRACKED_DIRS: usize = 32;

/// Maximum number of candidate path evaluations per `ExecFsDenyPolicy::check`
/// call so crafted commands with many tracked directories and tokens fail
/// closed rapidly instead of saturating CPU/filesystem I/O.
const MAX_CANDIDATE_CHECKS: usize = 2_048;

fn looks_explicitly_path_like(s: &str) -> bool {
    s.starts_with('/')
        || s.starts_with("./")
        || s.starts_with("../")
        || s == "~"
        || s.starts_with("~/")
        || s.contains('/')
}

fn is_url_like(s: &str) -> bool {
    s.starts_with("http://")
        || s.starts_with("https://")
        || s.starts_with("ssh://")
        || s.starts_with("git://")
        || s.starts_with("ftp://")
}

/// Compile a deny glob pattern. Uses case-insensitive matching on macOS and
/// Windows where default filesystems (APFS / NTFS) are case-insensitive so
/// case-changed paths like `/Data/Secrets/key` cannot bypass `/data/secrets/**`.
fn build_deny_glob(pattern: &str) -> std::result::Result<globset::Glob, globset::Error> {
    let case_insensitive = cfg!(any(target_os = "macos", target_os = "windows"));
    GlobBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .build()
}

/// Platform-aware `root.starts_with(ancestor)` check (case-insensitive on
/// macOS/Windows default case-insensitive filesystems).
fn path_starts_with_platform(root: &Path, ancestor: &Path) -> bool {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        let root_lower = PathBuf::from(root.to_string_lossy().to_lowercase());
        let anc_lower = PathBuf::from(ancestor.to_string_lossy().to_lowercase());
        root_lower.starts_with(&anc_lower)
    } else {
        root.starts_with(ancestor)
    }
}

/// Extract the static absolute literal prefix from a deny glob (e.g.
/// `/data/secrets/**` -> `/data/secrets`, `/etc/shadow` -> `/etc/shadow`).
/// Returns `None` for relative or leading-wildcard globs like `**/.env*`.
fn extract_absolute_deny_root(pattern: &str) -> Option<PathBuf> {
    if !pattern.starts_with('/') {
        return None;
    }
    let meta_pos = pattern.find(['*', '?', '[', '{']);
    let prefix = match meta_pos {
        Some(pos) => &pattern[..pos],
        None => pattern,
    };
    let trimmed = prefix.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

/// Returns `true` when `segment` invokes a command that recursively walks
/// directory subtrees (e.g. `grep -r`, `rg`, `find`, `tar`, `cp -r`, `ls -R`,
/// `rsync`, `zip`, `tree`, `du`).
fn segment_is_recursive_traversal(segment: &[ShellToken]) -> bool {
    let Some((bin, args)) = resolve_effective_command(segment) else {
        return false;
    };
    if matches!(
        bin,
        "rg" | "ripgrep"
            | "ag"
            | "ack"
            | "fd"
            | "fdfind"
            | "find"
            | "tar"
            | "zip"
            | "rsync"
            | "tree"
            | "du"
            | "cpio"
            | "pax"
            | "7z"
            | "7za"
            | "rar"
    ) {
        return true;
    }
    let has_recursive_flag = |allow_archive: bool| -> bool {
        for tok in args {
            if tok.is_redirect_target {
                continue;
            }
            let val = tok.value.as_str();
            if val == "--" {
                break;
            }
            if matches!(val, "--recursive" | "--dereference-recursive")
                || (allow_archive && val == "--archive")
            {
                return true;
            }
            if val.starts_with('-') && !val.starts_with("--") {
                let flags = &val[1..];
                if flags.contains('r')
                    || flags.contains('R')
                    || (allow_archive && flags.contains('a'))
                {
                    return true;
                }
            }
        }
        false
    };
    match bin {
        "grep" | "egrep" | "fgrep" | "zgrep" | "ls" | "diff" | "chmod" | "chown" | "rm" | "scp" => {
            has_recursive_flag(false)
        },
        "cp" => has_recursive_flag(true),
        _ => false,
    }
}

/// Returns `true` when a recursive command will implicitly walk the current
/// working directory because no explicit target path was supplied (e.g.
/// `rg secret`, `rg --encoding utf-8 secret`, `grep -r pattern`, `ls -R`,
/// `find -name '*.rs'`, `tree`, `du`), while returning `false` when an explicit
/// target path replaces CWD (e.g. `rg needle /tmp/project`, `ls -R /tmp/project`,
/// `find /tmp/project -name '*.rs'`).
///
/// Option parsing fails closed: only known boolean flags skip without consuming
/// a value, and any unrecognized option without `=` is assumed to consume the
/// following token so option values (such as `utf-8` in `rg --encoding utf-8 needle`)
/// can never be miscounted as an explicit target path.
fn segment_defaults_to_cwd(segment: &[ShellToken]) -> bool {
    let Some((bin, args)) = resolve_effective_command(segment) else {
        return false;
    };
    match bin {
        // Pattern-first recursive search tools: when `-e`/`-f`/`--regexp`/`--file`
        // supplies the pattern, any positional arg is a path; otherwise the
        // first positional arg is the pattern and a 2nd+ positional arg is a path.
        "rg" | "ripgrep" | "ag" | "ack" | "grep" | "egrep" | "fgrep" | "zgrep" => {
            let mut has_explicit_pattern_flag = false;
            let mut positional_count: usize = 0;
            let mut end_of_opts = false;
            let mut skip_next = false;

            for tok in args {
                if tok.is_redirect_target {
                    continue;
                }
                let val = tok.value.as_str();
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if !end_of_opts {
                    if val == "--" {
                        end_of_opts = true;
                        continue;
                    }
                    if matches!(val, "-e" | "-f" | "--regexp" | "--file") {
                        has_explicit_pattern_flag = true;
                        skip_next = true;
                        continue;
                    }
                    if val.starts_with("--regexp=") || val.starts_with("--file=") {
                        has_explicit_pattern_flag = true;
                        continue;
                    }
                    if val.starts_with("--") {
                        if !val.contains('=') && !is_known_search_bool_long_flag(val) {
                            skip_next = true;
                        }
                        continue;
                    }
                    if val.starts_with('-') && val.len() > 1 {
                        let flags = &val[1..];
                        let is_rg_family = matches!(bin, "rg" | "ripgrep" | "ag" | "ack");
                        let is_bool = if is_rg_family {
                            is_known_rg_bool_short_flag
                        } else {
                            is_known_grep_bool_short_flag
                        };
                        let is_value = if is_rg_family {
                            is_known_rg_value_short_flag
                        } else {
                            is_known_grep_value_short_flag
                        };
                        match parse_search_short_flag_cluster(flags, is_bool, is_value) {
                            SearchClusterParse::NoNextArg { sets_pattern } => {
                                has_explicit_pattern_flag |= sets_pattern;
                            },
                            SearchClusterParse::ConsumesNextArg { sets_pattern } => {
                                has_explicit_pattern_flag |= sets_pattern;
                                skip_next = true;
                            },
                            SearchClusterParse::UnknownFailClosed => return true,
                        }
                        continue;
                    }
                }
                positional_count += 1;
            }
            if has_explicit_pattern_flag {
                positional_count == 0
            } else {
                positional_count < 2
            }
        },
        // `find [path...] [expression]`: any non-option token before the first
        // expression operator (`-name`, `!`, `(`, etc.) is a starting path.
        "find" => {
            let mut saw_path = false;
            for tok in args {
                if tok.is_redirect_target {
                    continue;
                }
                let val = tok.value.as_str();
                if matches!(val, "-H" | "-L" | "-P") && !saw_path {
                    continue;
                }
                if val.starts_with('-') || matches!(val, "!" | "(") {
                    break;
                }
                saw_path = true;
            }
            !saw_path
        },
        // `fd [flags] [pattern] [path...]`: 2nd+ positional arg is a path.
        "fd" | "fdfind" => {
            let mut positional_count: usize = 0;
            let mut end_of_opts = false;
            let mut skip_next = false;
            for tok in args {
                if tok.is_redirect_target {
                    continue;
                }
                let val = tok.value.as_str();
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if !end_of_opts {
                    if val == "--" {
                        end_of_opts = true;
                        continue;
                    }
                    if val.starts_with("--") {
                        if !val.contains('=') && !is_known_fd_bool_long_flag(val) {
                            skip_next = true;
                        }
                        continue;
                    }
                    if val.starts_with('-') && val.len() > 1 {
                        match parse_short_flag_cluster(
                            &val[1..],
                            is_known_fd_bool_short_flag,
                            is_known_fd_value_short_flag,
                        ) {
                            ShortClusterParse::NoNextArg => {},
                            ShortClusterParse::ConsumesNextArg => skip_next = true,
                            ShortClusterParse::UnknownFailClosed => return true,
                        }
                        continue;
                    }
                }
                positional_count += 1;
            }
            positional_count < 2
        },
        // Path-only recursive tools: any positional arg replaces CWD.
        "tree" | "du" | "ls" => {
            let mut has_path = false;
            let mut end_of_opts = false;
            let mut skip_next = false;
            for tok in args {
                if tok.is_redirect_target {
                    continue;
                }
                let val = tok.value.as_str();
                if skip_next {
                    skip_next = false;
                    continue;
                }
                if !end_of_opts {
                    if val == "--" {
                        end_of_opts = true;
                        continue;
                    }
                    if val.starts_with("--") {
                        if !val.contains('=') && !is_known_list_bool_long_flag(val) {
                            skip_next = true;
                        }
                        continue;
                    }
                    if val.starts_with('-') && val.len() > 1 {
                        match parse_short_flag_cluster(
                            &val[1..],
                            is_known_list_bool_short_flag,
                            is_known_list_value_short_flag,
                        ) {
                            ShortClusterParse::NoNextArg => {},
                            ShortClusterParse::ConsumesNextArg => skip_next = true,
                            ShortClusterParse::UnknownFailClosed => return true,
                        }
                        continue;
                    }
                }
                has_path = true;
                break;
            }
            !has_path
        },
        _ => false,
    }
}

enum ShortClusterParse {
    /// All flags in the cluster are boolean, or a known value-taking flag has
    /// its value attached within the same token (e.g. `-m1`, `-L2`).
    NoNextArg,
    /// The cluster ends on a known value-taking option (e.g. `-m 1`, `-L 2`).
    ConsumesNextArg,
    /// The cluster contains an unrecognized short flag; fail closed and check
    /// CWD rather than guessing whether the flag consumes an argument.
    UnknownFailClosed,
}

/// Classify a short-option cluster (`flags` after `-`) using explicit boolean
/// and value-taking allowlists. Unknown flags fail closed so clusters like
/// `grep -rTm 1 needle` can never trick the scanner into counting `1` as an
/// explicit search path.
fn parse_short_flag_cluster(
    flags: &str,
    is_bool: fn(char) -> bool,
    is_value: fn(char) -> bool,
) -> ShortClusterParse {
    for (idx, ch) in flags.char_indices() {
        if is_bool(ch) {
            continue;
        }
        if is_value(ch) {
            return if idx + ch.len_utf8() == flags.len() {
                ShortClusterParse::ConsumesNextArg
            } else {
                ShortClusterParse::NoNextArg
            };
        }
        return ShortClusterParse::UnknownFailClosed;
    }
    ShortClusterParse::NoNextArg
}

enum SearchClusterParse {
    NoNextArg { sets_pattern: bool },
    ConsumesNextArg { sets_pattern: bool },
    UnknownFailClosed,
}

fn parse_search_short_flag_cluster(
    flags: &str,
    is_bool: fn(char) -> bool,
    is_value: fn(char) -> bool,
) -> SearchClusterParse {
    for (idx, ch) in flags.char_indices() {
        if is_bool(ch) {
            continue;
        }
        if matches!(ch, 'e' | 'f') || is_value(ch) {
            let sets_pattern = matches!(ch, 'e' | 'f');
            return if idx + ch.len_utf8() == flags.len() {
                SearchClusterParse::ConsumesNextArg { sets_pattern }
            } else {
                SearchClusterParse::NoNextArg { sets_pattern }
            };
        }
        return SearchClusterParse::UnknownFailClosed;
    }
    SearchClusterParse::NoNextArg {
        sets_pattern: false,
    }
}

fn is_known_fd_value_short_flag(c: char) -> bool {
    matches!(c, 'e' | 'E' | 't' | 'd' | 'j' | 'c' | 'S')
}

fn is_known_list_value_short_flag(c: char) -> bool {
    matches!(c, 'L' | 'I' | 'P' | 'w' | 'B')
}

fn is_known_grep_value_short_flag(c: char) -> bool {
    matches!(c, 'A' | 'B' | 'C' | 'm' | 'd' | 'D')
}

fn is_known_rg_value_short_flag(c: char) -> bool {
    matches!(
        c,
        'A' | 'B' | 'C' | 'm' | 'g' | 't' | 'T' | 'd' | 'j' | 'M' | 'E'
    )
}

fn is_known_grep_bool_short_flag(c: char) -> bool {
    matches!(
        c,
        'r' | 'R'
            | 'n'
            | 'i'
            | 'l'
            | 'L'
            | 'c'
            | 'v'
            | 'w'
            | 'x'
            | 'F'
            | 'E'
            | 'P'
            | 'G'
            | 'H'
            | 'h'
            | 's'
            | 'q'
            | 'o'
            | 'a'
            | 'I'
            | 'z'
            | 'Z'
            | 'b'
    )
}

fn is_known_rg_bool_short_flag(c: char) -> bool {
    matches!(
        c,
        'n' | 'N'
            | 'i'
            | 'l'
            | 'c'
            | 'v'
            | 'w'
            | 'x'
            | 'F'
            | 'P'
            | 'H'
            | 'h'
            | 'q'
            | 'o'
            | 'a'
            | 'I'
            | 'L'
            | 'S'
            | 's'
            | 'u'
            | 'U'
            | 'z'
            | '0'
            | 'b'
            | 'p'
    )
}

fn is_known_search_bool_long_flag(flag: &str) -> bool {
    matches!(
        flag,
        "--recursive"
            | "--dereference-recursive"
            | "--line-number"
            | "--no-line-number"
            | "--ignore-case"
            | "--case-sensitive"
            | "--smart-case"
            | "--fixed-strings"
            | "--extended-regexp"
            | "--perl-regexp"
            | "--word-regexp"
            | "--line-regexp"
            | "--invert-match"
            | "--files-with-matches"
            | "--files-without-match"
            | "--count"
            | "--count-matches"
            | "--quiet"
            | "--silent"
            | "--only-matching"
            | "--with-filename"
            | "--no-filename"
            | "--hidden"
            | "--no-ignore"
            | "--unrestricted"
            | "--follow"
            | "--multiline"
            | "--null"
            | "--null-data"
            | "--text"
            | "--binary"
            | "--heading"
            | "--no-heading"
            | "--vimgrep"
            | "--json"
            | "--stats"
            | "--files"
    )
}

fn is_known_fd_bool_short_flag(c: char) -> bool {
    matches!(
        c,
        'H' | 'I' | 'u' | 's' | 'i' | 'g' | 'F' | 'a' | 'l' | 'L' | 'p' | '0' | '1' | 'q'
    )
}

fn is_known_fd_bool_long_flag(flag: &str) -> bool {
    matches!(
        flag,
        "--hidden"
            | "--no-ignore"
            | "--no-ignore-vcs"
            | "--unrestricted"
            | "--case-sensitive"
            | "--ignore-case"
            | "--glob"
            | "--fixed-strings"
            | "--absolute-path"
            | "--list-details"
            | "--follow"
            | "--full-path"
            | "--print0"
            | "--quiet"
    )
}

fn is_known_list_bool_short_flag(c: char) -> bool {
    matches!(
        c,
        'R' | 'r'
            | 'l'
            | 'a'
            | 'A'
            | 'h'
            | 's'
            | 'S'
            | 't'
            | '1'
            | 'd'
            | 'F'
            | 'f'
            | 'i'
            | 'k'
            | 'm'
            | 'n'
            | 'o'
            | 'p'
            | 'q'
            | 'u'
            | 'x'
            | 'c'
            | 'b'
    )
}

fn is_known_list_bool_long_flag(flag: &str) -> bool {
    matches!(
        flag,
        "--recursive"
            | "--all"
            | "--almost-all"
            | "--human-readable"
            | "--reverse"
            | "--classify"
            | "--directory"
            | "--summarize"
            | "--bytes"
            | "--apparent-size"
            | "--one-file-system"
            | "--full-time"
    )
}

fn strip_file_url_prefix(s: &str) -> Option<&str> {
    if s.as_bytes()
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file:"))
    {
        s.get(5..)
    } else {
        None
    }
}

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn resolve_candidate_path(
    raw: &str,
    working_dir: Option<&Path>,
    home_dir: Option<&Path>,
    allow_bare_name: bool,
) -> Result<Option<PathBuf>> {
    if raw.is_empty() || is_url_like(raw) {
        return Ok(None);
    }

    // Extract and normalize local filesystem paths from RFC 8089 `file:` URLs
    // (including `file:///...`, `file:/...`, `file://localhost/...`,
    // `file://host/...`, relative `file:path`, and percent-encoded characters)
    // so tools like `curl`, `wget`, and `git clone` cannot bypass
    // `fs_deny_paths` via a file URL scheme.
    if let Some(rest) = strip_file_url_prefix(raw) {
        let without_query = rest.split(['?', '#']).next().unwrap_or(rest);
        if let Some(after_slashes) = without_query.strip_prefix("//") {
            let path_part = if after_slashes.starts_with('/') {
                after_slashes
            } else if let Some(after_local) = after_slashes
                .strip_prefix("localhost")
                .or_else(|| after_slashes.strip_prefix("LOCALHOST"))
                && after_local.starts_with('/')
            {
                after_local
            } else if let Some((_, after_host)) = after_slashes.split_once('/') {
                // Strip arbitrary host authority (`file://127.0.0.1/data/secrets/key`)
                // and inspect the rooted path component.
                return Ok(Some(PathBuf::from(format!(
                    "/{}",
                    percent_decode_path(after_host)
                ))));
            } else {
                after_slashes
            };
            return Ok(Some(PathBuf::from(percent_decode_path(path_part))));
        }
        let decoded = percent_decode_path(without_query);
        let file_path = PathBuf::from(&decoded);
        if file_path.is_absolute() {
            return Ok(Some(file_path));
        }
        return Ok(Some(match working_dir {
            Some(dir) => dir.join(file_path),
            None => file_path,
        }));
    }

    // Expand `~` and `~/...` against the child shell's effective `HOME`
    // directory. Fail closed when `HOME` is unknown so an unexpanded tilde
    // cannot slip past `fs_deny_paths`.
    if raw == "~" || raw.starts_with("~/") {
        let home = home_dir.ok_or_else(|| {
            Error::message(format!(
                "exec denied: cannot resolve '~' home directory for '{raw}' while \
                 tools.exec.fs_deny_paths is configured"
            ))
        })?;
        let rest = raw.strip_prefix("~/").unwrap_or("");
        return Ok(Some(if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rest)
        }));
    }

    let path = Path::new(raw);
    if path.is_absolute() {
        return Ok(Some(path.to_path_buf()));
    }

    // Relative paths, dot-files (like `.env`), and redirect targets are resolved
    // against `working_dir` when available.
    if allow_bare_name
        || looks_explicitly_path_like(raw)
        || raw.starts_with('.')
        || working_dir.is_some()
    {
        return Ok(Some(match working_dir {
            Some(dir) => dir.join(path),
            None => path.to_path_buf(),
        }));
    }

    Ok(None)
}

/// Resolve symlinks component-by-component left-to-right before applying `..`,
/// matching OS VFS path lookup semantics even when trailing path components do
/// not yet exist.
pub(crate) fn resolve_real_path_components(path: &Path) -> PathBuf {
    let mut acc = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => acc.push(prefix.as_os_str()),
            Component::RootDir => acc.push(component.as_os_str()),
            Component::CurDir => {},
            Component::ParentDir => {
                // Canonicalize the prefix first so `symlink/..` pops from the
                // symlink target rather than the symlink's lexical parent.
                if let Ok(canon) = std::fs::canonicalize(&acc) {
                    acc = canon;
                }
                if matches!(acc.components().next_back(), Some(Component::Normal(_))) {
                    acc.pop();
                } else if !path.is_absolute() {
                    acc.push(component);
                }
            },
            Component::Normal(seg) => {
                acc.push(seg);
                if let Ok(canon) = std::fs::canonicalize(&acc) {
                    acc = canon;
                }
            },
        }
    }
    acc
}

/// Normalize `.` and `..` components without touching the filesystem.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {},
            Component::ParentDir => {
                // Only pop if we aren't at root and previous component is normal.
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !path.is_absolute() {
                    out.push(component);
                }
            },
            other => out.push(other),
        }
    }
    out
}

/// Resolve symlinks on `path`, falling back to canonicalizing the nearest
/// existing ancestor when the target path does not yet exist.
fn canonicalize_with_ancestor(path: &Path) -> Option<PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Some(canon);
    }

    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = path;
    while let Some(name) = cursor.file_name() {
        suffix.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        if let Ok(mut canon_parent) = std::fs::canonicalize(parent) {
            for part in suffix.into_iter().rev() {
                canon_parent.push(part);
            }
            return Some(canon_parent);
        }
        cursor = parent;
    }

    None
}

#[cfg(test)]
#[path = "fs_deny_tests.rs"]
mod tests;

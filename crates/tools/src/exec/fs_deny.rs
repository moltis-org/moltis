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
    globset::{Glob, GlobSet, GlobSetBuilder},
    tracing::warn,
};

pub use moltis_config::schema::ExecOpaquePolicy;

use crate::{Result, error::Error};

/// Compiled argv-based path deny policy for host `exec` commands.
#[derive(Debug, Clone)]
pub struct ExecFsDenyPolicy {
    deny: GlobSet,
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
        for pattern in patterns {
            let glob = Glob::new(pattern).map_err(|e| {
                format!("invalid glob in tools.exec.fs_deny_paths '{pattern}': {e}")
            })?;
            builder.add(glob);
            // Also block the directory itself when a pattern uses a `/**` suffix
            // (e.g. `/data/secrets/**` also denies `ls /data/secrets` or
            // `working_dir = "/data/secrets"`).
            if let Some(dir_pattern) = pattern.strip_suffix("/**")
                && !dir_pattern.is_empty()
                && let Ok(dir_glob) = Glob::new(dir_pattern)
            {
                builder.add(dir_glob);
            }
        }
        let deny = builder
            .build()
            .map_err(|e| format!("failed to compile tools.exec.fs_deny_paths: {e}"))?;
        Ok(Some(Self {
            deny,
            on_opaque,
            fail_closed_reason: None,
        }))
    }

    /// Evaluate `command` and optional `working_dir` against `fs_deny_paths`.
    pub fn check(&self, command: &str, working_dir: Option<&Path>) -> Result<()> {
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

        for segment in split_command_segments(&tokens) {
            for token in segment {
                for dir in &candidate_dirs {
                    self.check_token(token, dir.as_deref())?;
                }
            }
            self.record_dir_change(segment, &mut candidate_dirs)?;
        }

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
    ) -> Result<()> {
        let Some((bin, args)) = resolve_effective_command(segment) else {
            return Ok(());
        };
        if !matches!(bin, "cd" | "pushd") {
            return Ok(());
        }

        let mut new_dirs: Vec<PathBuf> = Vec::new();
        match extract_cd_target(bin, args) {
            CdTarget::Home => {
                if let Some(home) = moltis_config::home_dir() {
                    new_dirs.push(home);
                }
            },
            CdTarget::Path(raw_target) => {
                for dir in candidate_dirs.iter() {
                    if let Some(resolved) = resolve_candidate_path(raw_target, dir.as_deref(), true)
                    {
                        let real = resolve_real_path_components(&resolved);
                        let lexical = normalize_lexical(&resolved);
                        if !new_dirs.contains(&real) {
                            new_dirs.push(real);
                        }
                        if !new_dirs.contains(&lexical) {
                            new_dirs.push(lexical);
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

        for dir in new_dirs {
            self.check_candidate(&dir)?;
            let entry = Some(dir);
            if !candidate_dirs.contains(&entry) {
                if candidate_dirs.len() >= MAX_TRACKED_DIRS {
                    return Err(Error::message(
                        "exec denied: command exceeds tracked working-directory limit while \
                         tools.exec.fs_deny_paths is configured",
                    ));
                }
                candidate_dirs.push(entry);
            }
        }

        Ok(())
    }

    fn check_candidate(&self, candidate: &Path) -> Result<()> {
        if self.matches_path(candidate) {
            return Err(Error::message(format!(
                "exec denied: path '{}' matches tools.exec.fs_deny_paths",
                candidate.display()
            )));
        }
        Ok(())
    }

    /// Inspect a single tokenized shell word against `fs_deny_paths`, streaming
    /// candidate paths one at a time without accumulating a growing `Vec`.
    fn check_token(&self, token: &ShellToken, working_dir: Option<&Path>) -> Result<()> {
        let val = token.value.as_str();
        if val.is_empty() {
            return Ok(());
        }

        // For `key=value` or `--flag=value` (e.g. `dd if=/etc/shadow`, `--file=/data/secrets/key`),
        // inspect the value portion as a candidate path.
        if let Some((_, rhs)) = val.split_once('=')
            && !rhs.is_empty()
            && let Some(p) = resolve_candidate_path(rhs, working_dir, true)
        {
            self.check_candidate(&p)?;
        }

        // Command names like `cat` or `git` without `/` are executables, not paths.
        if token.is_command_pos && !looks_explicitly_path_like(val) {
            return Ok(());
        }

        // Handle option tokens starting with `-` (unless this is a redirect target):
        // short options can carry attached path values without whitespace or `=`
        // (e.g. `grep -f/data/secrets/patterns`, `grep -nnnnnnnnf.env`,
        // `grep -f../secrets/key`, `tar -C/data/secrets`).
        if !token.is_redirect_target && val.starts_with('-') {
            return self.check_attached_option_paths(val, working_dir);
        }

        if let Some(p) = resolve_candidate_path(val, working_dir, token.is_redirect_target) {
            self.check_candidate(&p)?;
        }

        Ok(())
    }

    /// Stream-check path values attached directly to CLI options while keeping
    /// peak memory O(PATH_MAX) and failing closed on oversized single-dash options
    /// whose splits exceed `MAX_OPTION_PATH_BYTES`.
    fn check_attached_option_paths(&self, val: &str, working_dir: Option<&Path>) -> Result<()> {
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
                if let Some(p) = resolve_candidate_path(rest, working_dir, true) {
                    self.check_candidate(&p)?;
                }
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
            if let Some(p) = resolve_candidate_path(candidate_slice, working_dir, true) {
                self.check_candidate(&p)?;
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

#[derive(Debug, Clone)]
struct ShellToken {
    value: String,
    is_command_pos: bool,
    is_redirect_target: bool,
    segment_id: usize,
}

/// Shell-aware tokenizer that separates words on unquoted whitespace and shell
/// control/redirection operators (`;`, `&`, `|`, `<`, `>`, `(`, `)`, `\n`) while
/// respecting single quotes, double quotes, and backslash escapes.
fn tokenize_shell_words(command: &str) -> Vec<ShellToken> {
    let chars: Vec<char> = command.chars().collect();
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut at_command_start = true;
    let mut next_is_redirect = false;
    let mut segment_id: usize = 0;
    let mut i = 0;

    let flush = |current: &mut String,
                 has_token: &mut bool,
                 at_command_start: &mut bool,
                 next_is_redirect: &mut bool,
                 segment_id: &mut usize,
                 tokens: &mut Vec<ShellToken>| {
        if *has_token {
            let value = std::mem::take(current);
            let is_redirect = *next_is_redirect;
            let is_cmd = *at_command_start && !is_redirect;
            let tok_segment_id = *segment_id;
            if !is_redirect {
                let is_compound_keyword = is_cmd
                    && matches!(
                        value.as_str(),
                        "if" | "then" | "elif" | "else" | "do" | "while" | "until" | "!" | "time"
                    );
                // Env-var assignment prefix (`FOO=bar cmd`) and compound shell
                // keywords leave the next token in command position.
                if is_compound_keyword {
                    *segment_id += 1;
                } else if !(is_cmd && is_shell_assignment(&value)) {
                    *at_command_start = false;
                }
            }
            *next_is_redirect = false;
            *has_token = false;
            tokens.push(ShellToken {
                value,
                is_command_pos: is_cmd,
                is_redirect_target: is_redirect,
                segment_id: tok_segment_id,
            });
        }
    };

    while i < chars.len() {
        let c = chars[i];
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                current.push(c);
            }
            has_token = true;
            i += 1;
            continue;
        }

        if in_double {
            if c == '"' {
                in_double = false;
                i += 1;
            } else if c == '\\' && i + 1 < chars.len() {
                current.push(chars[i + 1]);
                has_token = true;
                i += 2;
            } else {
                current.push(c);
                has_token = true;
                i += 1;
            }
            continue;
        }

        match c {
            '\'' => {
                in_single = true;
                has_token = true;
                i += 1;
            },
            '"' => {
                in_double = true;
                has_token = true;
                i += 1;
            },
            '\\' if i + 1 < chars.len() => {
                current.push(chars[i + 1]);
                has_token = true;
                i += 2;
            },
            '\n' | ';' | '|' | '&' => {
                // Handle `&>` and `&>>` redirections without resetting command start.
                if c == '&' && chars.get(i + 1) == Some(&'>') {
                    flush(
                        &mut current,
                        &mut has_token,
                        &mut at_command_start,
                        &mut next_is_redirect,
                        &mut segment_id,
                        &mut tokens,
                    );
                    i += if chars.get(i + 2) == Some(&'>') {
                        3
                    } else {
                        2
                    };
                    next_is_redirect = true;
                    continue;
                }
                flush(
                    &mut current,
                    &mut has_token,
                    &mut at_command_start,
                    &mut next_is_redirect,
                    &mut segment_id,
                    &mut tokens,
                );
                if matches!(c, '|' | '&') && chars.get(i + 1) == Some(&c) {
                    i += 2;
                } else {
                    i += 1;
                }
                at_command_start = true;
                next_is_redirect = false;
                segment_id += 1;
            },
            '<' | '>' => {
                // Drop numeric fd prefix glued to redirect (e.g. `2>/etc/passwd`).
                if has_token && current.chars().all(|ch| ch.is_ascii_digit()) {
                    current.clear();
                    has_token = false;
                } else {
                    flush(
                        &mut current,
                        &mut has_token,
                        &mut at_command_start,
                        &mut next_is_redirect,
                        &mut segment_id,
                        &mut tokens,
                    );
                }
                // Consume `>>`, `<<`, `<<<`, `<>`, `>&`, `<&`.
                if matches!(chars.get(i + 1), Some('<' | '>' | '&')) {
                    i += 2;
                    if c == '<' && chars.get(i) == Some(&'<') {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
                next_is_redirect = true;
            },
            '(' | ')' => {
                flush(
                    &mut current,
                    &mut has_token,
                    &mut at_command_start,
                    &mut next_is_redirect,
                    &mut segment_id,
                    &mut tokens,
                );
                i += 1;
                if c == '(' {
                    at_command_start = true;
                }
                segment_id += 1;
            },
            w if w.is_whitespace() => {
                flush(
                    &mut current,
                    &mut has_token,
                    &mut at_command_start,
                    &mut next_is_redirect,
                    &mut segment_id,
                    &mut tokens,
                );
                i += 1;
            },
            _ => {
                current.push(c);
                has_token = true;
                i += 1;
            },
        }
    }

    flush(
        &mut current,
        &mut has_token,
        &mut at_command_start,
        &mut next_is_redirect,
        &mut segment_id,
        &mut tokens,
    );

    tokens
}

fn split_command_segments(tokens: &[ShellToken]) -> Vec<&[ShellToken]> {
    let mut segments = Vec::new();
    let mut start = 0;
    while start < tokens.len() {
        let seg_id = tokens[start].segment_id;
        let mut end = start + 1;
        while end < tokens.len() && tokens[end].segment_id == seg_id {
            end += 1;
        }
        segments.push(&tokens[start..end]);
        start = end;
    }
    segments
}

/// Extract the effective executable basename and its remaining segment tokens,
/// skipping leading env assignments (`FOO=bar`), `builtin`, and `command [-p] [--]`.
/// Returns `None` for `command -v`/`-V` queries or segments with no command word.
fn resolve_effective_command(segment: &[ShellToken]) -> Option<(&str, &[ShellToken])> {
    let mut idx = 0;
    while idx < segment.len() {
        let tok = &segment[idx];
        if tok.is_redirect_target {
            idx += 1;
            continue;
        }
        if tok.is_command_pos && is_shell_assignment(&tok.value) {
            idx += 1;
            continue;
        }
        break;
    }

    let mut cmd_idx = idx;
    loop {
        let tok = segment.get(cmd_idx)?;
        if tok.is_redirect_target {
            cmd_idx += 1;
            continue;
        }
        let bin = Path::new(&tok.value)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&tok.value);
        if bin == "builtin" {
            cmd_idx += 1;
            while let Some(arg) = segment.get(cmd_idx) {
                if arg.is_redirect_target {
                    cmd_idx += 1;
                    continue;
                }
                if arg.value == "--" {
                    cmd_idx += 1;
                }
                break;
            }
            continue;
        }
        if bin == "command" {
            cmd_idx += 1;
            while let Some(arg) = segment.get(cmd_idx) {
                if arg.is_redirect_target {
                    cmd_idx += 1;
                    continue;
                }
                if arg.value == "--" {
                    cmd_idx += 1;
                    break;
                }
                if arg.value.starts_with('-') && arg.value.len() > 1 {
                    if arg.value.contains('v') || arg.value.contains('V') {
                        return None;
                    }
                    cmd_idx += 1;
                    continue;
                }
                break;
            }
            continue;
        }
        return Some((bin, &segment[cmd_idx + 1..]));
    }
}

enum CdTarget<'a> {
    Home,
    Path(&'a str),
    Opaque,
}

fn extract_cd_target<'a>(bin: &str, args: &'a [ShellToken]) -> CdTarget<'a> {
    let mut end_of_opts = false;
    for tok in args {
        if tok.is_redirect_target {
            continue;
        }
        let val = tok.value.as_str();
        if !end_of_opts {
            if val == "--" {
                end_of_opts = true;
                continue;
            }
            if val == "-" {
                return CdTarget::Opaque;
            }
            if bin == "cd"
                && val.starts_with('-')
                && val.len() > 1
                && val[1..].chars().all(|c| matches!(c, 'L' | 'P' | 'e' | '@'))
            {
                continue;
            }
            if bin == "pushd" {
                if val == "-n" {
                    continue;
                }
                if (val.starts_with('+') || val.starts_with('-'))
                    && val.len() > 1
                    && val[1..].chars().all(|c| c.is_ascii_digit())
                {
                    return CdTarget::Opaque;
                }
            }
        }
        return CdTarget::Path(val);
    }

    if bin == "cd" {
        CdTarget::Home
    } else {
        CdTarget::Opaque
    }
}

fn is_shell_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Detect opaque shell constructs that static argv inspection cannot resolve.
fn detect_opaque_construct(command: &str, tokens: &[ShellToken]) -> Option<&'static str> {
    let chars: Vec<char> = command.chars().collect();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if in_single {
            if c == '\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if c == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if c == '"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_double && c == '\'' {
            in_single = true;
            i += 1;
            continue;
        }

        if c == '`' {
            return Some("backtick command substitution");
        }
        if c == '$' {
            match chars.get(i + 1) {
                Some('(') => return Some("command substitution $(...)"),
                Some('{') => return Some("variable expansion ${...}"),
                Some('\'') if !in_double => return Some("ANSI-C quoting $'...'"),
                Some(next) if next.is_ascii_alphabetic() || *next == '_' => {
                    return Some("variable expansion");
                },
                _ => {},
            }
        }
        if !in_double && matches!(c, '<' | '>') && chars.get(i + 1) == Some(&'(') {
            return Some("process substitution");
        }
        // Unquoted pathname globbing, brace expansion, and named-user tilde
        // expansion (`~user`, `~+`, `~-`) are expanded by `sh -c` after this
        // static check and can resolve to denied host paths (e.g.
        // `cat /data/sec*/key`, `cat .e*`, `cat /data/{secrets}/key`,
        // `cat ~root/.ssh/id_rsa`). Quoted literals (`"foo*"`, `'{a,b}'`) and
        // plain current-user `~` / `~/...` (expanded statically) are allowed.
        if !in_double {
            match c {
                '*' => return Some("shell glob expansion (*)"),
                '?' => return Some("shell glob expansion (?)"),
                '[' => {
                    // Allow the standalone shell test builtin `[ expr ]`, where
                    // `[` is bounded on both sides by whitespace/start.
                    let prev_is_boundary = i == 0
                        || chars[i - 1].is_whitespace()
                        || matches!(chars[i - 1], ';' | '|' | '&' | '(' | '\n');
                    let next_is_ws = chars.get(i + 1).is_some_and(|next| next.is_whitespace());
                    if !(prev_is_boundary && next_is_ws) {
                        return Some("shell glob expansion ([...])");
                    }
                },
                '{' => return Some("shell brace expansion ({...})"),
                '~' => {
                    // POSIX shells only perform tilde expansion at the start of
                    // a word or immediately after `=` / `:` (variable
                    // assignments and option values). Ignore mid-word tildes
                    // such as Git revisions (`HEAD~1`, `main~2`).
                    let starts_tilde_prefix = i == 0
                        || chars[i - 1].is_whitespace()
                        || matches!(
                            chars[i - 1],
                            ';' | '|' | '&' | '(' | '<' | '>' | '\n' | '=' | ':'
                        );
                    if starts_tilde_prefix {
                        let is_plain_home = match chars.get(i + 1) {
                            None | Some('/') => true,
                            Some(next) => {
                                next.is_whitespace()
                                    || matches!(next, ';' | '|' | '&' | '<' | '>' | ')' | ':')
                            },
                        };
                        if !is_plain_home {
                            return Some("tilde expansion (~user)");
                        }
                    }
                },
                _ => {},
            }
        }
        i += 1;
    }

    // Check for indirect/delegated execution (`eval`, shells, script interpreters,
    // `env`, `xargs`, `base64 -d` / `--decode` / `-D`, `find -exec`) and opaque
    // directory-stack navigation (`popd`, `cd -`, `pushd +N`) that can read or
    // write arbitrary paths invisible to static argv inspection.
    for segment in split_command_segments(tokens) {
        let Some((bin, args)) = resolve_effective_command(segment) else {
            continue;
        };
        if let Some(reason) = opaque_command_reason(bin) {
            return Some(reason);
        }
        if bin == "popd" {
            return Some("directory stack navigation (popd)");
        }
        if matches!(bin, "cd" | "pushd") && matches!(extract_cd_target(bin, args), CdTarget::Opaque)
        {
            return Some("opaque directory navigation (cd - / pushd)");
        }
        if bin == "base64"
            && args
                .iter()
                .any(|tok| matches!(tok.value.as_str(), "-d" | "-D" | "--decode"))
        {
            return Some("base64 decoding");
        }
        if bin == "find"
            && args
                .iter()
                .any(|tok| matches!(tok.value.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))
        {
            return Some("find -exec delegation");
        }
    }

    None
}

/// Classify commands in command position that can delegate execution or evaluate
/// opaque code/path strings invisible to static argv inspection.
fn opaque_command_reason(bin: &str) -> Option<&'static str> {
    if matches!(
        bin,
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "fish" | "csh" | "tcsh"
    ) {
        return Some("shell delegation");
    }
    if matches!(bin, "eval" | "exec" | "source" | "." | "env" | "xargs") {
        return Some("indirect command execution");
    }
    if matches!(
        bin,
        "python"
            | "python2"
            | "python3"
            | "perl"
            | "ruby"
            | "node"
            | "nodejs"
            | "deno"
            | "bun"
            | "php"
            | "lua"
            | "awk"
            | "gawk"
            | "mawk"
            | "nawk"
            | "tclsh"
            | "wish"
            | "osascript"
            | "pwsh"
            | "powershell"
    ) || bin.starts_with("python3.")
        || bin.starts_with("python2.")
    {
        return Some("script interpreter execution");
    }
    None
}

/// Maximum byte length for a single-dash option or attached option path to
/// inspect (matches POSIX/Linux `PATH_MAX` = 4096). Larger single-dash options
/// fail closed instead of allocating unbounded memory or skipping suffix checks.
const MAX_OPTION_PATH_BYTES: usize = 4096;

/// Maximum number of distinct reachable working directories tracked across
/// `cd` / `pushd` segments within a single command.
const MAX_TRACKED_DIRS: usize = 32;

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

fn strip_file_url_prefix(s: &str) -> Option<&str> {
    if s.as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file://"))
    {
        s.get(7..)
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
    allow_bare_name: bool,
) -> Option<PathBuf> {
    if raw.is_empty() || is_url_like(raw) {
        return None;
    }

    // Extract and normalize local filesystem paths from `file://` URLs
    // (including `file:///...`, `file://localhost/...`, and percent-encoded
    // characters) so tools like `curl`, `wget`, and `git clone` cannot bypass
    // `fs_deny_paths` via a file URL scheme.
    if let Some(rest) = strip_file_url_prefix(raw) {
        let without_query = rest.split(['?', '#']).next().unwrap_or(rest);
        let path_part = if without_query.starts_with('/') {
            without_query
        } else if let Some(after_local) = without_query
            .strip_prefix("localhost")
            .or_else(|| without_query.strip_prefix("LOCALHOST"))
            && after_local.starts_with('/')
        {
            after_local
        } else if let Some((_, after_host)) = without_query.split_once('/') {
            // Strip arbitrary host authority (`file://127.0.0.1/data/secrets/key`)
            // and inspect the rooted path component.
            return Some(PathBuf::from(format!(
                "/{}",
                percent_decode_path(after_host)
            )));
        } else {
            without_query
        };
        return Some(PathBuf::from(percent_decode_path(path_part)));
    }

    // Expand `~` and `~/...` against the configured home directory.
    if raw == "~" || raw.starts_with("~/") {
        let home = moltis_config::home_dir()?;
        let rest = raw.strip_prefix("~/").unwrap_or("");
        return Some(if rest.is_empty() {
            home
        } else {
            home.join(rest)
        });
    }

    let path = Path::new(raw);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }

    // Relative paths, dot-files (like `.env`), and redirect targets are resolved
    // against `working_dir` when available.
    if allow_bare_name
        || looks_explicitly_path_like(raw)
        || raw.starts_with('.')
        || working_dir.is_some()
    {
        return Some(match working_dir {
            Some(dir) => dir.join(path),
            None => path.to_path_buf(),
        });
    }

    None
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
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn policy(patterns: &[&str], on_opaque: ExecOpaquePolicy) -> ExecFsDenyPolicy {
        let owned: Vec<String> = patterns.iter().map(|s| (*s).to_string()).collect();
        ExecFsDenyPolicy::new(&owned, on_opaque)
            .unwrap()
            .expect("non-empty policy")
    }

    #[test]
    fn empty_patterns_returns_none() {
        assert!(
            ExecFsDenyPolicy::new(&[], ExecOpaquePolicy::Deny)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn blocks_direct_absolute_and_glued_redirect_paths() {
        let p = policy(
            &["/data/secrets/**", "/etc/shadow"],
            ExecOpaquePolicy::Allow,
        );

        assert!(p.check("cat /data/secrets/api_key", None).is_err());
        assert!(p.check("cat</etc/shadow", None).is_err());
        assert!(p.check("echo leak>/data/secrets/out.txt", None).is_err());
        assert!(p.check("echo ok; cat /etc/shadow", None).is_err());
        assert!(p.check("dd if=/data/secrets/api_key", None).is_err());
        assert!(p.check("cat --file=/data/secrets/api_key", None).is_err());
        assert!(p.check("cat /tmp/../etc/shadow", None).is_err());
        assert!(p.check("cat \"/data/secrets/my key\"", None).is_err());
        assert!(p.check("touch /data/secrets/new_secret.txt", None).is_err());
        // `file://` URLs must be unpacked and checked like local paths.
        assert!(p.check("curl file:///data/secrets/api_key", None).is_err());
        assert!(
            p.check("curl file://localhost/data/secrets/api_key", None)
                .is_err()
        );
        assert!(p.check("curl FILE:///data/secrets/api_key", None).is_err());
        assert!(
            p.check("curl file:///data/sec%72ets/api_key", None)
                .is_err()
        );
        assert!(p.check("wget -i file:///data/secrets/list", None).is_err());
        assert!(p.check("git clone file:///data/secrets", None).is_err());
        assert!(
            p.check("curl --url=file:///data/secrets/api_key", None)
                .is_err()
        );
        assert!(
            p.check("curl file://127.0.0.1/data/secrets/api_key", None)
                .is_err()
        );
        assert!(p.check("curl file:///tmp/public.txt", None).is_ok());
        // Multi-byte UTF-8 paths spanning byte index 7 must not panic.
        assert!(p.check("cat /tmp/日本語.txt", None).is_ok());

        // Benign commands pass.
        assert!(p.check("git status", Some(Path::new("/tmp"))).is_ok());
        assert!(p.check("ls -la /tmp", None).is_ok());
        assert!(p.check("echo hello world", None).is_ok());
    }

    #[test]
    fn blocks_relative_paths_and_dotenv_globs_and_working_dir() {
        let p = policy(&["/data/secrets/**", "**/.env*"], ExecOpaquePolicy::Allow);

        // Basename glob against working_dir.
        assert!(
            p.check("cat .env", Some(Path::new("/tmp/project")))
                .is_err()
        );
        assert!(
            p.check("head .env.production", Some(Path::new("/tmp/project")))
                .is_err()
        );
        // Relative traversal into denied directory.
        assert!(
            p.check("cat ../secrets/key", Some(Path::new("/data/work")))
                .is_err()
        );
        // Denied working_dir itself.
        assert!(p.check("ls", Some(Path::new("/data/secrets"))).is_err());
        assert!(
            p.check("cat README.md", Some(Path::new("/tmp/project")))
                .is_ok()
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolves_symlinks_to_denied_targets() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = dir.path().join("secrets");
        std::fs::create_dir(&secrets).unwrap();
        let key = secrets.join("api_key");
        std::fs::write(&key, "topsecret").unwrap();

        let link = dir.path().join("innocent.txt");
        std::os::unix::fs::symlink(&key, &link).unwrap();

        let canon_secrets = std::fs::canonicalize(&secrets).unwrap();
        let pattern = format!("{}/**", canon_secrets.display());
        let p = policy(&[&pattern], ExecOpaquePolicy::Allow);

        let cmd = format!("cat {}", link.display());
        assert!(
            p.check(&cmd, None).is_err(),
            "symlink pointing into denied directory must be blocked"
        );

        // Regression: symlink to a subdirectory followed by `..` must resolve
        // the symlink BEFORE folding `..`, catching `/tmp/link/../api_key`
        // (both existing and non-existent targets).
        let sub = secrets.join("private");
        std::fs::create_dir(&sub).unwrap();
        let sub_link = dir.path().join("sub_link");
        std::os::unix::fs::symlink(&sub, &sub_link).unwrap();

        let traversal_existing = format!("cat {}/../api_key", sub_link.display());
        assert!(
            p.check(&traversal_existing, None).is_err(),
            "symlink followed by `..` to existing denied file must be blocked"
        );
        let traversal_nonexistent = format!("touch {}/../new_key", sub_link.display());
        assert!(
            p.check(&traversal_nonexistent, None).is_err(),
            "symlink followed by `..` to non-existent denied file must be blocked"
        );
    }

    #[test]
    fn blocks_paths_attached_to_short_cli_options() {
        let p = policy(
            &["/data/secrets/**", "**/.env*", "**/*.key", "/etc/shadow"],
            ExecOpaquePolicy::Allow,
        );

        assert!(
            p.check("grep -f/data/secrets/patterns input.txt", None)
                .is_err()
        );
        assert!(
            p.check("grep -nf/data/secrets/patterns input.txt", None)
                .is_err()
        );
        assert!(
            p.check(
                "grep -nfsecrets/patterns input.txt",
                Some(Path::new("/data"))
            )
            .is_err()
        );
        assert!(p.check("tar -C/data/secrets -cf - .", None).is_err());
        assert!(
            p.check(
                "grep -f../secrets/key input.txt",
                Some(Path::new("/data/work"))
            )
            .is_err()
        );
        assert!(
            p.check("grep -f.env input.txt", Some(Path::new("/tmp/project")))
                .is_err()
        );
        assert!(
            p.check("grep -nf.env input.txt", Some(Path::new("/tmp/project")))
                .is_err()
        );
        // Many repeated flags before an attached filename must still be caught.
        assert!(
            p.check(
                "grep -nnnnnnnnf.env public.txt",
                Some(Path::new("/tmp/project"))
            )
            .is_err(),
            "long bundled short-option prefix must not bypass fs_deny_paths"
        );
        assert!(
            p.check(
                "grep -fsecret.key input.txt",
                Some(Path::new("/tmp/project"))
            )
            .is_err()
        );
        // Normal flags without denied paths remain allowed.
        assert!(p.check("ls -la /tmp", Some(Path::new("/tmp"))).is_ok());
        assert!(
            p.check("grep -rn foo /tmp/src", Some(Path::new("/tmp")))
                .is_ok()
        );
    }

    #[test]
    fn fail_closed_policy_denies_all_commands() {
        let p = ExecFsDenyPolicy::fail_closed("invalid glob".into());
        let err = p.check("echo hello", None).unwrap_err();
        assert!(err.to_string().contains("invalid tools.exec.fs_deny_paths"));
    }

    #[test]
    fn opaque_constructs_honor_on_opaque_policy() {
        let deny = policy(&["/data/secrets/**"], ExecOpaquePolicy::Deny);
        let allow = policy(&["/data/secrets/**"], ExecOpaquePolicy::Allow);
        let warn_p = policy(&["/data/secrets/**"], ExecOpaquePolicy::Warn);

        let opaque_cmds = [
            "cat $(echo /data/secrets/key)",
            "cat `echo /data/secrets/key`",
            "cat $SECRET_PATH",
            "cat ${SECRET_PATH}",
            "cat <(echo hi)",
            "echo L2V0Yy9zaGFkb3c= | base64 -d",
            "eval 'cat /data/secrets/key'",
            "sh -c 'cat /data/secrets/key'",
            "bash -c 'cat /data/secrets/key'",
            "python3 -c 'print(open(\"/data/secrets/key\").read())'",
            "perl -e 'open(F, \"/data/secrets/key\")'",
            "node -e 'require(\"fs\").readFileSync(\"/data/secrets/key\")'",
            "cat /tmp/list | xargs cat",
            "env cat /tmp/safe.txt",
            "find /tmp -exec cat {} +",
            "cat /data/sec*/key",
            "cat .e*",
            "cat /data/secret?/key",
            "cat /data/s[e]crets/key",
            "cat /data/{secrets}/key",
            "cat /data/{a,secrets}/key",
            "cat ~root/.ssh/id_rsa",
            "cat ~+/.env",
            "cat<~root/.ssh/id_rsa",
            "dd if=~root/.ssh/id_rsa",
            "PATH=/bin:~root/bin ls",
            "cd - && cat key",
            "popd && cat key",
            "pushd +1 && cat key",
            "command sh -c 'cat /tmp/a'",
        ];

        for cmd in opaque_cmds {
            assert!(
                deny.check(cmd, None).is_err(),
                "on_opaque=deny must reject '{cmd}'"
            );
            assert!(
                allow.check(cmd, None).is_ok() || cmd.contains("/data/secrets/"),
                "on_opaque=allow should not fail on opaque construct alone for '{cmd}'"
            );
        }

        // Default ExecOpaquePolicy is Deny (fail-closed when fs_deny_paths is configured).
        assert_eq!(ExecOpaquePolicy::default(), ExecOpaquePolicy::Deny);

        // Quoted literals, escaped metacharacters, and mid-word tildes (such as
        // Git revisions) are NOT expanded by the shell and must not trigger
        // false positives under on_opaque = deny.
        for safe_cmd in [
            "echo '$HOME'",
            "grep \"foo*\" /tmp/file.txt",
            "echo 'a?b'",
            "echo \"[0-9]\"",
            "echo \"{a,b}\"",
            "echo \"~root/.ssh/id_rsa\"",
            r"echo \*",
            "cat ~/safe.txt",
            "[ -f /tmp/safe.txt ]",
            "git diff HEAD~1 HEAD",
            "git log HEAD~3..HEAD",
            "git show main~2",
            "command -v python3",
        ] {
            assert!(
                deny.check(safe_cmd, Some(Path::new("/tmp"))).is_ok(),
                "quoted/safe command '{safe_cmd}' must not be rejected as opaque"
            );
        }
        assert!(warn_p.check("echo $HOME", None).is_ok());
    }

    #[test]
    fn tracks_cd_and_pushd_working_directory_changes() {
        let deny = policy(&["/data/secrets/**"], ExecOpaquePolicy::Deny);
        let allow = policy(&["/data/secrets/**"], ExecOpaquePolicy::Allow);

        let bypass_cmds = [
            "cd /data; cat secrets/key",
            "cd /data && cat secrets/key",
            "cd -P /data && cat secrets/key",
            "cd -- /data && cat secrets/key",
            "cd /data 2>/dev/null; cat secrets/key",
            "pushd /data && cat secrets/key",
            "pushd -n /data && cat secrets/key",
            "cd /data/secrets && ls",
            "cd /data/sub && cd .. && cat secrets/key",
            "command cd /data; cat secrets/key",
            "builtin cd /data; cat secrets/key",
            "if true; then cd /data; fi; cat secrets/key",
        ];

        for cmd in bypass_cmds {
            assert!(
                deny.check(cmd, Some(Path::new("/tmp"))).is_err(),
                "on_opaque=deny must block cd/pushd bypass '{cmd}'"
            );
            assert!(
                allow.check(cmd, Some(Path::new("/tmp"))).is_err(),
                "on_opaque=allow must still block cd/pushd path bypass '{cmd}'"
            );
        }

        // Conditional or subshell `cd` away from `/data` must not drop `/data`
        // from the tracked candidate directories for subsequent segments.
        assert!(
            deny.check(
                "false && cd /tmp; cat secrets/key",
                Some(Path::new("/data"))
            )
            .is_err()
        );
        assert!(
            deny.check(
                "(cd /tmp; echo ok); cat secrets/key",
                Some(Path::new("/data"))
            )
            .is_err()
        );

        // Benign `cd` commands outside denied paths still pass.
        assert!(deny.check("cd /tmp && ls", Some(Path::new("/tmp"))).is_ok());
        assert!(
            deny.check("cd /tmp && cat README.md", Some(Path::new("/tmp")))
                .is_ok()
        );
    }

    #[test]
    fn huge_single_dash_argument_fails_closed_without_excessive_allocation() {
        let p = policy(&["/data/secrets/**"], ExecOpaquePolicy::Deny);
        let huge_arg = format!("-{}", "a".repeat(65_536));
        let cmd = format!("echo {huge_arg}");
        let err = p.check(&cmd, Some(Path::new("/tmp"))).unwrap_err();
        assert!(
            err.to_string().contains("path-inspection length limit"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn exec_tool_enforces_fs_deny_policy_on_host() {
        use {crate::exec::ExecTool, moltis_agents::tool_registry::AgentTool, std::sync::Arc};

        let dir = tempfile::tempdir().unwrap();
        let secrets = dir.path().join("secrets");
        std::fs::create_dir(&secrets).unwrap();
        let secret_file = secrets.join("token.txt");
        std::fs::write(&secret_file, "secret-value").unwrap();
        let safe_file = dir.path().join("public.txt");
        std::fs::write(&safe_file, "public-value").unwrap();

        let canon_secrets = std::fs::canonicalize(&secrets).unwrap();
        let pattern = format!("{}/**", canon_secrets.display());
        let policy = Arc::new(policy(&[&pattern], ExecOpaquePolicy::Deny));
        let tool = ExecTool::default().with_fs_deny_policy(policy);

        // Denied host path fails before spawning.
        let denied = tool
            .execute(serde_json::json!({
                "command": format!("cat '{}'", secret_file.display())
            }))
            .await;
        assert!(denied.is_err(), "denied path must be rejected by ExecTool");
        assert!(
            denied.unwrap_err().to_string().contains("fs_deny_paths"),
            "error should mention fs_deny_paths"
        );

        // Opaque construct rejected when on_opaque = deny.
        let opaque = tool
            .execute(serde_json::json!({
                "command": "cat $(echo /tmp/x)"
            }))
            .await;
        assert!(opaque.is_err());

        // Non-denied path succeeds.
        let ok = tool
            .execute(serde_json::json!({
                "command": format!("cat '{}'", safe_file.display())
            }))
            .await
            .unwrap();
        assert_eq!(ok["exit_code"], 0);
        assert_eq!(ok["stdout"].as_str().unwrap().trim(), "public-value");
    }
}

//! Shell word tokenization, command-segment splitting, and opaque-construct
//! detection for `tools.exec.fs_deny_paths`.

use std::path::Path;

#[derive(Debug, Clone)]
pub(super) struct ShellToken {
    pub(super) value: String,
    pub(super) is_command_pos: bool,
    pub(super) is_redirect_target: bool,
    pub(super) segment_id: usize,
}

/// Shell-aware tokenizer that separates words on unquoted whitespace and shell
/// control/redirection operators (`;`, `&`, `|`, `<`, `>`, `(`, `)`, `\n`) while
/// respecting single quotes, double quotes, and backslash escapes.
pub(super) fn tokenize_shell_words(command: &str) -> Vec<ShellToken> {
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
                // POSIX shell treats backslash-newline as a line continuation
                // (drops both characters) rather than an embedded newline.
                if chars[i + 1] == '\n' {
                    i += 2;
                } else if chars[i + 1] == '\r' && chars.get(i + 2) == Some(&'\n') {
                    i += 3;
                } else {
                    current.push(chars[i + 1]);
                    has_token = true;
                    i += 2;
                }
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
                // Drop POSIX shell line continuations (`\` + newline) so
                // `/data/sec\<LF>rets/key` tokenizes as `/data/secrets/key`.
                if chars[i + 1] == '\n' {
                    i += 2;
                } else if chars[i + 1] == '\r' && chars.get(i + 2) == Some(&'\n') {
                    i += 3;
                } else {
                    current.push(chars[i + 1]);
                    has_token = true;
                    i += 2;
                }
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

pub(super) fn split_command_segments(tokens: &[ShellToken]) -> Vec<&[ShellToken]> {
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
pub(super) fn resolve_effective_command(segment: &[ShellToken]) -> Option<(&str, &[ShellToken])> {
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

pub(super) enum CdTarget<'a> {
    Home,
    Path(&'a str),
    Opaque,
}

pub(super) fn extract_cd_target<'a>(bin: &str, args: &'a [ShellToken]) -> CdTarget<'a> {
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
pub(super) fn detect_opaque_construct(
    command: &str,
    tokens: &[ShellToken],
) -> Option<&'static str> {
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
                Some(next)
                    if next.is_ascii_alphanumeric()
                        || matches!(*next, '_' | '@' | '*' | '#' | '?' | '-' | '$' | '!' | '"') =>
                {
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
        if bin == "git" && has_opaque_git_override(args) {
            return Some("git config/exec override");
        }
    }

    None
}

/// Detect `git` invocations that override config or external execution hooks
/// (`git -c alias.x='!...'`, `git --config-env=...`, `git --exec-path=...`,
/// and transport subcommand `--upload-pack` / `--receive-pack` options before
/// `--`). Global `-c` is checked strictly before the subcommand so benign
/// subcommand flags like `git switch -c branch` and searches like
/// `git grep -- --upload-pack` remain allowed.
fn has_opaque_git_override(args: &[ShellToken]) -> bool {
    let mut subcommand: Option<&str> = None;
    let mut after_subcommand_double_dash = false;
    let mut skip_next = false;

    for tok in args {
        if tok.is_redirect_target {
            continue;
        }
        let val = tok.value.as_str();
        if let Some(sub) = subcommand {
            if after_subcommand_double_dash {
                continue;
            }
            if val == "--" {
                after_subcommand_double_dash = true;
                continue;
            }
            let is_transport_subcmd = matches!(
                sub,
                "clone"
                    | "fetch"
                    | "pull"
                    | "push"
                    | "ls-remote"
                    | "archive"
                    | "send-pack"
                    | "fetch-pack"
                    | "submodule"
            );
            if is_transport_subcmd
                && (matches!(val, "--upload-pack" | "--receive-pack")
                    || val.starts_with("--upload-pack=")
                    || val.starts_with("--receive-pack="))
            {
                return true;
            }
            continue;
        }
        if skip_next {
            skip_next = false;
            continue;
        }
        if val == "--" {
            subcommand = Some("");
            after_subcommand_double_dash = true;
            continue;
        }
        if val == "-c"
            || (val.starts_with("-c") && val.len() > 2)
            || val == "--config-env"
            || val.starts_with("--config-env=")
            || val == "--exec-path"
            || val.starts_with("--exec-path=")
        {
            return true;
        }
        if matches!(
            val,
            "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix"
        ) {
            skip_next = true;
            continue;
        }
        if !val.starts_with('-') {
            subcommand = Some(val);
        }
    }
    false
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
    if matches!(
        bin,
        "eval"
            | "exec"
            | "source"
            | "."
            | "env"
            | "xargs"
            | "nohup"
            | "nice"
            | "ionice"
            | "timeout"
            | "stdbuf"
            | "setsid"
            | "script"
            | "sudo"
            | "doas"
            | "su"
            | "runuser"
            | "chroot"
            | "unshare"
            | "nsenter"
            | "strace"
            | "ltrace"
            | "watch"
            | "parallel"
            | "flock"
            | "taskset"
            | "chrt"
            | "numactl"
            | "prlimit"
            | "expect"
            | "busybox"
            | "toybox"
            | "make"
            | "gmake"
            | "ninja"
            | "just"
            | "cmake"
            | "meson"
            | "docker"
            | "podman"
            | "nerdctl"
            | "kubectl"
            | "helm"
            | "npm"
            | "npx"
            | "yarn"
            | "pnpm"
            | "bunx"
            | "cargo"
            | "rake"
            | "gradle"
            | "mvn"
            | "ant"
            | "scons"
            | "bazel"
            | "buck2"
            | "tmux"
            | "screen"
            | "ssh"
            | "mosh"
            | "rsh"
            | "at"
            | "batch"
            | "systemd-run"
            | "launchctl"
    ) {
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
            | "sed"
            | "gsed"
            | "vim"
            | "nvim"
            | "vi"
            | "view"
            | "ex"
            | "ed"
            | "red"
            | "emacs"
            | "emacsclient"
            | "gdb"
            | "lldb"
            | "sqlite3"
            | "psql"
            | "mysql"
            | "mariadb"
            | "gnuplot"
            | "m4"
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

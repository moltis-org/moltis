//! Shell-aware command analysis for `ExecTool` approval gating.
//!
//! `ExecTool` hands commands to `sh -c "<command>"`, so fast-path approval
//! (`SAFE_BINS` and custom `allowlist`) must classify the **entire** command
//! string — never just the first whitespace token.
//!
//! Design invariants:
//! - `SAFE_BINS` contains strictly read-only utilities with no arbitrary
//!   command execution or arbitrary file-write capability. Utilities such as
//!   `awk`, `sed`, `xargs`, `tee`, `env`, `command`, `sort`, `uniq`, `yq`, and
//!   `file` are deliberately excluded.
//! - Chaining (`;`, `&&`, `||`, `&`, `\n`), redirections (`>`, `<`), subshells
//!   (`(`, `)`), command grouping (`{`, `}`), command/arithmetic substitutions
//!   (`$(...)`, backticks), ANSI-C/locale quoting differentials (`$'...'`,
//!   `$"..."`), and unclosed quotes are rejected from fast-path auto-approval.
//! - Simple `|` pipelines are permitted only when **every** segment is
//!   independently safe (or independently matches the configured allowlist) and
//!   free of redirections, dangerous env-var prefixes, and untrusted paths.

use super::{DANGEROUS_ENV_VARS, strip_heredoc_bodies};

/// Well-known read-only binaries that don't need approval when no explicit
/// allowlist is configured.
///
/// Every entry must be free of arbitrary command-execution and arbitrary
/// file-writing features (and any flag-guarded utilities like `date` or
/// `hostname` have explicit argument checks in [`safe_bin_args_allowed`]).
pub const SAFE_BINS: &[&str] = &[
    "cat",
    "echo",
    "printf",
    "head",
    "tail",
    "wc",
    "cut",
    "tr",
    "grep",
    "egrep",
    "fgrep",
    "jq",
    "date",
    "cal",
    "ls",
    "pwd",
    "whoami",
    "hostname",
    "uname",
    "printenv",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "diff",
    "comm",
    "paste",
    "true",
    "false",
    "test",
    "[",
    "seq",
    "yes",
    "rev",
    "fold",
    "expand",
    "unexpand",
    "md5sum",
    "sha256sum",
    "sha1sum",
    "b2sum",
    "stat",
    "du",
    "df",
    "free",
    "which",
    "type",
];

/// Standard system directories trusted when a command specifies an explicit
/// path to a binary (e.g. `/usr/bin/grep`). Paths outside these directories
/// (such as `./cat`, `/tmp/echo`, or `/usr/bin/../tmp/cat`) are not treated as
/// trusted safe binaries.
const TRUSTED_BIN_DIRS: &[&str] = &["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];

/// A single parsed token from a simple shell command segment.
#[derive(Debug, Clone)]
struct ShellToken<'a> {
    raw: &'a str,
    start: usize,
    end: usize,
    value: String,
    has_quotes_or_escapes: bool,
    has_expansion: bool,
    has_glob: bool,
}

/// A parsed command argument with expansion metadata.
#[derive(Debug, Clone)]
pub(crate) struct ShellArg {
    pub value: String,
    pub has_expansion: bool,
}

/// A parsed simple command inside a safe pipeline.
#[derive(Debug, Clone)]
pub(crate) struct SimpleCommand<'a> {
    /// Full trimmed slice of the segment (including any leading `VAR=val`
    /// assignments).
    pub raw_segment: &'a str,
    /// True when one or more leading `VAR=val` assignments precede the binary.
    pub has_env_assignments: bool,
    /// Byte offset of the binary token within `raw_segment`.
    pub bin_offset_in_segment: usize,
    /// Raw binary token (guaranteed plain literal without quotes/escapes/globs).
    pub raw_bin: &'a str,
    /// Basename of the binary.
    pub bin_name: &'a str,
    /// True when `raw_bin` is either a bare name (resolved via trusted `PATH`)
    /// or directly inside one of [`TRUSTED_BIN_DIRS`].
    pub is_trusted_path: bool,
    /// Parsed argument values following the binary token.
    pub args: Vec<ShellArg>,
}

/// Returns true if `name` is a valid POSIX shell variable identifier
/// (`[A-Za-z_][A-Za-z0-9_]*`).
fn is_posix_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Returns true if `key` matches any entry in [`DANGEROUS_ENV_VARS`].
fn is_dangerous_env_var(key: &str) -> bool {
    DANGEROUS_ENV_VARS
        .iter()
        .any(|d| d.eq_ignore_ascii_case(key))
}

/// Extract the POSIX variable name if `raw_token` is an unquoted `NAME=...`
/// environment variable assignment.
fn env_assignment_key(raw_token: &str) -> Option<&str> {
    let (key, _) = raw_token.split_once('=')?;
    if is_posix_ident(key) {
        Some(key)
    } else {
        None
    }
}

/// Consume `${IDENT}` starting right after `$` (at `{`).
///
/// Only strictly simple `${IDENT}` (pure `[A-Za-z_][A-Za-z0-9_]*` followed by
/// `}`) is accepted. Parameter transformations (`${var@P}`), default-value
/// expansions (`${var:-$(id)}`), array subscripts, and unclosed braces are
/// rejected.
fn consume_simple_braced_var(src: &str, brace_idx: usize) -> Option<(usize, &str)> {
    let bytes = src.as_bytes();
    if bytes.get(brace_idx) != Some(&b'{') {
        return None;
    }
    let name_start = brace_idx + 1;
    let mut i = name_start;
    while i < bytes.len() && bytes[i] != b'}' {
        i += 1;
    }
    if bytes.get(i) != Some(&b'}') {
        return None;
    }
    let name = &src[name_start..i];
    if !is_posix_ident(name) {
        return None;
    }
    Some((i + 1, &src[brace_idx - 1..=i]))
}

/// Consume the next full UTF-8 character starting at `idx`, returning `(ch, next_idx)`.
fn next_char_at(src: &str, idx: usize) -> Option<(char, usize)> {
    let ch = src.get(idx..)?.chars().next()?;
    Some((ch, idx + ch.len_utf8()))
}

/// Parse a command string into one or more pipeline-separated [`SimpleCommand`]s.
///
/// Returns `None` if the command is empty, syntactically invalid (unclosed
/// quotes, dangling backslash, empty pipeline stage), or contains any
/// non-pipeline shell control operator, redirection, subshell, command
/// substitution, newline, quoting differential (`$'...'`, `$"..."`), or
/// dangerous environment variable prefix.
pub(crate) fn parse_safe_pipeline<'a>(command: &'a str) -> Option<Vec<SimpleCommand<'a>>> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Reject multiline commands, carriage returns, and NUL bytes outright.
    if trimmed.bytes().any(|b| matches!(b, b'\n' | b'\r' | 0)) {
        return None;
    }

    let bytes = trimmed.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let mut raw_segments: Vec<Vec<ShellToken<'a>>> = Vec::new();
    let mut current_segment: Vec<ShellToken<'a>> = Vec::new();

    // Active token state.
    let mut tok_start: Option<usize> = None;
    let mut tok_val = String::new();
    let mut tok_quotes_or_escapes = false;
    let mut tok_expansion = false;
    let mut tok_glob = false;

    let flush_token = |end: usize,
                       tok_start: &mut Option<usize>,
                       tok_val: &mut String,
                       tok_quotes_or_escapes: &mut bool,
                       tok_expansion: &mut bool,
                       tok_glob: &mut bool,
                       seg: &mut Vec<ShellToken<'a>>| {
        if let Some(start) = tok_start.take() {
            seg.push(ShellToken {
                raw: &trimmed[start..end],
                start,
                end,
                value: std::mem::take(tok_val),
                has_quotes_or_escapes: std::mem::take(tok_quotes_or_escapes),
                has_expansion: std::mem::take(tok_expansion),
                has_glob: std::mem::take(tok_glob),
            });
        }
    };

    while i < len {
        let b = bytes[i];

        match b {
            b' ' | b'\t' => {
                flush_token(
                    i,
                    &mut tok_start,
                    &mut tok_val,
                    &mut tok_quotes_or_escapes,
                    &mut tok_expansion,
                    &mut tok_glob,
                    &mut current_segment,
                );
                i += 1;
            },
            // Unquoted `#` at the start of a word begins a shell comment.
            // Because newlines were already rejected above, this consumes the
            // remainder of the line.
            b'#' if tok_start.is_none() => {
                break;
            },
            // Pipeline separator `|`. Reject `||`, `|&`, and empty stages.
            b'|' => {
                if matches!(bytes.get(i + 1), Some(b'|' | b'&')) {
                    return None;
                }
                flush_token(
                    i,
                    &mut tok_start,
                    &mut tok_val,
                    &mut tok_quotes_or_escapes,
                    &mut tok_expansion,
                    &mut tok_glob,
                    &mut current_segment,
                );
                if current_segment.is_empty() {
                    return None;
                }
                raw_segments.push(std::mem::take(&mut current_segment));
                i += 1;
            },
            // Forbidden unquoted shell operators, redirections, subshells,
            // grouping, and backtick command substitution.
            b';' | b'&' | b'>' | b'<' | b'(' | b')' | b'{' | b'}' | b'`' => {
                return None;
            },
            // Single-quoted literal string. POSIX `sh` has NO escaping inside
            // single quotes; only the next `'` terminates the quote.
            b'\'' => {
                if tok_start.is_none() {
                    tok_start = Some(i);
                }
                tok_quotes_or_escapes = true;
                i += 1;
                let content_start = i;
                while i < len && bytes[i] != b'\'' {
                    i += 1;
                }
                if i >= len {
                    return None; // Unclosed single quote.
                }
                tok_val.push_str(&trimmed[content_start..i]);
                i += 1; // Skip closing `'`.
            },
            // Double-quoted string: `$()` and backticks STILL execute inside
            // double quotes and must be rejected.
            b'"' => {
                if tok_start.is_none() {
                    tok_start = Some(i);
                }
                tok_quotes_or_escapes = true;
                i += 1;
                let mut closed = false;
                while i < len {
                    match bytes[i] {
                        b'"' => {
                            i += 1;
                            closed = true;
                            break;
                        },
                        b'\\' => {
                            i += 1;
                            let (escaped, next_i) = next_char_at(trimmed, i)?;
                            // In POSIX double quotes, `\` escapes `"`, `\`, `$`, `` ` ``.
                            // For other characters the backslash is preserved literally.
                            if !matches!(escaped, '"' | '\\' | '$' | '`') {
                                tok_val.push('\\');
                            }
                            tok_val.push(escaped);
                            i = next_i;
                        },
                        b'`' => return None,
                        b'$' => {
                            tok_expansion = true;
                            match bytes.get(i + 1) {
                                Some(b'(') => return None,
                                Some(b'{') => {
                                    let (next_i, var_text) =
                                        consume_simple_braced_var(trimmed, i + 1)?;
                                    tok_val.push_str(var_text);
                                    i = next_i;
                                },
                                _ => {
                                    tok_val.push('$');
                                    i += 1;
                                },
                            }
                        },
                        _ => {
                            let (ch, next_i) = next_char_at(trimmed, i)?;
                            tok_val.push(ch);
                            i = next_i;
                        },
                    }
                }
                if !closed {
                    return None; // Unclosed double quote.
                }
            },
            // Unquoted backslash escape.
            b'\\' => {
                if tok_start.is_none() {
                    tok_start = Some(i);
                }
                tok_quotes_or_escapes = true;
                i += 1;
                let (escaped, next_i) = next_char_at(trimmed, i)?;
                tok_val.push(escaped);
                i = next_i;
            },
            // Unquoted `$`: reject `$(...)`, `$((...))`, `$'...'`, `$"..."`,
            // and complex `${...}` parameter expansions.
            b'$' => {
                if tok_start.is_none() {
                    tok_start = Some(i);
                }
                tok_expansion = true;
                match bytes.get(i + 1) {
                    Some(b'(' | b'\'' | b'"') => return None,
                    Some(b'{') => {
                        let (next_i, var_text) = consume_simple_braced_var(trimmed, i + 1)?;
                        tok_val.push_str(var_text);
                        i = next_i;
                    },
                    _ => {
                        tok_val.push('$');
                        i += 1;
                    },
                }
            },
            // Unquoted glob characters (allowed in arguments and bare `[` test
            // command, rejected in arbitrary binary names).
            b'*' | b'?' | b'[' => {
                if tok_start.is_none() {
                    tok_start = Some(i);
                }
                tok_glob = true;
                tok_val.push(char::from(b));
                i += 1;
            },
            _ => {
                if tok_start.is_none() {
                    tok_start = Some(i);
                }
                let (ch, next_i) = next_char_at(trimmed, i)?;
                tok_val.push(ch);
                i = next_i;
            },
        }
    }

    flush_token(
        i,
        &mut tok_start,
        &mut tok_val,
        &mut tok_quotes_or_escapes,
        &mut tok_expansion,
        &mut tok_glob,
        &mut current_segment,
    );

    if current_segment.is_empty() {
        // Either the command was blank/comment-only or ended with a trailing `|`.
        return None;
    }
    raw_segments.push(current_segment);

    let mut commands = Vec::with_capacity(raw_segments.len());
    for seg in raw_segments {
        let seg_start = seg.first()?.start;
        let seg_end = seg.last()?.end;
        let mut idx = 0;

        // Consume leading `VAR=val` assignments, rejecting any dangerous env var.
        while idx < seg.len() {
            let tok = &seg[idx];
            if let Some(key) = env_assignment_key(tok.raw) {
                if is_dangerous_env_var(key) {
                    return None;
                }
                idx += 1;
            } else {
                break;
            }
        }

        let bin_tok = seg.get(idx)?;

        // Reject quoted, escaped, expanded, tilde-prefixed, or globbed binary
        // names (while still permitting the standard `[` test builtin).
        if bin_tok.has_quotes_or_escapes
            || bin_tok.has_expansion
            || bin_tok.raw.starts_with('~')
            || (bin_tok.has_glob && bin_tok.raw != "[")
        {
            return None;
        }

        let raw_bin = bin_tok.raw;
        let (bin_name, is_trusted_path) = match raw_bin.rsplit_once('/') {
            None => (raw_bin, true),
            Some((dir, name)) => {
                let trusted = !name.is_empty() && TRUSTED_BIN_DIRS.contains(&dir);
                (name, trusted)
            },
        };

        let raw_segment = trimmed[seg_start..seg_end].trim_end();
        let has_env_assignments = idx > 0;
        let bin_offset_in_segment = bin_tok.start - seg_start;
        let args = seg[idx + 1..]
            .iter()
            .map(|t| ShellArg {
                value: t.value.clone(),
                has_expansion: t.has_expansion,
            })
            .collect();

        commands.push(SimpleCommand {
            raw_segment,
            has_env_assignments,
            bin_offset_in_segment,
            raw_bin,
            bin_name,
            is_trusted_path,
            args,
        });
    }

    Some(commands)
}

/// Returns true if `fmt` is a valid read-only `--iso-8601` / `-I` precision.
fn is_valid_iso8601_fmt(fmt: &str) -> bool {
    matches!(fmt, "" | "date" | "hours" | "minutes" | "seconds" | "ns")
}

/// Returns true if `fmt` is a valid read-only `--rfc-3339` precision.
fn is_valid_rfc3339_fmt(fmt: &str) -> bool {
    matches!(fmt, "date" | "seconds" | "ns")
}

/// Strict allowlist argument checks for binaries in [`SAFE_BINS`] that have
/// privileged mutation flags (such as `date --set` or `hostname --file`).
///
/// Fails closed: unknown flags, GNU long-option abbreviations (e.g.
/// `date --se=...` or `hostname --fi=...`), and arguments containing shell
/// variable expansions (`$FLAGS`, `-${FLAGS}`) are rejected.
fn safe_bin_args_allowed(bin: &str, args: &[ShellArg]) -> bool {
    match bin {
        "date" => {
            let mut expects_value = false;
            let mut expects_rfc3339 = false;
            for arg in args {
                // Reject any shell variable expansion in `date` arguments so
                // inherited env vars cannot smuggle `--set` or a timestamp.
                if arg.has_expansion {
                    return false;
                }
                let val = arg.value.as_str();
                if expects_rfc3339 {
                    if !is_valid_rfc3339_fmt(val) {
                        return false;
                    }
                    expects_rfc3339 = false;
                    continue;
                }
                if expects_value {
                    expects_value = false;
                    continue;
                }
                if val.starts_with("--") {
                    if matches!(
                        val,
                        "--universal"
                            | "--utc"
                            | "--rfc-email"
                            | "--rfc-2822"
                            | "--rfc-822"
                            | "--iso-8601"
                            | "--version"
                            | "--help"
                    ) {
                        continue;
                    }
                    if matches!(val, "--date" | "--file" | "--reference") {
                        expects_value = true;
                        continue;
                    }
                    if val == "--rfc-3339" {
                        expects_rfc3339 = true;
                        continue;
                    }
                    if val.starts_with("--date=")
                        || val.starts_with("--file=")
                        || val.starts_with("--reference=")
                    {
                        continue;
                    }
                    if let Some(fmt) = val.strip_prefix("--iso-8601=") {
                        if !is_valid_iso8601_fmt(fmt) {
                            return false;
                        }
                        continue;
                    }
                    if let Some(fmt) = val.strip_prefix("--rfc-3339=") {
                        if !is_valid_rfc3339_fmt(fmt) {
                            return false;
                        }
                        continue;
                    }
                    // Fail closed on any unrecognized long option or GNU
                    // abbreviation (e.g. `--se=...`, `--s`, `--`).
                    return false;
                }
                if let Some(short) = val.strip_prefix('-') {
                    if short.is_empty() {
                        return false;
                    }
                    let mut chars = short.chars();
                    while let Some(c) = chars.next() {
                        match c {
                            'u' | 'R' => {},
                            'd' | 'f' | 'r' => {
                                if chars.as_str().is_empty() {
                                    expects_value = true;
                                }
                                break;
                            },
                            'I' => {
                                if !is_valid_iso8601_fmt(chars.as_str()) {
                                    return false;
                                }
                                break;
                            },
                            _ => return false,
                        }
                    }
                    continue;
                }
                // Bare positional arguments without `+` set the system clock on
                // POSIX/BSD/GNU `date` (e.g. `date 010100002020`).
                if !val.starts_with('+') {
                    return false;
                }
            }
            true
        },
        "hostname" => {
            for arg in args {
                if arg.has_expansion {
                    return false;
                }
                let val = arg.value.as_str();
                if val.starts_with("--") {
                    if matches!(
                        val,
                        "--all-fqdns"
                            | "--all-ip-addresses"
                            | "--alias"
                            | "--domain"
                            | "--fqdn"
                            | "--long"
                            | "--ip-address"
                            | "--short"
                            | "--nis"
                            | "--yp"
                            | "--version"
                            | "--help"
                    ) {
                        continue;
                    }
                    // Fail closed on any unrecognized long option or GNU
                    // abbreviation (e.g. `--fi=...`, `--file`, `--boot`, `--`).
                    return false;
                }
                if let Some(short) = val.strip_prefix('-') {
                    if short.is_empty() {
                        return false;
                    }
                    if short.chars().all(|c| {
                        matches!(c, 'A' | 'I' | 'a' | 'd' | 'f' | 'i' | 's' | 'y' | 'V' | 'h')
                    }) {
                        continue;
                    }
                    return false;
                }
                // Any non-flag positional argument attempts to set the hostname.
                return false;
            }
            true
        },
        _ => true,
    }
}

/// Extract the first command/binary from a shell command string (legacy single-
/// segment helper preserved for unit tests).
///
/// Returns `None` when the command is empty **or** when a leading env-var
/// assignment uses a dangerous variable name (see [`DANGEROUS_ENV_VARS`]).
#[cfg(test)]
pub(super) fn extract_first_bin(command: &str) -> Option<&str> {
    let trimmed = command.trim();
    // Skip env var assignments at the start (e.g. `FOO=bar cmd`).
    let mut parts = trimmed.split_whitespace();
    for part in parts.by_ref() {
        if let Some((key, _)) = part.split_once('=') {
            if is_dangerous_env_var(key) {
                return None;
            }
        } else {
            return Some(part.rsplit('/').next().unwrap_or(part));
        }
    }
    None
}

/// Consume one shell word (respecting single/double quotes and backslash
/// escapes) starting at `i`, stopping before unquoted whitespace or shell
/// separators/redirections.
fn consume_shell_word(bytes: &[u8], mut i: usize) -> usize {
    let len = bytes.len();
    let mut w_single = false;
    let mut w_double = false;
    while i < len {
        let wb = bytes[i];
        if w_single {
            if wb == b'\'' {
                w_single = false;
            }
            i += 1;
        } else if w_double {
            if wb == b'\\' && i + 1 < len {
                i += 2;
            } else {
                if wb == b'"' {
                    w_double = false;
                }
                i += 1;
            }
        } else {
            match wb {
                b' ' | b'\t' | b';' | b'&' | b'|' | b'\n' | b'\r' | b'(' | b')' | b'{' | b'}'
                | b'`' | b'>' | b'<' => break,
                b'\'' => {
                    w_single = true;
                    i += 1;
                },
                b'"' => {
                    w_double = true;
                    i += 1;
                },
                b'\\' if i + 1 < len => {
                    i += 2;
                },
                _ => {
                    i += 1;
                },
            }
        }
    }
    i
}

/// If `bytes[i..]` begins a POSIX/bash I/O redirection (`>`, `>>`, `>|`, `>&`,
/// `<`, `<<`, `<<-`, `<<<`, `<&`, `<>`, `2>`, `&>`, `&>>`, etc.), consume the
/// redirection operator and its target word and return `Some(next_i)`.
fn try_consume_redirection(bytes: &[u8], i: usize) -> Option<usize> {
    let len = bytes.len();
    let mut p = i;

    // Optional leading fd digits (e.g. `2>/dev/null`, `10>&1`) or bash `&>`.
    if bytes.get(p) == Some(&b'&') && bytes.get(p + 1) == Some(&b'>') {
        p += 1;
    } else {
        while p < len && bytes[p].is_ascii_digit() {
            p += 1;
        }
    }

    let op = *bytes.get(p)?;
    if !matches!(op, b'>' | b'<') {
        return None;
    }
    p += 1;

    // Consume multi-character redirection operator suffix.
    match (op, bytes.get(p)) {
        (b'>', Some(b'>' | b'|' | b'&')) => p += 1,
        (b'<', Some(b'<' | b'&' | b'>')) => {
            let second = bytes[p];
            p += 1;
            if second == b'<' && matches!(bytes.get(p), Some(b'-' | b'<')) {
                p += 1;
            }
        },
        _ => {},
    }

    // Skip optional whitespace between operator and target (e.g. `> /dev/null`).
    while p < len && matches!(bytes[p], b' ' | b'\t') {
        p += 1;
    }

    // Consume target word if present (e.g. `/dev/null`, `1`, `EOF`).
    let target_end = consume_shell_word(bytes, p);
    Some(target_end)
}

/// Scan a shell command (including chained segments after `;`, `&&`, `||`, `|`,
/// `&`, newlines, or subshells) for any dangerous environment variable prefix
/// in command-start position.
///
/// Strips heredoc bodies first so documentation text inside a heredoc does not
/// trigger false positives, and skips POSIX leading I/O redirections (such as
/// `>/dev/null FOO=bar LD_PRELOAD=/evil.so cat`) before concluding that the
/// command word has been reached.
pub(crate) fn has_dangerous_env_var_prefix(command: &str) -> bool {
    let stripped = strip_heredoc_bodies(command);
    let src = stripped.as_ref();
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    // True while scanning leading redirections and `VAR=val` assignments at the
    // start of a command segment; cleared once the command word itself is reached.
    let mut at_segment_start = true;
    // True at a word boundary where unquoted `#` begins a shell comment.
    let mut at_word_start = true;
    let mut in_single = false;
    let mut in_double = false;

    while i < len {
        let b = bytes[i];

        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }

        if in_double {
            if b == b'\\' && i + 1 < len {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }

        match b {
            b' ' | b'\t' => {
                at_word_start = true;
                i += 1;
            },
            // Unquoted `#` only starts a comment at the start of a word.
            b'#' if at_word_start => {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            },
            // Bash `&>` / `&>>` redirection at segment start must NOT be split
            // into a background `&` separator before `>`.
            b'&' if at_segment_start && bytes.get(i + 1) == Some(&b'>') => {
                if let Some(next_i) = try_consume_redirection(bytes, i) {
                    i = next_i;
                    at_word_start = true;
                    continue;
                }
                at_segment_start = true;
                at_word_start = true;
                i += 1;
            },
            // Command separators reset segment-start and word-start position.
            b';' | b'&' | b'|' | b'\n' | b'\r' | b'(' | b')' | b'{' | b'}' | b'`' => {
                at_segment_start = true;
                at_word_start = true;
                i += 1;
            },
            _ if at_segment_start => {
                // Leading POSIX redirections (e.g. `>/dev/null`, `2>&1`,
                // `> /dev/null`) may appear before or between `VAR=val`
                // assignments in a simple command; skip them without leaving
                // segment-start state.
                if let Some(next_i) = try_consume_redirection(bytes, i) {
                    i = next_i;
                    at_word_start = true;
                    continue;
                }

                // Consume one shell word (respecting quotes/escapes) to see if
                // it is an unquoted `KEY=val` assignment or pipeline negation `!`.
                let word_start = i;
                i = consume_shell_word(bytes, i);
                if i == word_start {
                    i += 1;
                    at_segment_start = false;
                    at_word_start = false;
                    continue;
                }
                let word = &src[word_start..i];
                if word == "!" {
                    // POSIX pipeline negation `!` precedes assignments/command.
                    at_word_start = true;
                } else if let Some(key) = env_assignment_key(word) {
                    if is_dangerous_env_var(key) {
                        return true;
                    }
                    // Stay at_segment_start to inspect chained assignments like
                    // `FOO=bar LD_PRELOAD=/evil.so cat`.
                    at_word_start = false;
                } else {
                    at_segment_start = false;
                    at_word_start = false;
                }
            },
            b'\'' => {
                in_single = true;
                at_word_start = false;
                i += 1;
            },
            b'"' => {
                in_double = true;
                at_word_start = false;
                i += 1;
            },
            b'\\' if i + 1 < len => {
                at_word_start = false;
                i += 2;
            },
            _ => {
                at_word_start = false;
                i += 1;
            },
        }
    }

    false
}

/// Check if a command (or simple read-only pipeline) uses only binaries on
/// [`SAFE_BINS`] with no chaining, redirections, subshells, command
/// substitutions, dangerous env-var prefixes, or untrusted binary paths.
pub fn is_safe_command(command: &str) -> bool {
    let Some(segments) = parse_safe_pipeline(command) else {
        return false;
    };
    segments.iter().all(|seg| {
        seg.is_trusted_path
            && SAFE_BINS.contains(&seg.bin_name)
            && safe_bin_args_allowed(seg.bin_name, &seg.args)
    })
}

/// Match a single parsed [`SimpleCommand`] against a single allowlist pattern.
fn segment_matches_pattern(seg: &SimpleCommand<'_>, pattern: &str) -> bool {
    if pattern == "*" {
        return true;
    }

    let pattern_has_path = pattern.contains('/');

    // Leading env-var assignments (e.g. `GIT_SSH_COMMAND='sh /tmp/p' git ...`)
    // can instruct an allowlisted binary to spawn arbitrary helper programs.
    // Never strip assignments before matching: require the allowlist prefix to
    // explicitly cover both the assignment(s) and at least the start of the
    // binary name.
    if seg.has_env_assignments {
        if let Some(prefix) = pattern.strip_suffix('*') {
            if prefix.len() <= seg.bin_offset_in_segment || !seg.raw_segment.starts_with(prefix) {
                return false;
            }
            let bin_prefix_has_path = prefix[seg.bin_offset_in_segment..].contains('/');
            return bin_prefix_has_path || seg.is_trusted_path;
        }
        return false;
    }

    if let Some(prefix) = pattern.strip_suffix('*') {
        if prefix.is_empty() {
            return true;
        }
        if pattern_has_path {
            return seg.raw_bin.starts_with(prefix) || seg.raw_segment.starts_with(prefix);
        }
        return seg.is_trusted_path
            && (seg.bin_name.starts_with(prefix) || seg.raw_segment.starts_with(prefix));
    }

    if pattern_has_path {
        seg.raw_bin == pattern
    } else {
        seg.is_trusted_path && seg.bin_name == pattern
    }
}

/// Check if a command matches patterns in an allowlist.
///
/// An explicit `"*"` entry matches any command. Otherwise, the command must
/// parse as a clean simple command or pipeline (no chaining, redirections,
/// subshells, command substitutions, newlines, or dangerous env-var prefixes)
/// and **every** pipeline segment must match at least one allowlist pattern.
pub fn matches_allowlist(command: &str, allowlist: &[String]) -> bool {
    if allowlist.iter().any(|pattern| pattern == "*") {
        return true;
    }
    if allowlist.is_empty() {
        return false;
    }
    let Some(segments) = parse_safe_pipeline(command) else {
        return false;
    };
    segments.iter().all(|seg| {
        allowlist
            .iter()
            .any(|pattern| segment_matches_pattern(seg, pattern))
    })
}

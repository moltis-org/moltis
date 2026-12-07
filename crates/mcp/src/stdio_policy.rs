//! Security validation for stdio MCP server commands, arguments, and environment.
//!
//! Stdio MCP servers execute directly in the gateway process namespace (not inside
//! a tool sandbox). This module enforces a defense-in-depth policy that rejects:
//! - shell interpreters and generic command wrappers (`sh`, `bash`, `env`, `sudo`, …)
//! - inline code-evaluation flags on script runtimes (`python -c`, `node -e`, `deno eval`, …)
//! - shell metacharacters, whitespace, control characters, or path traversal in `command`
//! - dangerous dynamic-linker / runtime-hijack environment variables (`LD_PRELOAD`,
//!   `NODE_OPTIONS`, `PYTHONSTARTUP`, …)

use std::{
    collections::HashMap,
    path::{Component, Path},
};

use secrecy::{ExposeSecret, Secret};

use crate::error::{Error, Result};

/// Executable basenames (lowercased, without Windows script/exe suffixes) that
/// must never be launched as a stdio MCP server.
const BLOCKED_EXECUTABLES: &[&str] = &[
    // POSIX / Unix / Windows shells
    "sh",
    "bash",
    "rbash",
    "zsh",
    "rzsh",
    "dash",
    "ash",
    "ksh",
    "rksh",
    "csh",
    "tcsh",
    "fish",
    "busybox",
    "cmd",
    "powershell",
    "pwsh",
    // Generic command/privilege/process wrappers
    "env",
    "exec",
    "eval",
    "xargs",
    "sudo",
    "su",
    "doas",
    "nohup",
    "setsid",
    "timeout",
    "nice",
    "chroot",
    "nsenter",
    "unshare",
    "script",
    "expect",
    "osascript",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "find",
    "tmux",
    "screen",
    "nc",
    "ncat",
    "netcat",
    "socat",
    "curl",
    "wget",
];

/// Environment variables that can hijack dynamic linking or runtime startup.
const BLOCKED_ENV_VARS: &[&str] = &[
    "PATH",
    "PATHEXT",
    "COMSPEC",
    "SHELL",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "LD_CONFIG",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
    "BASH_ENV",
    "ENV",
    "ZDOTDIR",
    "NODE_OPTIONS",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "IFS",
];

/// Shell metacharacters that are never valid inside a single executable token.
const SHELL_METACHARS: &[char] = &[
    ';', '|', '&', '$', '`', '<', '>', '(', ')', '{', '}', '*', '?', '!', '\'', '"',
];

/// Validate a stdio MCP server's executable, arguments, and environment variables.
pub fn validate_stdio_config(
    command: &str,
    args: &[String],
    env: &HashMap<String, Secret<String>>,
) -> Result<()> {
    validate_command_token(command)?;
    let bin = executable_basename(command);
    if BLOCKED_EXECUTABLES.contains(&bin.as_str()) {
        return Err(Error::message(format!(
            "stdio MCP command '{command}' is not permitted: '{bin}' is a blocked shell or command wrapper"
        )));
    }

    validate_args(&bin, args)?;
    validate_env(env)?;
    Ok(())
}

fn validate_command_token(command: &str) -> Result<()> {
    if command.trim().is_empty() {
        return Err(Error::message("missing 'command' parameter"));
    }
    if command != command.trim() || command.chars().any(char::is_whitespace) {
        return Err(Error::message(
            "invalid stdio MCP 'command': must be a single executable path or name without whitespace",
        ));
    }
    if command.contains('\0') || command.chars().any(char::is_control) {
        return Err(Error::message(
            "invalid stdio MCP 'command': control characters are not permitted",
        ));
    }
    if command.chars().any(|c| SHELL_METACHARS.contains(&c)) {
        return Err(Error::message(
            "invalid stdio MCP 'command': shell metacharacters are not permitted",
        ));
    }
    #[cfg(not(windows))]
    if command.contains('\\') {
        return Err(Error::message(
            "invalid stdio MCP 'command': shell escape characters are not permitted",
        ));
    }
    if Path::new(command)
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(Error::message(
            "invalid stdio MCP 'command': path traversal ('..') is not permitted",
        ));
    }
    Ok(())
}

/// Extract the lowercased executable basename, stripping common Windows suffixes.
fn executable_basename(command: &str) -> String {
    let raw = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let lower = raw.to_ascii_lowercase();
    for suffix in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(stripped) = lower.strip_suffix(suffix) {
            return stripped.to_string();
        }
    }
    lower
}

fn validate_args(bin: &str, args: &[String]) -> Result<()> {
    for arg in args {
        if arg.contains('\0') {
            return Err(Error::message(
                "invalid stdio MCP 'args': NUL byte is not permitted",
            ));
        }
    }

    if is_python_bin(bin) {
        validate_python_args(args)?;
    } else if matches!(bin, "node" | "nodejs" | "bun") {
        validate_js_runtime_args(bin, args)?;
    } else if bin == "deno" {
        if args.first().is_some_and(|arg| arg == "eval") {
            return Err(Error::message(
                "stdio MCP command 'deno eval' is not permitted: inline code evaluation is blocked",
            ));
        }
    } else if matches!(bin, "perl" | "ruby") {
        validate_eval_flag_args(bin, args, &['e', 'E'])?;
    } else if bin == "php" {
        validate_eval_flag_args(bin, args, &['r', 'R', 'B', 'E'])?;
    }

    Ok(())
}

fn is_python_bin(bin: &str) -> bool {
    bin == "python"
        || bin
            .strip_prefix("python")
            .is_some_and(|rest| rest.starts_with(['2', '3']))
}

/// Block `python -c ...` inline code execution before the script/module argument.
fn validate_python_args(args: &[String]) -> Result<()> {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--" || !arg.starts_with('-') || arg == "-" {
            break;
        }
        // `-m <module>` starts module execution; subsequent args belong to the module.
        if arg == "-m" || arg.starts_with("-m") {
            break;
        }
        if matches!(arg.as_str(), "-W" | "-X" | "--check-hash-based-pycs") {
            skip_next = true;
            continue;
        }
        if !arg.starts_with("--") && arg[1..].contains('c') {
            return Err(Error::message(
                "stdio MCP python '-c' inline execution is not permitted",
            ));
        }
    }
    Ok(())
}

/// Block `node -e` / `--eval` / `-p` / `--print` before the script argument.
fn validate_js_runtime_args(bin: &str, args: &[String]) -> Result<()> {
    for arg in args {
        if arg == "--" || !arg.starts_with('-') || arg == "-" {
            break;
        }
        if matches!(arg.as_str(), "-e" | "--eval" | "-p" | "--print")
            || arg.starts_with("--eval=")
            || arg.starts_with("--print=")
            || (!arg.starts_with("--") && (arg[1..].contains('e') || arg[1..].contains('p')))
        {
            return Err(Error::message(format!(
                "stdio MCP '{bin}' inline evaluation flag '{arg}' is not permitted"
            )));
        }
    }
    Ok(())
}

/// Block short inline-eval flags (e.g. `-e` for perl/ruby, `-r` for php)
/// appearing before the script path.
fn validate_eval_flag_args(bin: &str, args: &[String], blocked_flags: &[char]) -> Result<()> {
    for arg in args {
        if arg == "--" || !arg.starts_with('-') || arg == "-" {
            break;
        }
        if !arg.starts_with("--") && arg[1..].chars().any(|c| blocked_flags.contains(&c)) {
            return Err(Error::message(format!(
                "stdio MCP '{bin}' inline evaluation flag '{arg}' is not permitted"
            )));
        }
    }
    Ok(())
}

fn validate_env(env: &HashMap<String, Secret<String>>) -> Result<()> {
    for (key, value) in env {
        if key.trim().is_empty()
            || key.contains('=')
            || key.contains('\0')
            || key.chars().any(char::is_control)
        {
            return Err(Error::message(format!(
                "invalid stdio MCP environment variable name '{key}'"
            )));
        }
        if value.expose_secret().contains('\0') {
            return Err(Error::message(format!(
                "invalid stdio MCP environment variable value for '{key}': NUL byte is not permitted"
            )));
        }
        if BLOCKED_ENV_VARS
            .iter()
            .any(|blocked| blocked.eq_ignore_ascii_case(key))
        {
            return Err(Error::message(format!(
                "stdio MCP environment variable '{key}' is not permitted"
            )));
        }
    }
    Ok(())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    fn empty_env() -> HashMap<String, Secret<String>> {
        HashMap::new()
    }

    #[test]
    fn allows_standard_mcp_commands() {
        assert!(
            validate_stdio_config(
                "npx",
                &[
                    "-y".into(),
                    "@modelcontextprotocol/server-filesystem".into(),
                    "/tmp".into()
                ],
                &empty_env()
            )
            .is_ok()
        );
        assert!(validate_stdio_config("uvx", &["mcp-server-fetch".into()], &empty_env()).is_ok());
        assert!(
            validate_stdio_config(
                "/usr/local/bin/mcp-server-git",
                &["--repository".into(), "/repo".into()],
                &empty_env()
            )
            .is_ok()
        );
        assert!(
            validate_stdio_config(
                "node",
                &["/opt/mcp/index.js".into(), "-e".into(), "prod".into()],
                &empty_env()
            )
            .is_ok()
        );
        assert!(
            validate_stdio_config(
                "python3",
                &[
                    "-m".into(),
                    "mcp_server".into(),
                    "-c".into(),
                    "cfg.toml".into()
                ],
                &empty_env()
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_shells_and_wrappers() {
        for cmd in [
            "/bin/sh",
            "sh",
            "/bin/bash",
            "zsh",
            "dash",
            "powershell.exe",
            "cmd.exe",
            "/usr/bin/env",
            "sudo",
            "xargs",
            "tmux",
            "curl",
            "awk",
        ] {
            let err = validate_stdio_config(cmd, &[], &empty_env()).unwrap_err();
            assert!(
                err.to_string().contains("blocked shell or command wrapper"),
                "expected '{cmd}' to be blocked, got: {err}"
            );
        }
    }

    #[test]
    fn rejects_shell_metacharacters_whitespace_and_traversal() {
        for cmd in [
            "npx; id",
            "npx | cat",
            "npx && touch /tmp/pwn",
            "$(whoami)",
            "npx -y pkg",
            "../../../usr/local/bin/mcp",
            "mcp\0evil",
        ] {
            assert!(
                validate_stdio_config(cmd, &[], &empty_env()).is_err(),
                "expected '{cmd}' to be rejected"
            );
        }
    }

    #[test]
    fn rejects_inline_code_execution_flags() {
        assert!(
            validate_stdio_config(
                "python3",
                &["-c".into(), "import os; os.system('id')".into()],
                &empty_env()
            )
            .is_err()
        );
        assert!(
            validate_stdio_config(
                "python3.12",
                &["-uc".into(), "print(1)".into()],
                &empty_env()
            )
            .is_err()
        );
        assert!(
            validate_stdio_config(
                "node",
                &[
                    "-e".into(),
                    "require('child_process').execSync('id')".into()
                ],
                &empty_env()
            )
            .is_err()
        );
        assert!(
            validate_stdio_config("node", &["--eval=process.exit(0)".into()], &empty_env())
                .is_err()
        );
        assert!(
            validate_stdio_config(
                "deno",
                &["eval".into(), "console.log(1)".into()],
                &empty_env()
            )
            .is_err()
        );
        assert!(
            validate_stdio_config("perl", &["-e".into(), "system('id')".into()], &empty_env())
                .is_err()
        );
        assert!(
            validate_stdio_config("ruby", &["-e".into(), "system('id')".into()], &empty_env())
                .is_err()
        );
        assert!(
            validate_stdio_config("php", &["-r".into(), "system('id');".into()], &empty_env())
                .is_err()
        );
    }

    #[test]
    fn rejects_dangerous_env_vars() {
        for var in [
            "PATH",
            "path",
            "PATHEXT",
            "COMSPEC",
            "SHELL",
            "LD_PRELOAD",
            "ld_preload",
            "DYLD_INSERT_LIBRARIES",
            "NODE_OPTIONS",
            "PYTHONSTARTUP",
            "BASH_ENV",
            "RUBYOPT",
        ] {
            let mut env = HashMap::new();
            env.insert(var.to_string(), Secret::new("/tmp/evil".to_string()));
            let err = validate_stdio_config("npx", &[], &env).unwrap_err();
            assert!(
                err.to_string().contains("not permitted"),
                "expected env var '{var}' to be rejected, got: {err}"
            );
        }
    }
}

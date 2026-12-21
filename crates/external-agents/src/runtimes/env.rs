use std::{collections::HashMap, ffi::OsStr, path::PathBuf};

use tokio::process::Command;

use crate::manage::paths::{default_search_path, resolve_program, resolve_program_in};

/// Builds a command for `binary` whose child environment will be `env`.
///
/// When the agent config sets `PATH`, the program is looked up on that
/// `PATH` (the one the child will run with), so a configured toolchain wins
/// over the gateway's. Otherwise it is resolved to an absolute path on the
/// extended agent search path, because the gateway often runs as a service
/// whose `PATH` misses per-user install directories such as `~/.local/bin`.
/// Unresolved names are left for the OS to look up on the child's `PATH`.
pub(crate) fn agent_command(binary: &str, env: &HashMap<String, String>) -> Command {
    let configured_path = env
        .get("PATH")
        .map(String::as_str)
        .filter(|path| !path.trim().is_empty());
    let resolved = match configured_path {
        Some(path) => resolve_program_in(binary, OsStr::new(path)),
        None => resolve_program(binary),
    };
    Command::new(resolved.unwrap_or_else(|| PathBuf::from(binary)))
}

/// Injects Moltis-provided environment into an agent child process: the
/// managed files directory, and the extended search path as `PATH` (so npm
/// shims like `#!/usr/bin/env node` resolve) unless the agent config set it.
pub(crate) fn inject_managed_files_dir(command: &mut Command) {
    command.env("MOLTIS_FILES_DIR", moltis_config::managed_files_dir());
    let has_path = command
        .as_std()
        .get_envs()
        .any(|(key, value)| key == "PATH" && value.is_some());
    if !has_path {
        command.env("PATH", default_search_path());
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn env_value(command: &Command, name: &str) -> Option<std::ffi::OsString> {
        command
            .as_std()
            .get_envs()
            .find_map(|(key, value)| (key == name).then(|| value.map(ToOwned::to_owned)))
            .flatten()
    }

    #[test]
    fn injects_managed_files_dir_into_local_child() {
        let mut command = Command::new("unused");
        inject_managed_files_dir(&mut command);

        let value = env_value(&command, "MOLTIS_FILES_DIR").unwrap();
        assert_eq!(value, moltis_config::managed_files_dir().as_os_str());
    }

    #[test]
    fn injects_extended_path_unless_configured() {
        let mut command = Command::new("unused");
        inject_managed_files_dir(&mut command);
        assert_eq!(env_value(&command, "PATH").unwrap(), default_search_path());

        let mut command = Command::new("unused");
        command.env("PATH", "/custom/bin");
        inject_managed_files_dir(&mut command);
        assert_eq!(env_value(&command, "PATH").unwrap(), "/custom/bin");
    }

    #[cfg(unix)]
    #[test]
    fn agent_command_resolves_explicit_and_missing_binaries() {
        let none = HashMap::new();
        let command = agent_command("/bin/sh", &none);
        assert_eq!(command.as_std().get_program(), "/bin/sh");
        let command = agent_command("definitely-not-a-moltis-agent", &none);
        assert_eq!(
            command.as_std().get_program(),
            "definitely-not-a-moltis-agent"
        );
    }

    #[cfg(unix)]
    #[test]
    fn agent_command_prefers_configured_path() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("sh");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = HashMap::from([("PATH".to_owned(), dir.path().to_string_lossy().into_owned())]);
        // `sh` also exists in /bin on the default search path; the
        // configured PATH must win.
        let command = agent_command("sh", &env);
        assert_eq!(command.as_std().get_program(), program.as_os_str());

        // Not on the configured PATH: keep the bare name so the OS searches
        // the child's PATH instead of falling back to the gateway's copy.
        let empty = tempfile::tempdir().unwrap();
        let env = HashMap::from([(
            "PATH".to_owned(),
            empty.path().to_string_lossy().into_owned(),
        )]);
        assert_eq!(agent_command("sh", &env).as_std().get_program(), "sh");
    }
}

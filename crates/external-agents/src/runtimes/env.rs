use std::path::PathBuf;

use tokio::process::Command;

use crate::manage::paths::{default_search_path, resolve_program};

/// Builds a command for `binary`, resolved to an absolute path on the
/// extended agent search path. The gateway often runs as a service whose
/// `PATH` misses per-user install directories such as `~/.local/bin`.
pub(crate) fn agent_command(binary: &str) -> Command {
    Command::new(resolve_program(binary).unwrap_or_else(|| PathBuf::from(binary)))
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
        let command = agent_command("/bin/sh");
        assert_eq!(command.as_std().get_program(), "/bin/sh");
        let command = agent_command("definitely-not-a-moltis-agent");
        assert_eq!(
            command.as_std().get_program(),
            "definitely-not-a-moltis-agent"
        );
    }
}

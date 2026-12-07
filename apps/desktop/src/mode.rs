//! Desktop application mode: All-in-One (local Moltis daemon + remote servers)
//! vs Remote Assistant (lightweight remote-control client for a remote daemon).

/// Which runtime mode the desktop app runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode {
    /// Includes/manages a local Moltis daemon (and local agents) in addition
    /// to connecting to remote servers.
    AllInOne,
    /// Pure remote-control client connecting to a remote Moltis server.
    /// Never installs, starts, or probes a local daemon.
    RemoteAssistant,
}

impl AppMode {
    /// Resolve the active mode from compile-time features and `MOLTIS_DESKTOP_MODE`.
    ///
    /// When built without `local-daemon` (e.g. `--no-default-features --features remote`),
    /// always returns [`Self::RemoteAssistant`].
    #[must_use]
    pub fn detect() -> Self {
        Self::resolve(
            cfg!(feature = "local-daemon"),
            std::env::var("MOLTIS_DESKTOP_MODE").ok().as_deref(),
        )
    }

    #[must_use]
    pub fn resolve(has_local_daemon: bool, env_override: Option<&str>) -> Self {
        if !has_local_daemon {
            return Self::RemoteAssistant;
        }
        match env_override
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("remote" | "remote-assistant" | "remote_assistant") => Self::RemoteAssistant,
            _ => Self::AllInOne,
        }
    }

    /// Whether local daemon discovery/management is allowed in this mode.
    #[must_use]
    pub fn allows_local_daemon(self) -> bool {
        matches!(self, Self::AllInOne)
    }

    /// Machine-readable identifier published to Luau (`app.moltis.mode`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllInOne => "local",
            Self::RemoteAssistant => "remote",
        }
    }

    /// Moonframe profile/config folder name (`~/.config/<name>`).
    #[must_use]
    pub fn app_name(self) -> &'static str {
        match self {
            Self::AllInOne => "moltis",
            Self::RemoteAssistant => "moltis-remote",
        }
    }

    /// Human-readable window title and app display name.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::AllInOne => "Moltis",
            Self::RemoteAssistant => "Moltis Remote",
        }
    }

    /// Reverse-DNS bundle identifier.
    #[must_use]
    pub fn app_id(self) -> &'static str {
        match self {
            Self::AllInOne => "org.moltis.desktop",
            Self::RemoteAssistant => "org.moltis.remote",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_compile_time_and_env_modes() {
        assert_eq!(AppMode::resolve(false, None), AppMode::RemoteAssistant);
        assert_eq!(
            AppMode::resolve(false, Some("local")),
            AppMode::RemoteAssistant
        );
        assert_eq!(AppMode::resolve(true, None), AppMode::AllInOne);
        assert_eq!(AppMode::resolve(true, Some("local")), AppMode::AllInOne);
        assert_eq!(
            AppMode::resolve(true, Some("remote")),
            AppMode::RemoteAssistant
        );
        assert_eq!(
            AppMode::resolve(true, Some("REMOTE-ASSISTANT")),
            AppMode::RemoteAssistant
        );
    }

    #[test]
    fn mode_metadata_matches_variant() {
        assert!(AppMode::AllInOne.allows_local_daemon());
        assert_eq!(AppMode::AllInOne.as_str(), "local");
        assert_eq!(AppMode::AllInOne.app_name(), "moltis");

        assert!(!AppMode::RemoteAssistant.allows_local_daemon());
        assert_eq!(AppMode::RemoteAssistant.as_str(), "remote");
        assert_eq!(AppMode::RemoteAssistant.app_name(), "moltis-remote");
    }
}

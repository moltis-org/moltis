//! Hook eligibility checks.
//!
//! Before loading a hook, validate its requirements against the current
//! system environment.

use crate::hook_metadata::HookMetadata;

/// Result of eligibility checks.
#[derive(Debug, Clone)]
pub struct EligibilityResult {
    pub eligible: bool,
    pub missing_os: bool,
    pub missing_bins: Vec<String>,
    pub missing_env: Vec<String>,
    pub missing_config: Vec<String>,
}

/// Check whether a hook's requirements are met on the current system.
pub fn check_hook_eligibility(metadata: &HookMetadata) -> EligibilityResult {
    check_hook_eligibility_for_os(metadata, std::env::consts::OS)
}

/// Check whether a hook's requirements are met for the given target OS string.
pub fn check_hook_eligibility_for_os(
    metadata: &HookMetadata,
    current_os: &str,
) -> EligibilityResult {
    let mut result = EligibilityResult {
        eligible: true,
        missing_os: false,
        missing_bins: Vec::new(),
        missing_env: Vec::new(),
        missing_config: Vec::new(),
    };

    // OS check
    if !metadata.requires.os.is_empty()
        && !metadata
            .requires
            .os
            .iter()
            .any(|os| os_matches(os, current_os))
    {
        result.missing_os = true;
        result.eligible = false;
    }

    // Binary check
    for bin in &metadata.requires.bins {
        if !bin_exists(bin) {
            result.missing_bins.push(bin.clone());
            result.eligible = false;
        }
    }

    // Environment variable check
    for var in &metadata.requires.env {
        if std::env::var(var).is_err() {
            result.missing_env.push(var.clone());
            result.eligible = false;
        }
    }

    // Config check is skipped for now (requires MoltisConfig access).
    // We leave missing_config empty; gateway wiring can add this later.

    result
}

/// Normalize OS aliases so both `"darwin"` and `"macos"` match on macOS.
fn os_matches(required: &str, current: &str) -> bool {
    normalize_os_name(required) == normalize_os_name(current)
}

fn normalize_os_name(os: &str) -> String {
    match os.trim().to_ascii_lowercase().as_str() {
        "darwin" | "macos" => "macos".to_string(),
        other => other.to_string(),
    }
}

/// Check if a binary exists on PATH (pure Rust — works on Unix and Windows).
pub fn bin_exists(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }

    let path_candidate = std::path::Path::new(trimmed);
    if path_candidate.components().count() > 1 {
        return is_executable_file(path_candidate);
    }

    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };

    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(trimmed);
        if is_executable_file(&candidate) {
            return true;
        }
        #[cfg(windows)]
        {
            let pathext =
                std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
            for ext in pathext.split(';').filter(|e| !e.is_empty()) {
                let with_ext = dir.join(format!("{trimmed}{ext}"));
                if is_executable_file(&with_ext) {
                    return true;
                }
            }
        }
    }
    false
}

fn is_executable_file(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::hook_metadata::{HookMetadata, HookRequirements},
    };

    fn minimal_metadata() -> HookMetadata {
        HookMetadata {
            name: "test".into(),
            description: String::new(),
            emoji: None,
            events: vec![],
            command: None,
            timeout: 10,
            priority: 0,
            env: Default::default(),
            requires: HookRequirements::default(),
        }
    }

    #[test]
    fn no_requirements_is_eligible() {
        let result = check_hook_eligibility(&minimal_metadata());
        assert!(result.eligible);
    }

    #[test]
    fn wrong_os_is_ineligible() {
        let mut meta = minimal_metadata();
        meta.requires.os = vec!["nonexistent-os".into()];
        let result = check_hook_eligibility(&meta);
        assert!(!result.eligible);
        assert!(result.missing_os);
    }

    #[test]
    fn current_os_is_eligible() {
        let mut meta = minimal_metadata();
        meta.requires.os = vec![std::env::consts::OS.into()];
        let result = check_hook_eligibility(&meta);
        assert!(!result.missing_os);
    }

    #[test]
    fn missing_bin_is_ineligible() {
        let mut meta = minimal_metadata();
        meta.requires.bins = vec!["nonexistent_binary_xyz_12345".into()];
        let result = check_hook_eligibility(&meta);
        assert!(!result.eligible);
        assert_eq!(result.missing_bins, vec!["nonexistent_binary_xyz_12345"]);
    }

    #[test]
    fn missing_env_is_ineligible() {
        let mut meta = minimal_metadata();
        meta.requires.env = vec!["MOLTIS_TEST_NONEXISTENT_VAR_XYZ".into()];
        let result = check_hook_eligibility(&meta);
        assert!(!result.eligible);
        assert_eq!(result.missing_env, vec!["MOLTIS_TEST_NONEXISTENT_VAR_XYZ"]);
    }

    #[test]
    fn present_env_is_eligible() {
        // PATH always exists.
        let mut meta = minimal_metadata();
        meta.requires.env = vec!["PATH".into()];
        let result = check_hook_eligibility(&meta);
        assert!(result.missing_env.is_empty());
    }

    #[test]
    fn darwin_and_macos_os_aliases_match() {
        let mut meta = minimal_metadata();
        meta.requires.os = vec!["darwin".into(), "linux".into()];

        assert!(check_hook_eligibility_for_os(&meta, "macos").eligible);
        assert!(check_hook_eligibility_for_os(&meta, "linux").eligible);
        let win = check_hook_eligibility_for_os(&meta, "windows");
        assert!(!win.eligible);
        assert!(win.missing_os);
    }

    #[test]
    fn macos_and_linux_requirement_rejects_windows() {
        let mut meta = minimal_metadata();
        meta.requires.os = vec!["macos".into(), "linux".into()];

        assert!(check_hook_eligibility_for_os(&meta, "macos").eligible);
        assert!(check_hook_eligibility_for_os(&meta, "darwin").eligible);
        assert!(check_hook_eligibility_for_os(&meta, "linux").eligible);
        let win = check_hook_eligibility_for_os(&meta, "windows");
        assert!(!win.eligible);
        assert!(win.missing_os);
    }
}

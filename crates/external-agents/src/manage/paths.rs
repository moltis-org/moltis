//! Program search path. The gateway often runs as a service whose `PATH`
//! misses per-user install directories (`~/.local/bin`, npm/bun globals,
//! version-manager shims), so agent discovery and spawning search those too.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

/// Directories under `$HOME` where coding agents commonly install binaries,
/// searched after `PATH`.
pub const USER_DIRS: [&str; 8] = [
    ".local/bin",
    ".cargo/bin",
    ".bun/bin",
    ".npm-global/bin",
    ".opencode/bin",
    ".volta/bin",
    ".local/share/mise/shims",
    ".asdf/shims",
];

#[cfg(unix)]
const SYSTEM_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];
#[cfg(not(unix))]
const SYSTEM_DIRS: [&str; 0] = [];

/// Builds a `PATH`-style string from `path`, user install directories under
/// `home`, and system package-manager directories, without duplicates.
#[must_use]
pub fn search_path(path: Option<&OsStr>, home: Option<&Path>) -> OsString {
    let mut dirs: Vec<PathBuf> = path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect();
    let extra = home
        .into_iter()
        .flat_map(|home| USER_DIRS.iter().map(move |dir| home.join(dir)))
        .chain(SYSTEM_DIRS.iter().map(PathBuf::from));
    for dir in extra {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// The search path for the current process environment.
#[must_use]
pub fn default_search_path() -> OsString {
    search_path(
        std::env::var_os("PATH").as_deref(),
        moltis_config::home_dir().as_deref(),
    )
}

/// Locates an executable named `program` in a `PATH`-style directory list.
#[must_use]
pub fn find_program(program: &str, path: &OsStr) -> Option<PathBuf> {
    if program.is_empty() || program.contains(['/', '\\']) {
        return None;
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    if program == ANTIGRAVITY_PROGRAM {
        return antigravity_ordered(&dirs)
            .into_iter()
            .find_map(|dir| executable(dir, program));
    }
    dirs.iter().find_map(|dir| executable(dir, program))
}

/// Antigravity's standalone CLI and its IDE share the `agy` name, and the IDE
/// launcher may not speak ACP.
const ANTIGRAVITY_PROGRAM: &str = "agy";

/// Orders `dirs` so standalone CLI install locations (`~/.local/bin`, then
/// Homebrew/`/usr/local/bin` on macOS) are searched before anything else,
/// such as an IDE's bundled launcher earlier on `PATH`.
fn antigravity_ordered(dirs: &[PathBuf]) -> Vec<&PathBuf> {
    let rank = |dir: &Path| -> u8 {
        if dir.ends_with(".local/bin") {
            0
        } else if cfg!(target_os = "macos")
            && (dir == Path::new("/opt/homebrew/bin") || dir == Path::new("/usr/local/bin"))
        {
            1
        } else {
            2
        }
    };
    let mut ordered: Vec<&PathBuf> = dirs.iter().collect();
    // Stable sort keeps PATH order within each rank.
    ordered.sort_by_key(|dir| rank(dir));
    ordered
}

/// Resolves `program` to an absolute path using [`default_search_path`].
/// Explicit paths (containing a separator) are returned when executable.
#[must_use]
pub fn resolve_program(program: &str) -> Option<PathBuf> {
    resolve_program_in(program, &default_search_path())
}

/// Like [`resolve_program`] with an explicit search path.
#[must_use]
pub fn resolve_program_in(program: &str, path: &OsStr) -> Option<PathBuf> {
    if program.contains(['/', '\\']) {
        let candidate = Path::new(program);
        return is_executable(candidate).then(|| candidate.to_path_buf());
    }
    find_program(program, path)
}

fn executable(dir: &Path, program: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        for ext in [".exe", ".cmd", ".bat", ""] {
            let candidate = dir.join(format!("{program}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let candidate = dir.join(program);
        is_executable(&candidate).then_some(candidate)
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn search_path_appends_user_dirs_after_path_without_duplicates() {
        let home = Path::new("/home/agent");
        let path = std::env::join_paths(["/usr/bin", "/home/agent/.local/bin"]).unwrap();
        let joined = search_path(Some(&path), Some(home));
        let dirs: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(dirs[0], PathBuf::from("/usr/bin"));
        assert_eq!(dirs[1], PathBuf::from("/home/agent/.local/bin"));
        assert_eq!(
            dirs.iter()
                .filter(|d| **d == Path::new("/home/agent/.local/bin"))
                .count(),
            1
        );
        assert!(dirs.contains(&home.join(".npm-global/bin")));
        assert!(dirs.contains(&home.join(".bun/bin")));
    }

    #[test]
    fn search_path_without_home_or_path_still_has_system_dirs() {
        let joined = search_path(None, None);
        let dirs: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(dirs.len(), SYSTEM_DIRS.len());
    }

    #[cfg(unix)]
    #[test]
    fn prefers_standalone_agy_over_ide_launcher_earlier_on_path() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let ide = tempfile::tempdir().unwrap();
        let local_bin = home.path().join(".local/bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        for dir in [ide.path(), local_bin.as_path()] {
            for name in ["agy", "muse"] {
                let exe = dir.join(name);
                std::fs::write(&exe, "#!/bin/sh\n").unwrap();
                std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        // Explicit PATH so host-installed `agy` copies cannot interfere.
        let path = std::env::join_paths([ide.path(), local_bin.as_path()]).unwrap();
        assert_eq!(find_program("agy", &path), Some(local_bin.join("agy")));
        // Other programs keep plain PATH order.
        assert_eq!(find_program("muse", &path), Some(ide.path().join("muse")));
        // Without a standalone install the IDE launcher is still found.
        std::fs::remove_file(local_bin.join("agy")).unwrap();
        assert_eq!(find_program("agy", &path), Some(ide.path().join("agy")));
    }

    #[cfg(unix)]
    #[test]
    fn finds_only_executables_in_user_dirs() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("claude-agent-acp");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let not_exe = bin.join("codex-acp");
        std::fs::write(&not_exe, "x").unwrap();
        std::fs::set_permissions(&not_exe, std::fs::Permissions::from_mode(0o644)).unwrap();

        let path = search_path(Some(OsStr::new("/nonexistent")), Some(home.path()));
        assert_eq!(find_program("claude-agent-acp", &path), Some(exe.clone()));
        assert_eq!(find_program("codex-acp", &path), None);
        assert_eq!(find_program("../claude-agent-acp", &path), None);
        assert_eq!(find_program("", &path), None);
        assert_eq!(
            resolve_program_in(exe.to_str().unwrap(), OsStr::new("")),
            Some(exe)
        );
        assert_eq!(
            resolve_program_in(not_exe.to_str().unwrap(), OsStr::new("")),
            None
        );
    }
}

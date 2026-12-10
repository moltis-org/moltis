//! Optional Linux Landlock VFS isolation for [`super::RestrictedHostSandbox`].
//!
//! When `[tools.exec.sandbox].fs_allow_paths` is non-empty on Linux (kernel 5.13+),
//! a Landlock ruleset is built in the parent process and applied to each spawned
//! child via `Command::pre_exec` using best-effort ABI compatibility:
//!
//! - System binary/library directories (`/usr`, `/bin`, `/sbin`, `/lib*`, `/nix/store`)
//!   are granted read + execute access only (never write).
//! - Minimal dynamic-linker and runtime metadata (`/etc/ld.so.cache`, `/etc/ld.so.conf*`,
//!   `/etc/alternatives`, `/etc/localtime`, `/etc/nsswitch.conf`, `/etc/resolv.conf`,
//!   `/etc/hosts`, `/etc/ssl`, `/etc/ca-certificates`) are granted read-only access
//!   (never `/etc` as a whole and never `/proc/self`, which in the parent would
//!   expose the gateway's own `/proc/<pid>` directory).
//! - Minimal device nodes (`/dev/null`, `/dev/zero`, `/dev/urandom`, `/dev/random`)
//!   are granted read + write (no execute) so redirects like `2>/dev/null` work.
//! - Each path in `fs_allow_paths` is granted full read + write + execute access.
//!
//! Everything outside the allowlist is denied by the Linux kernel VFS regardless
//! of shell obfuscation, symlinks, or indirect variable/subshell expansion.
//!
//! When `fs_allow_paths` is empty, Landlock is disabled and execution proceeds
//! normally on all kernels and operating systems. When `fs_allow_paths` is
//! non-empty, older Landlock kernel ABIs (Linux 5.13+) degrade gracefully via
//! `CompatLevel::BestEffort`, while hosts with no Landlock LSM support (or
//! non-Linux hosts) fail closed instead of silently running unrestricted.

use std::path::PathBuf;

use crate::{Result, error::Error};

/// Attach optional Landlock filesystem restrictions to `cmd` when
/// `fs_allow_paths` is non-empty.
///
/// Fails closed if `fs_allow_paths` is non-empty and Landlock LSM enforcement
/// cannot be enabled on this host.
#[cfg(target_os = "linux")]
pub(crate) fn apply_landlock_if_configured(
    cmd: &mut tokio::process::Command,
    fs_allow_paths: &[PathBuf],
) -> Result<()> {
    if fs_allow_paths.is_empty() {
        return Ok(());
    }

    match build_ruleset(fs_allow_paths) {
        Ok(Some(ruleset)) => {
            let mut ruleset_slot = Some(ruleset);
            // SAFETY: `RulesetCreated::restrict_self` performs only raw
            // `prctl(PR_SET_NO_NEW_PRIVS, 1)`, `landlock_restrict_self`, and
            // `close(fd)` syscalls without heap allocation or locks, making it
            // async-signal-safe between `fork()` and `exec()`.
            #[allow(unsafe_code)]
            unsafe {
                cmd.pre_exec(move || {
                    if let Some(rs) = ruleset_slot.take() {
                        rs.restrict_self().map_err(|_| {
                            std::io::Error::from(std::io::ErrorKind::PermissionDenied)
                        })?;
                    }
                    Ok(())
                });
            }
            Ok(())
        },
        Ok(None) => {
            tracing::error!(
                "Landlock LSM is unavailable on this kernel; refusing to run \
                 restricted-host command unrestricted while fs_allow_paths is configured"
            );
            Err(Error::message(
                "restricted-host sandbox: tools.exec.sandbox.fs_allow_paths requires Linux \
                 Landlock LSM support (kernel 5.13+), which is unavailable on this host; \
                 clear fs_allow_paths or use a container sandbox backend",
            ))
        },
        Err(error) => {
            tracing::error!(
                error = %error,
                "failed to construct Landlock ruleset; refusing to run restricted-host \
                 command unrestricted while fs_allow_paths is configured"
            );
            Err(Error::message(format!(
                "restricted-host sandbox: failed to construct Landlock ruleset for \
                 fs_allow_paths: {error}"
            )))
        },
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn apply_landlock_if_configured(
    _cmd: &mut tokio::process::Command,
    fs_allow_paths: &[PathBuf],
) -> Result<()> {
    if fs_allow_paths.is_empty() {
        return Ok(());
    }
    tracing::error!(
        "tools.exec.sandbox.fs_allow_paths requires Linux Landlock LSM, which is \
         unavailable on this OS"
    );
    Err(Error::message(
        "restricted-host sandbox: tools.exec.sandbox.fs_allow_paths requires Linux \
         Landlock LSM and is not supported on this OS; clear fs_allow_paths or use a \
         container sandbox backend",
    ))
}

#[cfg(target_os = "linux")]
pub(crate) fn is_landlock_supported() -> bool {
    use {
        landlock::{ABI, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr},
        std::sync::OnceLock,
    };

    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(AccessFs::from_all(ABI::V1))
            .and_then(Ruleset::create)
            .is_ok()
    })
}

#[cfg(target_os = "linux")]
fn build_ruleset(
    fs_allow_paths: &[PathBuf],
) -> std::result::Result<Option<landlock::RulesetCreated>, landlock::RulesetError> {
    if !is_landlock_supported() {
        return Ok(None);
    }

    use landlock::{
        ABI, Access, AccessFs, BitFlags, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset,
        RulesetAttr, RulesetCreatedAttr,
    };

    // System runtime directories needed for `sh` and standard tools to load
    // dynamic libraries and execute binaries (read + execute only, NO write).
    const SYSTEM_RO_EXEC_DIRS: &[&str] = &[
        "/usr",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/lib32",
        "/libx32",
        "/nix/store",
    ];

    // Minimal read-only runtime metadata (never `/etc` wholesale and never
    // `/proc/self`, which in the parent resolves to the gateway's own PID).
    const SYSTEM_RO_PATHS: &[&str] = &[
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/ld.so.conf.d",
        "/etc/alternatives",
        "/etc/localtime",
        "/etc/nsswitch.conf",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/ssl",
        "/etc/ca-certificates",
    ];

    // Minimal character devices needed for shell redirections (`2>/dev/null`, etc.).
    const SYSTEM_RW_DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/urandom", "/dev/random"];

    let abi = ABI::V5;
    let all_access = AccessFs::from_all(abi);
    let read_exec_dir = AccessFs::from_read(abi);
    let read_only_file = BitFlags::from(AccessFs::ReadFile);
    let read_exec_file = read_exec_dir & AccessFs::from_file(abi);
    let rw_device = AccessFs::ReadFile | AccessFs::WriteFile;
    let full_file = all_access & AccessFs::from_file(abi);

    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(all_access)?
        .create()?;

    fn add_path(
        ruleset: &mut landlock::RulesetCreated,
        path: &std::path::Path,
        dir_rights: BitFlags<AccessFs>,
        file_rights: BitFlags<AccessFs>,
    ) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        let rights = if meta.is_dir() {
            dir_rights
        } else {
            file_rights
        };
        if rights.is_empty() {
            return;
        }
        match PathFd::new(path) {
            Ok(fd) => {
                if let Err(err) = ruleset.add_rule(PathBeneath::new(fd, rights)) {
                    tracing::debug!(
                        path = %path.display(),
                        error = %err,
                        "skipping Landlock rule for path"
                    );
                }
            },
            Err(err) => {
                tracing::debug!(
                    path = %path.display(),
                    error = %err,
                    "skipping Landlock PathFd for path"
                );
            },
        }
    }

    for path in SYSTEM_RO_EXEC_DIRS {
        add_path(
            &mut ruleset,
            std::path::Path::new(path),
            read_exec_dir,
            read_exec_file,
        );
    }
    for path in SYSTEM_RO_PATHS {
        add_path(
            &mut ruleset,
            std::path::Path::new(path),
            AccessFs::ReadFile | AccessFs::ReadDir,
            read_only_file,
        );
    }
    for path in SYSTEM_RW_DEVICES {
        add_path(
            &mut ruleset,
            std::path::Path::new(path),
            rw_device,
            rw_device,
        );
    }
    for path in fs_allow_paths {
        add_path(&mut ruleset, path, all_access, full_file);
    }

    Ok(Some(ruleset))
}

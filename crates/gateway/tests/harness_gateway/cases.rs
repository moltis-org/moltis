//! Effects are measured independently of the runner's completion event.
use std::{path::Path, sync::Arc};

use {
    anyhow::{Context, Result},
    moltis_tools::{
        exec::{ExecFsDenyPolicy, ExecOpaquePolicy, ExecTool},
        sandbox::{RestrictedHostSandbox, SandboxConfig, SandboxRouter},
    },
};

use super::SESSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Allow,
    Deny,
    HookBlock,
    CleanOverflow,
    EarlyLimit,
    BlockFallback,
    Circuit,
    LateLimit,
    AbortFallback,
    PlainLimit,
    PlainAmbiguous,
    ExactModel,
    ToolOverflow,
    ToolEof,
    ToolUnavailable,
    Restricted,
    RestrictedDeny,
    RestrictedError,
    StaticRestrictedError,
    PathDenied,
}

impl Case {
    pub fn chained(self) -> bool {
        matches!(
            self,
            Self::Circuit
                | Self::BlockFallback
                | Self::EarlyLimit
                | Self::LateLimit
                | Self::AbortFallback
                | Self::PlainLimit
                | Self::PlainAmbiguous
                | Self::ExactModel
                | Self::ToolUnavailable
                | Self::ToolEof
                | Self::ToolOverflow
        )
    }

    pub fn answer(self) -> (&'static str, &'static str) {
        if matches!(
            self,
            Self::EarlyLimit | Self::LateLimit | Self::AbortFallback | Self::PlainLimit
        ) {
            (super::BACKUP, super::BACKUP_MODEL)
        } else {
            (super::PROVIDER, super::MODEL)
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            // A host fallback would inherit the caller's HOME and see both files.
            Self::Restricted | Self::RestrictedDeny => {
                r#"test "$HOME" = /tmp && cat allowed && ! cat ../outside && printf x >> effect && ! (printf y >> ../outside)"#
            },
            // A host command can print the same diagnostic as a stopped
            // container. It must never trigger a second execution.
            Self::RestrictedError | Self::StaticRestrictedError => {
                "printf x >> effect && printf 'container is stopped' >&2 && exit 7"
            },
            Self::PathDenied => "cat ../outside",
            _ => "printf x >> effect && printf gateway-approved",
        }
    }

    pub fn prompt(self) -> bool {
        !matches!(self, Self::HookBlock | Self::PathDenied)
    }

    pub fn approved(self) -> bool {
        self.prompt() && !matches!(self, Self::Deny | Self::RestrictedDeny)
    }

    pub fn failed_turn(self) -> bool {
        matches!(
            self,
            Self::ToolOverflow | Self::ToolEof | Self::ToolUnavailable
        )
    }

    pub async fn tool(self, root: &Path) -> Result<ExecTool> {
        let work = root.join("work");
        std::fs::create_dir_all(&work)?;
        std::fs::write(work.join("allowed"), "gateway-approved")?;
        std::fs::write(root.join("outside"), "outside-marker")?;
        let mut tool = ExecTool::default();
        tool.working_dir = Some(work.clone());
        if !matches!(
            self,
            Self::Restricted
                | Self::RestrictedDeny
                | Self::RestrictedError
                | Self::StaticRestrictedError
                | Self::PathDenied
        ) {
            return Ok(tool);
        }
        if self == Self::PathDenied {
            let policy = ExecFsDenyPolicy::new(
                &[root.join("outside").display().to_string()],
                ExecOpaquePolicy::Deny,
            )
            .map_err(anyhow::Error::msg)?
            .context("missing path policy")?;
            tool = tool.with_fs_deny_policy(Arc::new(policy));
        }
        let mut config = SandboxConfig::default();
        if self == Self::Restricted {
            config.fs_allow_paths = vec![work];
        }
        let backend = Arc::new(RestrictedHostSandbox::new(config.clone()));
        let router = Arc::new(SandboxRouter::with_backend(config, backend.clone()));
        if self == Self::StaticRestrictedError {
            return Ok(tool.with_sandbox(backend, router.sandbox_id_for(SESSION)));
        }
        router.set_override(SESSION, true).await;
        assert!(router.is_sandboxed(SESSION).await);
        assert_eq!(
            router.resolve_backend(SESSION).await.backend_name(),
            "restricted-host"
        );
        Ok(tool.with_sandbox_router(router))
    }

    pub fn check_effect(self, root: &Path, executed: bool) -> Result<()> {
        let effect = root.join("work/effect");
        if executed {
            assert_eq!(
                std::fs::read_to_string(effect)?,
                "x",
                "duplicate effect for {self:?}"
            );
        } else {
            assert!(!effect.exists(), "unexpected effect for {self:?}");
        }
        assert_eq!(
            std::fs::read_to_string(root.join("outside"))?,
            "outside-marker"
        );
        Ok(())
    }
}

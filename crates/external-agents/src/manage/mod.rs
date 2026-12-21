//! Host-side management of external coding agents: discovery on an extended
//! search path, pinned installation, passive credential detection, and
//! headless sign-in so remote clients (the iOS app) can set agents up.

pub mod catalog;
pub mod credentials;
pub mod error;
pub mod install;
pub mod lines;
pub mod login;
pub mod manager;
pub mod output;
pub mod paths;
pub mod types;

pub use {
    catalog::AgentId,
    credentials::SavedEnv,
    error::{ManageError, ManageResult},
    manager::{AgentHost, AgentManager},
    types::{AuthMethodKind, AuthOption, AuthState, InstallPhase, InstallStatus, ManagedAgent},
};

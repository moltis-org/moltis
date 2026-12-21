//! Typed errors for host-side agent installation and sign-in.

use std::io;

use thiserror::Error;

/// Failures when installing or signing in an external coding agent.
#[derive(Debug, Error)]
pub enum ManageError {
    #[error("another install is already running for this agent")]
    AlreadyInstalling,
    #[error("{0} cannot be installed automatically on this host")]
    CannotInstall(&'static str),
    #[error("could not create the agent credentials directory: {0}")]
    CreateEnvDir(#[source] io::Error),
    #[error("installation failed: {0}")]
    InstallFailed(String),
    #[error("installation timed out after {0} seconds")]
    InstallTimedOut(u64),
    #[error("invalid API key format")]
    InvalidApiKey,
    #[error("invalid authorization code")]
    InvalidCode,
    #[error("no sign-in is in progress for this agent")]
    NoActiveAuth,
    #[error("the sign-in is not waiting for a code")]
    CodeNotExpected,
    #[error("sign-in process does not accept text input")]
    NoStdin,
    #[error("could not send code to sign-in process: {0}")]
    SendInput(#[source] io::Error),
    #[error("could not start `{program}`: {source}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("too many agent installs are running, try again shortly")]
    TooManyInstalls,
    #[error("unknown external agent id")]
    UnknownAgent,
    #[error("unsupported sign-in method for this agent")]
    UnsupportedMethod,
    #[error("background task failed: {0}")]
    Task(String),
    #[error("could not write the agent credential file: {0}")]
    WriteEnvFile(#[source] io::Error),
}

pub type ManageResult<T> = Result<T, ManageError>;

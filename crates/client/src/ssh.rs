//! Reach a remote daemon through an SSH port forward.
//!
//! This runs the system `ssh` rather than an SSH crate on purpose: it honours
//! the user's `~/.ssh/config`, agent, hardware keys and known-hosts. Every
//! connection requires a trusted host key. `BatchMode` prevents prompts with no
//! terminal to prompt on. The daemon keeps listening on its loopback address
//! only; the tunnel lands there, and the client still presents its API key.

use std::{path::PathBuf, process::Stdio, time::Duration};

use {
    serde::{Deserialize, Serialize},
    tokio::{io::AsyncReadExt, process::Child},
};

#[cfg(feature = "metrics")]
use moltis_metrics::{client as metric, counter};

use crate::{
    auth::AuthClient,
    endpoint::Endpoint,
    error::{Error, Result},
    tls::TlsTrust,
};

/// How long to wait for the forward to start accepting connections.
const OPEN_TIMEOUT: Duration = Duration::from_secs(20);

/// A remote daemon reached over SSH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshTarget {
    /// `host`, `user@host` or an alias from `~/.ssh/config`.
    pub destination: String,
    /// Port the daemon listens on, on the remote machine's loopback.
    pub remote_port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<PathBuf>,
    /// Whether the remote daemon serves TLS (the default).
    #[serde(default = "default_true")]
    pub tls: bool,
}

fn default_true() -> bool {
    true
}

impl SshTarget {
    /// Reject invalid options before spawning ssh or recording a profile.
    pub fn validate(&self) -> Result<()> {
        let destination = self.destination.trim();
        // A leading dash would be parsed by ssh as an option.
        if destination.is_empty()
            || destination.starts_with('-')
            || destination
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(Error::InvalidUrl(format!(
                "invalid SSH destination {:?}",
                self.destination
            )));
        }
        if self.remote_port == 0 || self.ssh_port == Some(0) {
            return Err(Error::InvalidUrl(
                "SSH and remote ports must not be 0".into(),
            ));
        }
        Ok(())
    }

    /// Arguments for `ssh` forwarding `local_port` to the daemon.
    fn args(&self, local_port: u16) -> Vec<String> {
        let mut args: Vec<String> = [
            "-N",
            "-T",
            "-o",
            "BatchMode=yes",
            // Recheck trust even if an alias permits new/changed keys or has
            // an existing multiplexed session. Never edit the user's hosts.
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "CheckHostIP=no",
            "-o",
            "VerifyHostKeyDNS=no",
            "-o",
            "ControlPath=none",
            "-o",
            "ControlMaster=no",
            "-o",
            "ForkAfterAuthentication=no",
            "-o",
            "ExitOnForwardFailure=yes",
            // Confirm this child authenticated and set up its listener. A
            // connect probe alone could race another process binding the port.
            "-o",
            "PermitLocalCommand=yes",
            "-o",
            "LocalCommand=echo moltis-ready",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "-L",
        ]
        .map(String::from)
        .into();
        args.push(format!(
            "127.0.0.1:{local_port}:127.0.0.1:{}",
            self.remote_port
        ));
        if let Some(port) = self.ssh_port {
            args.extend(["-p".into(), port.to_string()]);
        }
        if let Some(identity) = &self.identity_file {
            args.extend(["-i".into(), identity.display().to_string()]);
        }
        args.extend(["--".into(), self.destination.trim().into()]);
        args
    }
}

/// A running forward. Dropping it stops `ssh`.
#[derive(Debug)]
pub struct SshTunnel {
    child: Child,
    local_port: u16,
    tls: bool,
}

impl SshTunnel {
    /// Verify a provisioned private service before handing its key to Desktop.
    /// A loopback-only setup page or auth-disabled daemon may allow anonymous
    /// requests, which is not evidence that the supplied key was accepted.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn verify_gateway(target: &SshTarget, key: &secrecy::SecretString) -> Result<()> {
        #[cfg(feature = "metrics")]
        counter!(metric::SSH_VERIFY_ATTEMPTS_TOTAL).increment(1);
        let result = Self::verify_gateway_inner(target, key).await;
        #[cfg(feature = "metrics")]
        if result.is_err() {
            counter!(metric::SSH_VERIFY_ERRORS_TOTAL).increment(1);
        }
        result
    }

    async fn verify_gateway_inner(target: &SshTarget, key: &secrecy::SecretString) -> Result<()> {
        let mut tunnel = Self::open(target).await?;
        let auth = AuthClient::new(tunnel.endpoint(TlsTrust::System)?)?;
        let initial = auth.status(None).await?;
        if !initial.setup_complete
            || initial.setup_required
            || initial.auth_disabled
            || initial.authenticated
        {
            return Err(Error::Unauthorized(
                "Finish gateway setup and enable authentication before connecting.".into(),
            ));
        }
        if !tunnel.is_alive() {
            return Err(Error::Disconnected);
        }
        // A remote error body may echo request data. Do not send it to the UI.
        let verified = auth
            .status(Some(key))
            .await
            .map_err(|_| Error::Connect("Could not verify the Moltis API key over SSH.".into()))?;
        tunnel.close().await;
        if !verified.authenticated
            || !verified.setup_complete
            || verified.setup_required
            || verified.auth_disabled
        {
            return Err(Error::Unauthorized(
                "The gateway did not accept this API key.".into(),
            ));
        }
        Ok(())
    }

    /// Start `ssh` and wait until the forwarded port accepts connections.
    pub async fn open(target: &SshTarget) -> Result<Self> {
        Self::open_with_program(target, "ssh").await
    }

    async fn open_with_program(target: &SshTarget, program: &str) -> Result<Self> {
        target.validate()?;
        let local_port = free_local_port()?;
        let mut child = tokio::process::Command::new(program)
            .args(target.args(local_port))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| Error::Connect(format!("could not run {program}: {e}")))?;

        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Connect("missing ssh stdout".into()))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::Connect("missing ssh stderr".into()))?;
        // Keep draining diagnostics for the lifetime of the forward.
        let diagnostics = tokio::spawn(async move {
            let mut message = Vec::new();
            let _ = (&mut stderr).take(8192).read_to_end(&mut message).await;
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
            message
        });
        tokio::time::timeout(OPEN_TIMEOUT, async {
            const READY: &[u8] = b"moltis-ready\n";
            let mut signal = [0; READY.len()];
            if stdout.read_exact(&mut signal).await.is_err() || signal != READY {
                let _ = child.kill().await;
                let message = diagnostics.await.unwrap_or_default();
                return Err(Error::Connect(format!(
                    "ssh to {} failed: {}",
                    target.destination,
                    String::from_utf8_lossy(&message).trim()
                )));
            }
            Ok(Self {
                child,
                local_port,
                tls: target.tls,
            })
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    #[must_use]
    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    /// Endpoint of the forwarded daemon. The certificate is the remote one,
    /// issued for `localhost`, so `tls` is usually a pinned fingerprint.
    pub fn endpoint(&self, tls: TlsTrust) -> Result<Endpoint> {
        let origin = if self.tls {
            "https://localhost"
        } else {
            "http://127.0.0.1"
        };
        Endpoint::parse(&format!("{origin}:{}", self.local_port), tls)
    }

    /// Whether `ssh` is still running.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Stop `ssh` and wait for it to exit.
    pub async fn close(mut self) {
        let _ = self.child.kill().await;
    }
}

fn free_local_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use crate::{
        error::Error,
        ssh::{SshTarget, SshTunnel},
    };

    fn target(destination: &str) -> SshTarget {
        SshTarget {
            destination: destination.into(),
            remote_port: 18789,
            ssh_port: None,
            identity_file: None,
            tls: true,
        }
    }

    #[test]
    fn builds_forward_args() {
        let mut t = target("me@studio");
        t.ssh_port = Some(2222);
        t.identity_file = Some("/k/id".into());
        let args = t.args(5000);
        assert!(args.contains(&"BatchMode=yes".to_string()));
        assert!(args.contains(&"StrictHostKeyChecking=yes".to_string()));
        assert!(args.contains(&"ControlPath=none".to_string()));
        assert!(args.contains(&"UpdateHostKeys=no".to_string()));
        assert!(args.contains(&"127.0.0.1:5000:127.0.0.1:18789".to_string()));
        assert_eq!(&args[args.len() - 2..], ["--", "me@studio"]);
        let p = args.iter().position(|a| a == "-p").unwrap();
        assert_eq!(args[p + 1], "2222");
    }

    #[test]
    fn rejects_option_injection() {
        assert!(target("-oProxyCommand=evil").validate().is_err());
        assert!(target("host name").validate().is_err());
        assert!(target("").validate().is_err());
        assert!(
            SshTarget {
                remote_port: 0,
                ..target("h")
            }
            .validate()
            .is_err()
        );
        assert!(target("studio").validate().is_ok());
    }

    #[tokio::test]
    async fn verification_rejects_invalid_target_without_exposing_key() {
        let key = secrecy::SecretString::new("private-test-marker".into());
        let error = SshTunnel::verify_gateway(&target(""), &key)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidUrl(_)));
        assert!(!error.to_string().contains("private-test-marker"));
    }

    #[tokio::test]
    async fn failing_ssh_reports_error() {
        let error = SshTunnel::open_with_program(&target("studio"), "false")
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Connect(_)), "{error:?}");
    }

    #[tokio::test]
    async fn missing_program_reports_error() {
        let error = SshTunnel::open_with_program(&target("studio"), "/nonexistent/ssh")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("could not run"));
    }

    #[test]
    fn serde_defaults_tls() {
        let t: SshTarget = serde_json::from_str(r#"{"destination":"h","remote_port":1}"#).unwrap();
        assert!(t.tls);
    }
}

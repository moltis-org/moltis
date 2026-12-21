//! Session-scoped access to the local, signed Virtualization.framework helper.
mod preflight;
mod tool;

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use {
    anyhow::{Context, Result, bail, ensure},
    moltis_protocol::{ErrorShape, error_codes},
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    sha2::{Digest, Sha256},
    tokio::{io::AsyncWriteExt, process::Command, time},
    uuid::Uuid,
};

use crate::methods::{MethodContext, MethodRegistry, MethodResult};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum Action {
    Status,
    Install,
    CancelInstall,
    Boot,
    Shutdown,
    Poweroff,
    TakeControl,
    ReturnControl,
    Observe,
    Preview,
    HumanInput,
    AgentInput,
    AgentTool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Params {
    expected_session: String,
    generation: Option<Uuid>,
    input: Option<Input>,
}

impl Params {
    // The selected key is the only routing authority. A delayed request for
    // the previously displayed session must never follow a sessions.switch.
    fn for_session(raw: Value, selected: &str) -> Result<Self, ErrorShape> {
        let params: Self = serde_json::from_value(raw)
            .map_err(|err| ErrorShape::new(error_codes::INVALID_REQUEST, err.to_string()))?;
        if params.expected_session != selected {
            return Err(ErrorShape::new(
                error_codes::FORBIDDEN,
                "Guest session changed. Refresh the selected session before continuing.",
            ));
        }
        Ok(params)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Input {
    Hello,
    Screenshot,
    Click {
        x: f64,
        y: f64,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
    },
}

#[derive(Serialize)]
struct Request<'a> {
    session: &'a str,
    action: Action,
    generation: Option<Uuid>,
    input: Option<&'a Input>,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<tool::Binding>,
}

pub(crate) fn register(reg: &mut MethodRegistry) {
    // Administrative scopes are required for guest lifecycle and input. The
    // dispatcher defaults unlisted methods to operator.admin.
    reg.register("guest.send", Box::new(|ctx| Box::pin(tool::send(ctx))));
    for (method, action) in [
        ("guest.status", Action::Status),
        ("guest.install", Action::Install),
        ("guest.cancelInstall", Action::CancelInstall),
        ("guest.boot", Action::Boot),
        ("guest.shutdown", Action::Shutdown),
        ("guest.poweroff", Action::Poweroff),
        ("guest.takeControl", Action::TakeControl),
        ("guest.returnControl", Action::ReturnControl),
        ("guest.observe", Action::Observe),
        ("guest.preview", Action::Preview),
        ("guest.humanInput", Action::HumanInput),
        ("guest.agentInput", Action::AgentInput),
    ] {
        reg.register(method, Box::new(move |ctx| Box::pin(dispatch(ctx, action))));
    }
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.selected_session", skip_all)
)]
async fn selected_session(
    state: &crate::state::GatewayState,
    connection: &str,
) -> Result<String, ErrorShape> {
    // HTTP RPC uses a shared synthetic connection. Only a live WebSocket
    // connection has its own selected session and can acquire guest control.
    let registry = state.client_registry.read().await;
    let Some(client) = registry.clients.get(connection) else {
        return Err(ErrorShape::new(
            error_codes::FORBIDDEN,
            "Guest control requires a live WebSocket connection",
        ));
    };
    if client.role() != moltis_protocol::roles::OPERATOR
        || !client.has_scope(moltis_protocol::scopes::ADMIN)
        || client.sender.is_closed()
    {
        return Err(ErrorShape::new(
            error_codes::FORBIDDEN,
            "Active administrator connection required",
        ));
    }
    registry
        .active_sessions
        .get(connection)
        .filter(|key| !key.trim().is_empty() && !key.contains('\0'))
        .cloned()
        .ok_or_else(|| {
            ErrorShape::new(
                error_codes::INVALID_REQUEST,
                "Select a session with sessions.switch first",
            )
        })
}

fn helper_path() -> Result<PathBuf, ErrorShape> {
    std::env::current_exe()
        .map(|path| path.with_file_name("moltis-virtual-mac"))
        .map_err(|err| ErrorShape::new(error_codes::UNAVAILABLE, err.to_string()))
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.dispatch", skip_all)
)]
async fn dispatch(ctx: MethodContext, action: Action) -> MethodResult {
    let session = selected_session(&ctx.state, &ctx.client_conn_id).await?;
    let params = Params::for_session(ctx.params, &session)?;
    if matches!(action, Action::Preview) && (params.input.is_some() || params.generation.is_none())
    {
        return Err(ErrorShape::new(
            error_codes::INVALID_REQUEST,
            "Preview requires only the current generation and expectedSession",
        ));
    }
    let helper = helper_path()?;
    let data = absolute_data(&moltis_config::data_dir())?;
    let reply = control(&helper, &data, &session, action, params)
        .await
        .map_err(|err| ErrorShape::new(error_codes::UNAVAILABLE, format!("{err:#}")))?;
    if matches!(action, Action::Observe | Action::Preview)
        && selected_session(&ctx.state, &ctx.client_conn_id).await? != session
    {
        return Err(ErrorShape::new(
            error_codes::FORBIDDEN,
            "Guest selection changed",
        ));
    }
    Ok(reply)
}

// The helper changes directory to address its Unix socket. Resolve relative
// CLI paths in the daemon first, including roots that do not exist yet.
fn absolute_data(data: &Path) -> Result<PathBuf, ErrorShape> {
    std::path::absolute(data)
        .map_err(|err| ErrorShape::new(error_codes::UNAVAILABLE, err.to_string()))
}

fn guest_dir(data: &Path, session: &str) -> PathBuf {
    data.join("virtual-mac")
        .join(format!("{:x}", Sha256::digest(session.as_bytes())))
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.stopped_status", skip_all)
)]
async fn stopped_status(
    helper: &Path,
    data: &Path,
    dir: &Path,
    session: &str,
) -> Result<preflight::Preflight> {
    verify_helper(helper).await?;
    let mut command = Command::new(helper);
    configure_profile(command.arg("preflight"), data, dir, session);
    let output =
        time::timeout(Duration::from_secs(15), command.kill_on_drop(true).output()).await??;
    ensure!(output.status.success(), "Virtual Mac preflight failed");
    preflight::Preflight::decode(&output.stdout)
}

// A terminated helper can leave its socket behind. The supervisor owns an
// exclusive flock for its lifetime, including during startup. A successful
// shared probe means no supervisor currently owns this directory.
#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.supervisor_absent", skip_all)
)]
async fn supervisor_absent(dir: &Path) -> Result<bool> {
    let lock = match tokio::fs::File::open(dir.join("supervisor.lock")).await {
        Ok(file) => file.into_std().await,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(!tokio::fs::try_exists(dir.join("supervisor.sock")).await?);
        },
        Err(err) => return Err(err.into()),
    };
    match lock.try_lock_shared() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(err)) => Err(err.into()),
    }
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.control", skip_all)
)]
async fn control(
    helper: &Path,
    data: &Path,
    session: &str,
    action: Action,
    params: Params,
) -> Result<Value> {
    let dir = guest_dir(data, session);
    let socket = dir.join("supervisor.sock");
    let status = Request {
        session,
        action: Action::Status,
        binding: None,
        generation: None,
        input: None,
    };
    if matches!(action, Action::Status) && supervisor_absent(&dir).await? {
        let probe = stopped_status(helper, data, &dir, session).await;
        // A concurrent launch may have taken ownership during IPSW validation.
        // In that case only the running supervisor can report current state.
        if supervisor_absent(&dir).await? {
            return Ok(match probe {
                Ok(status) => serde_json::to_value(status)?,
                Err(_) => json!({
                    "phase":"stopped",
                    "installed":tokio::fs::try_exists(dir.join("guest")).await?,
                    "restoreReady":false,
                    "waitReason":"helperUnavailable",
                    "requestError":"The signed virtual Mac helper could not verify installation prerequisites."
                }),
            });
        }
    }
    verify_helper(helper).await?;
    if matches!(action, Action::Install | Action::Boot)
        && (!tokio::fs::try_exists(&socket).await? || rpc(helper, &dir, &status).await.is_err())
    {
        start(helper, data, &dir, &status).await?;
    }
    rpc(helper, &dir, &Request {
        session,
        action,
        generation: params.generation,
        input: params.input.as_ref(),
        binding: None,
    })
    .await
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.verify_helper", skip_all)
)]
async fn verify_helper(helper: &Path) -> Result<()> {
    let verified = Command::new("/usr/bin/codesign")
        .args([
            "--verify",
            "--strict",
            r#"-R=entitlement["com.apple.security.virtualization"] exists"#,
        ])
        .arg(helper)
        .output()
        .await?;
    ensure!(
        verified.status.success(),
        "Bundled virtual Mac helper is unavailable or incorrectly signed"
    );
    Ok(())
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.start", skip_all)
)]
async fn start(helper: &Path, data: &Path, dir: &Path, status: &Request<'_>) -> Result<()> {
    tokio::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .await?;
    let mut command = Command::new(helper);
    configure_profile(command.arg("serve"), data, dir, status.session);
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("start virtual Mac supervisor")?;
    // Dropping the RPC connection leaves the supervisor alive. A competing
    // start can lose the directory lock while the winning owner is starting.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    for _ in 0..40 {
        if tokio::fs::try_exists(dir.join("supervisor.sock")).await?
            && rpc(helper, dir, status).await.is_ok()
        {
            return Ok(());
        }
        time::sleep(Duration::from_millis(50)).await;
    }
    bail!("Virtual Mac supervisor did not become ready")
}

#[cfg_attr(feature = "tracing", tracing::instrument(name = "guest.rpc", skip_all))]
async fn rpc(helper: &Path, dir: &Path, request: &Request<'_>) -> Result<Value> {
    let bytes = serde_json::to_vec(request)?;
    ensure!(bytes.len() <= 65536, "Guest request exceeds 64 KiB");
    let mut child = Command::new(helper)
        .arg("rpc")
        .arg(dir)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().context("open supervisor client stdin")?;
    stdin.write_all(&bytes).await?;
    drop(stdin);
    let output = time::timeout(Duration::from_secs(20), child.wait_with_output()).await??;
    // Admission refusals and guest errors are structured replies. Preserve the
    // wait reason so the client can distinguish a busy host from a failed boot.
    if !output.stdout.is_empty() {
        return Ok(serde_json::from_slice(&output.stdout)?);
    }
    bail!(
        "Virtual Mac supervisor unavailable: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

// The gateway selects all paths, the lease store and the resource profile.
fn configure_profile(command: &mut Command, data: &Path, dir: &Path, session: &str) {
    command
        .arg(dir)
        .args(["4", "8192", "64"])
        .arg(data.join("virtual-mac").join("restore.ipsw"))
        .env_clear()
        .env("MOLTIS_GUEST_SESSION", session)
        .env("MOLTIS_GUEST_DATA_DIR", data)
        .stdin(Stdio::null());
}

#[cfg(test)]
mod tests {
    use {
        crate::methods::services::guest::{Action, Params, control, guest_dir, supervisor_absent},
        std::path::Path,
    };

    #[test]
    fn relative_data_dir_resolves_before_helper_chdir() -> Result<(), moltis_protocol::ErrorShape> {
        use crate::methods::services::guest::{absolute_data, configure_profile};

        let data = absolute_data(Path::new("./missing guest root"))?;
        assert!(data.is_absolute());
        let dir = guest_dir(&data, "selected");
        let mut cmd = tokio::process::Command::new("/helper");
        configure_profile(cmd.arg("serve"), &data, &dir, "selected");
        let args: Vec<_> = cmd.as_std().get_args().collect();
        assert_eq!(Path::new(args[1]), dir);
        assert!(dir.is_absolute());
        assert_eq!(Path::new(args[5]), data.join("virtual-mac/restore.ipsw"));
        assert!(cmd.as_std().get_envs().any(|(name, value)| {
            name == "MOLTIS_GUEST_DATA_DIR" && value == Some(data.as_os_str())
        }));
        Ok(())
    }

    #[tokio::test]
    async fn guest_rpc_rejects_shared_http_session_and_non_admin() {
        use crate::{
            auth::{AuthMode, ResolvedAuth},
            methods::{MethodContext, MethodRegistry},
            services::GatewayServices,
            state::GatewayState,
        };

        let state = GatewayState::new(
            ResolvedAuth {
                mode: AuthMode::Token,
                token: None,
                password: None,
            },
            GatewayServices::noop(),
        );
        let registry = MethodRegistry::new();
        state
            .client_registry
            .write()
            .await
            .active_sessions
            .insert("http-rpc".into(), "other-session".into());
        for (method, scope, expected) in [
            ("guest.preview", "operator.admin", "FORBIDDEN"),
            ("guest.preview", "operator.read", "UNAUTHORIZED"),
            ("guest.boot", "operator.admin", "FORBIDDEN"),
            ("guest.boot", "operator.write", "UNAUTHORIZED"),
            ("guest.send", "operator.admin", "FORBIDDEN"),
            ("guest.send", "operator.write", "UNAUTHORIZED"),
            ("guest.send", "operator.read", "UNAUTHORIZED"),
        ] {
            let response = registry
                .dispatch(MethodContext {
                    request_id: "test".into(),
                    method: method.into(),
                    params: serde_json::Value::Null,
                    client_conn_id: "http-rpc".into(),
                    client_role: "operator".into(),
                    client_scopes: vec![scope.into()],
                    state: state.clone(),
                    channel: None,
                })
                .await;
            assert_eq!(
                response.error.as_ref().map(|e| e.code.as_str()),
                Some(expected)
            );
        }
    }

    #[tokio::test]
    async fn stale_socket_reports_installed_guest_without_starting_a_helper() -> anyhow::Result<()>
    {
        use std::{fs::File, os::unix::net::UnixListener};

        // Keep the socket path within Darwin's sun_path.
        let data = tempfile::tempdir_in("/tmp")?;
        let dir = guest_dir(data.path(), "session");
        std::fs::create_dir_all(dir.join("guest"))?;
        let owner = File::create(dir.join("supervisor.lock"))?;
        owner.try_lock()?;
        assert!(!supervisor_absent(&dir).await?);
        let path = data.path().join("sock");
        let listener = UnixListener::bind(&path)?;
        std::fs::rename(path, dir.join("supervisor.sock"))?;
        assert!(!supervisor_absent(&dir).await?);
        drop(listener);
        drop(owner);

        let status = control(
            &data.path().join("missing-helper"),
            data.path(),
            "session",
            Action::Status,
            Params {
                expected_session: "session".into(),
                generation: None,
                input: None,
            },
        )
        .await?;
        assert_eq!(status["phase"], "stopped");
        assert_eq!(status["installed"], true);
        assert_eq!(status["restoreReady"], false);
        assert_eq!(status["waitReason"], "helperUnavailable");
        assert_eq!(
            status["requestError"],
            "The signed virtual Mac helper could not verify installation prerequisites."
        );
        assert!(status.get("diskReadiness").is_none());
        Ok(())
    }

    #[tokio::test]
    async fn signed_preflight_reports_both_profiles_without_supervisor() -> anyhow::Result<()> {
        use {anyhow::ensure, tokio::process::Command};

        let data = tempfile::tempdir()?;
        let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/virtual-mac");
        let build = Command::new("swift")
            .current_dir(&package)
            .args([
                "build",
                "-c",
                "release",
                "--arch",
                "arm64",
                "--jobs",
                "1",
                "--product",
                "moltis-virtual-mac",
            ])
            .status()
            .await?;
        ensure!(build.success(), "build preflight helper");
        // Only sign a disposable copy, leaving any packaged binary untouched.
        let helper = data.path().join("moltis-virtual-mac");
        tokio::fs::copy(package.join(".build/release/moltis-virtual-mac"), &helper).await?;
        let signed = Command::new("/usr/bin/codesign")
            .args([
                "--force",
                "--sign",
                "-",
                "--options",
                "runtime",
                "--entitlements",
            ])
            .arg(package.join("helper.entitlements"))
            .arg(&helper)
            .status()
            .await?;
        ensure!(signed.success(), "sign preflight helper");
        let dir = guest_dir(data.path(), "selected");
        let status = async || {
            control(&helper, data.path(), "selected", Action::Status, Params {
                expected_session: "selected".into(),
                generation: None,
                input: None,
            })
            .await
        };
        let install = status().await?;
        assert_eq!(install["installed"], false);
        assert_eq!(install["restoreReady"], false);
        assert_eq!(install["diskReadiness"]["guestBytes"], 32_u64 << 30);
        assert!(install.get("supervisorID").is_none());
        assert!(!dir.exists());
        tokio::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir.join("guest"))
            .await?;
        let boot = status().await?;
        assert_eq!(boot["installed"], true);
        assert_eq!(boot["diskReadiness"]["requiredBytes"], 4_u64 << 30);
        assert!(boot.get("supervisorID").is_none());
        assert!(!dir.join("supervisor.lock").exists());
        assert!(!dir.join("supervisor.sock").exists());

        // A live preflight can refuse an unsafe storage target. Keep this
        // distinct from a missing or incompatible helper.
        tokio::fs::rename(dir.join("guest"), dir.join("original")).await?;
        tokio::fs::symlink(dir.join("original"), dir.join("guest")).await?;
        let unavailable = status().await?;
        assert_eq!(unavailable["waitReason"], "diskCapacityUnknown");
        assert!(unavailable.get("diskReadiness").is_none());
        Ok(())
    }

    #[test]
    fn reject_delayed_guest_actions_after_session_switch() {
        use serde_json::json;

        let input = json!({"expectedSession":"one", "input":{"op":"screenshot"}});
        assert!(Params::for_session(input.clone(), "one").is_ok());
        assert!(matches!(
            Params::for_session(input, "two"),
            Err(err) if err.code == "FORBIDDEN"
        ));
        for missing in [json!(null), json!({}), json!({"expectedSession":null})] {
            assert!(matches!(
                Params::for_session(missing, "one"),
                Err(err) if err.code == "INVALID_REQUEST"
            ));
        }
    }

    #[test]
    fn guest_paths_and_session_binding() {
        let data = Path::new("/private/moltis");
        let one = guest_dir(data, "../../first");
        assert_eq!(one.parent(), Some(data.join("virtual-mac").as_path()));
        assert_ne!(one, guest_dir(data, "second"));
        for input in [
            r#"{"expectedSession":"one","restoreReady":true}"#,
            r#"{"expectedSession":"one","diskReadiness":{"ready":true}}"#,
            r#"{"expectedSession":"one","restoreImage":"remote"}"#,
            r#"{"expectedSession":"one","_session_key":"second"}"#,
            r#"{"expectedSession":"one","input":{"op":"exec"}}"#,
        ] {
            assert!(serde_json::from_str::<Params>(input).is_err());
        }
    }
}

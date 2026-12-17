//! Turn-local capability. Only guest.send can construct one, never the global
//! tool registry, an overlay, a queue replay, or arguments supplied by a model.
use std::{path::PathBuf, sync::Weak};

use {
    anyhow::{Context, Result, ensure},
    async_trait::async_trait,
    moltis_agents::{multimodal::MAX_IMAGE_URL_BYTES, tool_registry::AgentTool},
    moltis_protocol::{ErrorShape, error_codes, guest},
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    tokio::sync::Semaphore,
    uuid::Uuid,
};

use crate::{
    methods::{
        MethodContext, MethodResult,
        services::guest::{
            Action, Input, Params, Request, absolute_data, control, guest_dir, helper_path, rpc,
            selected_session, verify_helper,
        },
    },
    state::GatewayState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Turn {
    expected_session: String,
    generation: Uuid,
    message: String,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Binding {
    #[serde(rename = "supervisorID")]
    supervisor_id: Uuid,
    #[serde(rename = "bootID")]
    boot_id: Uuid,
    #[serde(rename = "leaseID")]
    lease_id: Uuid,
    generation: Uuid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Running {
    #[serde(flatten)]
    binding: Binding,
    phase: Phase,
    owner: Owner,
    setup_open: bool,
    #[serde(default)]
    input_uncertain: bool,
    request_error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Running,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Owner {
    Agent,
}

impl Binding {
    fn check_delivery(&self, status: Value) -> Result<()> {
        ensure!(
            *self == Self::capture(status, self.generation)?,
            "Guest changed during capture"
        );
        Ok(())
    }

    fn capture(status: Value, expected: Uuid) -> Result<Self> {
        let Running {
            phase: Phase::Running,
            owner: Owner::Agent,
            binding,
            setup_open,
            input_uncertain,
            request_error,
        } = serde_json::from_value(status)
            .context("A running, agent-owned virtual Mac is required")?;
        ensure!(
            !input_uncertain,
            "Guest input was not acknowledged. Stop and restart the guest before sending another turn"
        );
        ensure!(
            !setup_open && request_error.is_none() && binding.generation == expected,
            "Guest control changed. Refresh guest.status and explicitly authorize a new turn"
        );
        Ok(binding)
    }
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.private_session_id", skip_all)
)]
async fn private_session_id(state: &GatewayState, session: &str) -> Result<String> {
    let metadata = state
        .services
        .session_metadata
        .as_ref()
        .context("Session metadata unavailable")?;
    let entry = metadata
        .get(session)
        .await
        .context("Missing guest session")?;
    ensure!(
        !entry.archived && entry.channel_binding.is_none() && entry.external_agent_kind.is_none(),
        "Guest control requires an active private native session"
    );
    Ok(entry.id)
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "guest.send", skip_all)
)]
pub(super) async fn send(ctx: MethodContext) -> MethodResult {
    let session = selected_session(&ctx.state, &ctx.client_conn_id).await?;
    let turn: Turn = serde_json::from_value(ctx.params).map_err(|_| {
        ErrorShape::new(
            error_codes::INVALID_REQUEST,
            "Provide only expectedSession, generation and message",
        )
    })?;
    if turn.expected_session != session || ctx.channel.is_some() {
        return Err(ErrorShape::new(
            error_codes::FORBIDDEN,
            "Select the intended private guest session first",
        ));
    }
    let chat = ctx
        .state
        .guest_chat
        .get()
        .and_then(Weak::upgrade)
        .ok_or_else(|| ErrorShape::new(error_codes::UNAVAILABLE, "Native chat unavailable"))?;
    let helper = helper_path()?;
    let data = absolute_data(&moltis_config::data_dir())?;
    let unavailable =
        |err: anyhow::Error| ErrorShape::new(error_codes::UNAVAILABLE, err.to_string());
    let session_id = private_session_id(&ctx.state, &session)
        .await
        .map_err(unavailable)?;
    let status = control(&helper, &data, &session, Action::Status, Params {
        expected_session: session.clone(),
        generation: None,
        input: None,
    })
    .await
    .map_err(unavailable)?;
    let tool = VirtualMac {
        state: std::sync::Arc::downgrade(&ctx.state),
        connection: ctx.client_conn_id.clone(),
        dir: guest_dir(&data, &session),
        session: session.clone(),
        session_id,
        helper,
        binding: Binding::capture(status, turn.generation).map_err(unavailable)?,
        flight: Semaphore::new(1),
    };
    tool.call(Input::Hello).await.map_err(unavailable)?;
    chat.send_with_isolated_tool(&session, &ctx.client_conn_id, &turn.message, Box::new(tool))
        .await
        .map_err(ErrorShape::from)
}

struct VirtualMac {
    state: Weak<GatewayState>,
    connection: String,
    session: String,
    session_id: String,
    dir: PathBuf,
    helper: PathBuf,
    binding: Binding,
    flight: Semaphore,
}

fn result(input: &Input, raw: Value) -> Result<Value> {
    match input {
        Input::Hello => ensure!(
            guest::ready(raw),
            "Guest Agent v1 needs guest-only Screen Recording and Accessibility permissions"
        ),
        Input::Screenshot => {
            const PREFIX: &str = "data:image/png;base64,";
            let picture = guest::screenshot(raw, MAX_IMAGE_URL_BYTES - PREFIX.len())?.picture;
            return Ok(json!({
                "width": picture.width,
                "height": picture.height,
                "image": format!("{PREFIX}{}", picture.png)
            }));
        },
        Input::Click { .. } | Input::Key { .. } | Input::Type { .. } => ensure!(
            guest::acknowledged(raw),
            "Guest input unconfirmed. Stop and ask the user to check Watch"
        ),
    }
    Ok(json!({"ok":true}))
}

impl VirtualMac {
    #[cfg_attr(
        feature = "tracing",
        tracing::instrument(name = "guest.authorize", skip_all)
    )]
    async fn authorize(&self) -> Result<()> {
        let state = self.state.upgrade().context("Gateway stopped")?;
        ensure!(
            private_session_id(&state, &self.session).await? == self.session_id,
            "Guest session was replaced"
        );
        let selected = selected_session(&state, &self.connection)
            .await
            .map_err(|_| anyhow::anyhow!("Guest connection no longer authorized"))?;
        ensure!(selected == self.session, "Selected guest session changed");
        Ok(())
    }

    #[cfg_attr(
        feature = "tracing",
        tracing::instrument(name = "guest.call", skip_all)
    )]
    async fn call(&self, input: Input) -> Result<Value> {
        // Never wait behind another tool call. The supervisor also validates
        // the original binding on its serial queue, through the guest ACK.
        let _permit = self
            .flight
            .try_acquire()
            .context("Guest action already in progress")?;
        verify_helper(&self.helper).await?;
        self.authorize().await?;
        let request = Request {
            session: &self.session,
            action: Action::AgentTool,
            generation: None,
            input: Some(&input),
            binding: Some(self.binding),
        };
        let reply = rpc(&self.helper, &self.dir, &request).await?;
        if matches!(input, Input::Screenshot | Input::Hello) {
            // Control can change while a large reply is still on its way.
            let status = rpc(&self.helper, &self.dir, &Request {
                action: Action::Status,
                input: None,
                binding: None,
                ..request
            })
            .await?;
            self.binding.check_delivery(status)?;
            self.authorize().await?;
        }
        result(&input, reply)
    }
}

#[async_trait]
impl AgentTool for VirtualMac {
    fn name(&self) -> &str {
        "virtual_mac"
    }

    fn description(&self) -> &str {
        "Control only this session's virtual Mac. Take a screenshot before acting. Send one action at a time. Click in screenshot pixels. Use key with cmd for shortcuts. Stop on loss of control, never retry uncertain input. Never type credentials."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type":"object", "required":["input"], "additionalProperties":false,
            "properties":{"input":{
                "type":"object", "required":["op"], "additionalProperties":false,
                "properties":{
                    "op":{"type":"string","enum":["screenshot","click","type","key"]},
                    "x":{"type":"number","minimum":0}, "y":{"type":"number","minimum":0},
                    "text":{"type":"string","minLength":1,"maxLength":512},
                    "key":{"type":"string","description":"Letter, digit, return, tab, space, delete, escape, left, right, up or down"},
                    "modifiers":{"type":"array","items":{"type":"string","enum":["cmd","shift","option","control"]}}
                }
            }}
        })
    }

    #[cfg_attr(
        feature = "tracing",
        tracing::instrument(name = "guest.execute", skip_all)
    )]
    async fn execute(&self, mut params: Value) -> Result<Value> {
        ensure!(
            params.get("_session_key").and_then(Value::as_str) == Some(&self.session)
                && params.get("_conn_id").and_then(Value::as_str) == Some(&self.connection)
                && params.get("_channel").is_none(),
            "Guest tool context changed"
        );
        let input: Input = serde_json::from_value(
            params
                .get_mut("input")
                .context("Missing guest action")?
                .take(),
        )
        .context("Invalid guest action")?;
        ensure!(
            !matches!(input, Input::Hello),
            "Use screenshot to observe the guest"
        );
        self.call(input).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use {
        anyhow::{Context, Result},
        moltis_agents::tool_registry::{AgentTool, ToolAudience, ToolRegistry},
        moltis_chat::LiveChatService,
        moltis_sessions::{metadata::SqliteSessionMetadata, store::SessionStore},
        serde_json::{Value, json},
        tokio::sync::Semaphore,
        uuid::Uuid,
    };

    use crate::{
        auth::{AuthMode, ResolvedAuth},
        chat::GatewayChatRuntime,
        methods::services::guest::{
            Action, Input, Request,
            tool::{Binding, Turn, VirtualMac, result},
        },
        services::GatewayServices,
        state::GatewayState,
    };

    fn status() -> Value {
        json!({
            "phase":"running", "owner":"agent", "setupOpen":false,
            "supervisorID":Uuid::new_v4(), "bootID":Uuid::new_v4(),
            "leaseID":Uuid::new_v4(), "generation":Uuid::new_v4()
        })
    }

    fn state(services: GatewayServices) -> Arc<GatewayState> {
        GatewayState::new(
            ResolvedAuth {
                mode: AuthMode::Token,
                token: None,
                password: None,
            },
            services,
        )
    }

    fn tool(state: &Arc<GatewayState>) -> Result<VirtualMac> {
        Ok(VirtualMac {
            state: Arc::downgrade(state),
            session: "work".into(),
            session_id: Uuid::new_v4().to_string(),
            connection: "ws".into(),
            helper: Default::default(),
            dir: Default::default(),
            binding: serde_json::from_value(status())?,
            flight: Semaphore::new(1),
        })
    }

    #[test]
    fn pin_all_four_ids_and_reject_stale_grants() -> Result<()> {
        let live = status();
        let generation = serde_json::from_value(live["generation"].clone())?;
        let binding = Binding::capture(live.clone(), generation)?;
        let wire = serde_json::to_value(Request {
            session: "work",
            action: Action::AgentTool,
            generation: None,
            input: Some(&Input::Click { x: 1.0, y: 2.0 }),
            binding: Some(binding),
        })?;
        assert_eq!(wire["action"], "agentTool");
        assert_eq!(wire["session"], "work");
        assert_eq!(wire["input"]["op"], "click");
        for field in ["generation", "supervisorID", "bootID", "leaseID"] {
            assert_eq!(wire["binding"][field], live[field]);
            binding.check_delivery(live.clone())?;
            let mut replaced = live.clone();
            replaced[field] = json!(Uuid::new_v4());
            assert!(binding.check_delivery(replaced).is_err());
            let mut missing = live.clone();
            missing[field] = Value::Null;
            assert!(Binding::capture(missing, generation).is_err());
        }
        for (key, value) in [
            ("owner", json!("human")),
            ("phase", json!("stopping")),
            ("setupOpen", json!(true)),
            ("inputUncertain", Value::Null),
            ("generation", json!(Uuid::new_v4())),
            ("requestError", json!("denied")),
        ] {
            let mut invalid = live.clone();
            invalid[key] = value;
            assert!(Binding::capture(invalid, generation).is_err());
        }
        let mut uncertain = live.clone();
        uncertain["inputUncertain"] = json!(true);
        let Err(error) = Binding::capture(uncertain, generation) else {
            anyhow::bail!("unexpected guest grant after uncertain input")
        };
        assert!(error.to_string().contains("restart the guest"));
        let turn = json!({"expectedSession":"work","generation":generation,"message":"see guest"});
        assert!(serde_json::from_value::<Turn>(turn.clone()).is_ok());
        for key in [
            "_conn_id",
            "_tool_policy",
            "sessionKey",
            "input",
            "_queued_replay",
            "_session_key",
        ] {
            let mut injected = turn.clone();
            injected[key] = json!("other");
            assert!(serde_json::from_value::<Turn>(injected).is_err());
        }
        Ok(())
    }

    #[test]
    fn permissions_and_multimodal_reply_are_fail_closed() -> Result<()> {
        let hello = json!({"ok":true,"version":1,"accessibility":true,"screen_recording":true,
            "width":2048,"height":1280,"scale":2});
        result(&Input::Hello, hello.clone())?;
        for key in ["ok", "version", "accessibility", "screen_recording"] {
            let mut missing = hello.clone();
            missing[key] = Value::Null;
            assert!(result(&Input::Hello, missing).is_err());
        }
        let screenshot = Input::Screenshot;
        let oversized = "A".repeat(moltis_agents::multimodal::MAX_IMAGE_URL_BYTES);
        let error = result(
            &screenshot,
            json!({"ok":true,"width":1,"height":1,"png":oversized}),
        )
        .err()
        .context("oversized guest PNG accepted")?;
        assert!(error.to_string().contains("image size limit"));
        for invalid in [
            json!({"requestError":"stale"}),
            json!({"ok":false}),
            json!({"ok":true,"width":1,"height":1,"png":"text"}),
        ] {
            assert!(result(&screenshot, invalid).is_err());
        }
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=";
        assert!(
            result(
                &screenshot,
                json!({"ok":true,"width":2,"height":1,"png":png})
            )
            .is_err()
        );
        let click = Input::Click { x: 1.0, y: 1.0 };
        assert!(result(&click, json!({"ok":false,"message":"refused"})).is_err());
        assert_eq!(result(&click, json!({"ok":true}))?, json!({"ok":true}));
        let image = result(
            &screenshot,
            json!({"ok":true,"width":1,"height":1,"png":png}),
        )?;
        assert_eq!(image["image"], format!("data:image/png;base64,{png}"));
        assert_eq!(image["width"], 1);
        Ok(())
    }

    #[tokio::test]
    async fn only_trusted_registry_can_use_the_tool_and_concurrent_actions_never_wait() -> Result<()>
    {
        let state = state(GatewayServices::noop());
        let mut registry = ToolRegistry::new();
        let mac = tool(&state)?;
        let permit = mac.flight.try_acquire()?;
        let call = json!({"_session_key":"work","_conn_id":"ws","input":{"op":"screenshot"}});
        let error = mac
            .execute(call.clone())
            .await
            .err()
            .context("concurrent action accepted")?;
        assert!(error.to_string().contains("already in progress"));
        drop(permit);
        registry.register(Box::new(mac));
        assert_eq!(registry.list_names(), ["virtual_mac"]);
        assert!(registry.clone_for_audience(ToolAudience::Public).is_empty());
        let mut config = moltis_config::MoltisConfig::default();
        config.tools.policy.deny = vec!["virtual_*".into()];
        let policy = moltis_tools::policy::resolve_effective_policy(&config, &Default::default());
        assert!(
            registry
                .clone_allowed_by(|name| policy.is_allowed(name))
                .is_empty()
        );
        let agent = registry.get("virtual_mac").context("missing guest tool")?;
        for (key, value) in [
            ("_session_key", json!("other")),
            ("_conn_id", json!("other")),
            ("_channel", json!({})),
            ("input", json!({"op":"exec"})),
            ("input", json!({"op":"hello"})),
            ("input", json!({"op":"click","x":1,"y":2,"session":"host"})),
        ] {
            let mut invalid = call.clone();
            invalid[key] = value;
            let err = agent
                .execute(invalid)
                .await
                .err()
                .context("unexpected guest action")?;
            assert!(
                err.to_string().contains("Guest tool context")
                    || err.to_string().contains("Invalid guest action")
                    || err.to_string().contains("Use screenshot")
            );
        }
        Ok(())
    }

    async fn sessions() -> Result<Arc<SqliteSessionMetadata>> {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await?;
        moltis_projects::run_migrations(&pool).await?;
        SqliteSessionMetadata::init(&pool).await?;
        Ok(Arc::new(SqliteSessionMetadata::new(pool)))
    }

    #[tokio::test]
    async fn every_call_rechecks_selected_session_identity_and_live_admin() -> Result<()> {
        let metadata = sessions().await?;
        let state = state(GatewayServices::noop().with_session_metadata(metadata.clone()));
        let mut mac = tool(&state)?;
        mac.session_id = metadata.upsert("work", None).await?.id;
        let (mut client, receiver) = crate::state::tests::mock_client("ws");
        client.connect_params.scopes = Some(vec!["operator.admin".into()]);
        state.register_client(client).await;
        let select = async |key: &str| {
            state
                .client_registry
                .write()
                .await
                .active_sessions
                .insert("ws".into(), key.to_owned());
        };
        select("work").await;
        mac.authorize().await?;
        select("other").await;
        assert!(mac.authorize().await.is_err());
        select("work").await;
        metadata
            .set_channel_binding("work", Some("{}".into()))
            .await;
        assert!(mac.authorize().await.is_err());
        metadata.remove("work").await;
        let new = metadata.upsert("work", None).await?;
        assert!(mac.authorize().await.is_err());
        mac.session_id = new.id;
        mac.authorize().await?;
        drop(receiver);
        assert!(mac.authorize().await.is_err());
        state.remove_client("ws").await;
        assert!(mac.authorize().await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn native_service_rejects_shell_and_channel_bound_guest_turns() -> Result<()> {
        let metadata = sessions().await?;
        let state = state(GatewayServices::noop().with_session_metadata(metadata.clone()));
        let dir = tempfile::tempdir()?;
        let store = Arc::new(SessionStore::new(dir.path().to_path_buf()));
        let chat = LiveChatService::new(
            Arc::new(tokio::sync::RwLock::new(
                moltis_providers::ProviderRegistry::empty(),
            )),
            Default::default(),
            GatewayChatRuntime::from_state(state.clone()),
            store.clone(),
            metadata.clone(),
        );
        for text in ["/sh echo hi", "/SH@bot echo hi", "open Preview"] {
            if text == "open Preview" {
                metadata.upsert("work", None).await?;
                metadata
                    .set_channel_binding("work", Some("{}".into()))
                    .await;
            }
            let err = chat
                .send_with_isolated_tool("work", "ws", text, Box::new(tool(&state)?))
                .await
                .err()
                .context("unexpected turn admission")?;
            assert!(err.to_string().contains("isolated tool turns"), "{err}");
        }
        assert_eq!(store.count("work").await?, 0);
        Ok(())
    }
}

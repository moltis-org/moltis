//! In-process RPC dispatch with live chat and approvals. Run with and without
//! the gateway's moonkit-runner feature. Shell inputs are fixed commands on disposable files.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use {
    anyhow::{Context, Result, ensure},
    moltis_agents::tool_registry::ToolRegistry,
    moltis_chat::LiveChatService,
    moltis_common::hooks::{HookAction, HookEvent, HookHandler, HookPayload, HookRegistry},
    moltis_gateway::{
        approval::{GatewayApprovalBroadcaster, LiveExecApprovalService},
        auth::{AuthMode, ResolvedAuth},
        chat::GatewayChatRuntime,
        methods::{MethodContext, MethodRegistry},
        services::GatewayServices,
        state::{ConnectedClient, GatewayState},
    },
    moltis_protocol::{ResponseFrame, error_codes, scopes},
    moltis_providers::{ModelCapabilities, ModelInfo, ProviderRegistry, openai::OpenAiProvider},
    moltis_sessions::{metadata::SqliteSessionMetadata, store::SessionStore},
    moltis_tools::{
        approval::{ApprovalManager, ApprovalMode},
        exec::ExecCompletionEvent,
    },
    serde_json::{Value, json},
    tokio::{
        net::TcpListener,
        sync::{RwLock, mpsc},
        time::timeout,
    },
};

#[path = "harness_gateway/control.rs"]
mod control;

#[path = "harness_gateway/endpoint.rs"]
mod endpoint;

#[path = "harness_gateway/recording.rs"]
mod recording;

#[path = "harness_gateway/restart.rs"]
mod restart;

#[path = "harness_gateway/sampled_tools.rs"]
mod sampled_tools;

const SESSION: &str = "fixture";
const INPUT: &str = "Run the approved fixture.";
const BACKUP: &str = "custom-secondary";
const BACKUP_MODEL: &str = "gpt-4.1";
const PROVIDER: &str = "custom-loopback";
const MODEL: &str = "gpt-4o";

#[path = "harness_gateway/cases.rs"]
mod cases;
use cases::Case;

struct Policy {
    decision: Case,
    observed: mpsc::UnboundedSender<HookEvent>,
}

#[async_trait::async_trait]
impl HookHandler for Policy {
    fn name(&self) -> &str {
        "fixture-policy"
    }

    fn events(&self) -> &[HookEvent] {
        &[
            HookEvent::BeforeLLMCall,
            HookEvent::BeforeToolCall,
            HookEvent::AfterToolCall,
            HookEvent::ToolResultPersist,
            HookEvent::AgentEnd,
        ]
    }

    async fn handle(
        &self,
        event: HookEvent,
        payload: &HookPayload,
    ) -> moltis_common::Result<HookAction> {
        if let HookPayload::BeforeLLMCall {
            provider, model, ..
        } = payload
        {
            if self.decision == Case::BlockFallback && provider == BACKUP {
                assert_eq!(model, &format!("{BACKUP}::{BACKUP_MODEL}"));
                let _ = self.observed.send(event);
                return Ok(HookAction::Block("secondary denied".into()));
            }
            return Ok(HookAction::Continue);
        }
        let _ = self.observed.send(event);
        if let HookPayload::ToolResultPersist { result, .. } = payload {
            match self.decision {
                Case::EarlyLimit => {
                    assert_eq!(result["result"]["stdout"], "gateway-approved");
                    return Ok(HookAction::ModifyPayload(json!({"result":{
                        "stdout":"gateway-approved", "edited":true, "api_key":sampled_tools::PRIVATE
                    }})));
                },
                Case::Deny => {
                    assert!(
                        result["error"]
                            .as_str()
                            .is_some_and(|e| e.contains(self.decision.command()))
                    );
                    return Ok(HookAction::ModifyPayload(json!({"error":"denied by user"})));
                },
                Case::RestrictedDeny => return Ok(HookAction::Block("denied by user".into())),
                _ => {},
            }
        }
        if let HookPayload::BeforeToolCall {
            session_key,
            tool_name,
            arguments,
            ..
        } = payload
        {
            assert_eq!(session_key, SESSION);
            if tool_name == "tool_search" {
                assert_eq!(arguments["name"], "exec");
                return Ok(HookAction::Continue);
            }
            if tool_name == "spawn_agent" {
                assert_eq!(arguments["task"], recording::TASK);
                assert_eq!(arguments["tool_choice"]["type"], "none");
                return Ok(HookAction::Continue);
            }
            assert_eq!(tool_name, "exec");
            assert_eq!(arguments["command"], endpoint::COMMAND);
            assert_eq!(arguments["_session_key"], SESSION);
            if self.decision == Case::HookBlock {
                return Ok(HookAction::Block("blocked by fixture policy".into()));
            }
            // The approval and the executed command must agree after the
            // hook changes the model proposal. Preserve trusted context.
            let mut edited = arguments.clone();
            edited["command"] = self.decision.command().into();
            return Ok(HookAction::ModifyPayload(edited));
        }
        Ok(HookAction::Continue)
    }
}

async fn client(state: &GatewayState, scope: &str) -> Result<mpsc::Receiver<String>> {
    let (sender, rx) = mpsc::channel(128);
    state
        .register_client(ConnectedClient {
            conn_id: scope.into(),
            connect_params: serde_json::from_value(json!({
                "minProtocol":1,"maxProtocol":moltis_protocol::PROTOCOL_VERSION,
                "client":{"id":scope,"version":"1","platform":"fixture","mode":"operator"},
                "role":"operator","scopes":[scope]
            }))?,
            sender,
            delivery_failures: Default::default(),
            connected_at: Instant::now(),
            last_activity_ms: Default::default(),
            accept_language: None,
            remote_ip: None,
            timezone: None,
            // Subscribe the writer to every event. Scope enforcement alone
            // must prevent it receiving approval prompts.
            subscriptions: (scope == scopes::APPROVALS)
                .then(|| ["exec.approval.requested".to_string()].into()),
            session_filter: None,
            payload_state_filter: None,
            joined_channels: Default::default(),
            negotiated_protocol: moltis_protocol::PROTOCOL_VERSION,
        })
        .await;
    Ok(rx)
}

struct Gateway {
    state: Arc<GatewayState>,
    methods: MethodRegistry,
    approvals: Arc<ApprovalManager>,
    store: Arc<SessionStore>,
    completed: mpsc::UnboundedReceiver<ExecCompletionEvent>,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        // Break the late-bound chat -> runtime -> gateway cycle before the
        // temporary state directory is removed.
        self.state.set_chat(self.state.services.chat.clone());
    }
}

impl Gateway {
    async fn new(
        listener: &TcpListener,
        backup: &TcpListener,
        policy: Policy,
        root: &std::path::Path,
    ) -> Result<Self> {
        Self::with_completion_tool(listener, backup, policy, root, false).await
    }

    async fn with_completion_tool(
        listener: &TcpListener,
        backup: &TcpListener,
        policy: Policy,
        root: &std::path::Path,
        completion: bool,
    ) -> Result<Self> {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await?;
        moltis_projects::run_migrations(&pool).await?;
        SqliteSessionMetadata::init(&pool).await?;
        let metadata = Arc::new(SqliteSessionMetadata::new(pool));
        metadata.upsert(SESSION, None).await?;
        let store = Arc::new(SessionStore::new(root.join("sessions")));
        let mut manager = ApprovalManager::default();
        manager.mode = ApprovalMode::Always;
        let approvals = Arc::new(manager);
        let mut services = GatewayServices::noop()
            .with_session_metadata(metadata.clone())
            .with_session_store(store.clone());
        services.exec_approval = Arc::new(LiveExecApprovalService::new(approvals.clone()));
        let state = GatewayState::new(
            ResolvedAuth {
                mode: AuthMode::Token,
                token: None,
                password: None,
            },
            services,
        );
        let mut tools = ToolRegistry::new();
        let (executions, completed) = mpsc::unbounded_channel();
        tools.register(Box::new(
            policy
                .decision
                .tool(root)
                .await?
                .with_approval(
                    approvals.clone(),
                    Arc::new(GatewayApprovalBroadcaster::new(state.clone())),
                )
                .with_completion_callback(Arc::new(move |event| {
                    let _ = executions.send(event);
                })),
        ));
        let mut registry = ProviderRegistry::empty();
        let decision = policy.decision;
        for (name, model, listener, key) in [
            (PROVIDER, MODEL, listener, "fixture"),
            (BACKUP, BACKUP_MODEL, backup, "secondary"),
        ] {
            registry.register(
                ModelInfo {
                    id: model.into(),
                    provider: name.into(),
                    display_name: model.into(),
                    created_at: None,
                    recommended: false,
                    capabilities: ModelCapabilities::infer(model),
                },
                Arc::new(
                    OpenAiProvider::new_with_name(
                        secrecy::Secret::new(key.into()),
                        model.into(),
                        format!("http://{}/v1", listener.local_addr()?),
                        name.into(),
                    )
                    .with_tool_mode(moltis_config::ToolMode::Native),
                ),
            );
        }
        let registry = Arc::new(RwLock::new(registry));
        if completion {
            let provider = registry
                .read()
                .await
                .get(&format!("{PROVIDER}::{MODEL}"))
                .context("missing completion client")?;
            tools.register(Box::new(moltis_tools::spawn_agent::SpawnAgentTool::new(
                registry.clone(),
                provider,
                Arc::new(ToolRegistry::new()),
            )));
        }
        let mut hooks = HookRegistry::new();
        hooks.register(Arc::new(policy));
        let mut config = moltis_config::MoltisConfig::default();
        config.failover.enabled = decision.chained();
        config.failover.exact_model = decision == Case::ExactModel;
        config.failover.fallback_models = vec![format!("{BACKUP}::{BACKUP_MODEL}")];
        config.chat.auto_title = false;
        config.memory.enable_prefetch = false;
        config.memory.auto_extract_interval = 0;
        let chat = LiveChatService::new(
            registry,
            Default::default(),
            GatewayChatRuntime::from_state(state.clone()),
            store.clone(),
            metadata,
        )
        .with_tools(Arc::new(RwLock::new(tools)))
        .with_hooks(hooks)
        .with_failover(config.failover.clone())
        .with_config(config);
        state.set_chat(Arc::new(chat));
        Ok(Self {
            state,
            approvals,
            completed,
            store,
            methods: MethodRegistry::new(),
        })
    }

    async fn rpc(&self, scope: &str, method: &str, params: Value) -> ResponseFrame {
        self.methods
            .dispatch(MethodContext {
                request_id: format!("{scope}-{method}"),
                method: method.into(),
                params,
                client_conn_id: scope.into(),
                client_role: "operator".into(),
                client_scopes: vec![scope.into()],
                state: self.state.clone(),
                channel: None,
            })
            .await
    }

    async fn resolve(&self, payload: &Value, decision: Case) -> Result<()> {
        assert!(decision.prompt());
        assert_eq!(payload["command"], decision.command());
        assert_eq!(payload["sessionKey"], SESSION);
        let id = payload["requestId"]
            .as_str()
            .context("missing approval ID")?;
        let decision = if decision.approved() {
            "approved"
        } else {
            "denied"
        };
        let params = json!({"requestId":id,"decision":decision});
        let rejected = self
            .rpc(scopes::WRITE, "exec.approval.resolve", params.clone())
            .await;
        assert_eq!(
            rejected.error.context("writer resolved approval")?.code,
            error_codes::UNAUTHORIZED
        );
        assert_eq!(self.approvals.pending_ids().await, [id]);
        let accepted = self
            .rpc(scopes::APPROVALS, "exec.approval.resolve", params)
            .await;
        ensure!(accepted.ok, "resolution failed: {:?}", accepted.error);
        Ok(())
    }
}

async fn scenario(decision: Case, capture: bool) -> Result<()> {
    let root = tempfile::tempdir()?;
    if !capture {
        std::fs::write(
            root.path().join("moltis.toml"),
            "[instrumentation.langfuse]\ncapture_tool_io = false\n",
        )?;
    }
    moltis_config::set_config_dir(root.path().to_owned());
    moltis_config::set_data_dir(root.path().to_owned());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let backup = TcpListener::bind("127.0.0.1:0").await?;
    let (observed, mut hooks) = mpsc::unbounded_channel();
    let mut gateway = Gateway::new(
        &listener,
        &backup,
        Policy { decision, observed },
        root.path(),
    )
    .await?;
    for index in 0..4 {
        for role in ["user", "assistant"] {
            gateway
                .store
                .append(
                    SESSION,
                    &json!({"role":role,"content":format!("Earlier {role} message {index}")}),
                )
                .await?;
        }
    }
    let mut approver = client(&gateway.state, scopes::APPROVALS).await?;
    let mut writer = client(&gateway.state, scopes::WRITE).await?;
    let (requests, mut posted) = mpsc::unbounded_channel();
    let params = json!({"text":INPUT, "_session_key":SESSION,
        "model":format!("{PROVIDER}::{MODEL}"),"active_tools":["exec"]});
    let rejected = gateway
        .rpc(scopes::APPROVALS, "chat.send_sync", params.clone())
        .await;
    assert_eq!(
        rejected.error.context("approver sent chat")?.code,
        error_codes::UNAUTHORIZED
    );
    let (answered_by, wire_model) = decision.answer();
    let answered_model = format!("{answered_by}::{wire_model}");
    if matches!(
        decision,
        Case::Circuit
            | Case::BlockFallback
            | Case::PlainLimit
            | Case::PlainAmbiguous
            | Case::ExactModel
            | Case::AbortFallback
    ) {
        control::run(decision, &gateway, listener, backup, writer, params).await?;
        if decision == Case::BlockFallback {
            assert_eq!(hooks.try_recv()?, HookEvent::BeforeLLMCall);
            assert!(hooks.try_recv().is_err());
        }
        assert!(approver.try_recv().is_err());
        return Ok(());
    }
    let run = async {
        let response = gateway.rpc(scopes::WRITE, "chat.send_sync", params).await;
        if decision.failed_turn() {
            assert!(!response.ok);
            assert!(response.error.is_some());
            return Ok(());
        }
        ensure!(response.ok, "chat failed: {:?}", response.error);
        let payload = response.payload.context("no chat response")?;
        assert_eq!(payload["provider"], answered_by);
        assert_eq!(payload["model"], answered_model);
        assert_eq!(payload["text"], endpoint::FINAL);
        Ok::<_, anyhow::Error>(())
    };
    let observe = async {
        let first: endpoint::Request = posted.recv().await.context("no first request")?;
        assert_eq!(first.body["model"], MODEL);
        assert_eq!(first.body["stream"], true);
        assert_eq!(first.body["tools"][0]["function"]["name"], "exec");
        let mut release = Some(if decision == Case::EarlyLimit {
            let retry = posted.recv().await.context("missing fallback")?;
            assert_eq!(retry.body["model"], BACKUP_MODEL);
            retry.release
        } else if decision == Case::CleanOverflow {
            let retry = posted.recv().await.context("missing compacted retry")?;
            assert_eq!(
                retry.body["messages"].to_string().matches(INPUT).count(),
                1,
                "duplicate input after compaction"
            );
            assert!(
                retry.body["messages"]
                    .as_array()
                    .context("retry messages")?
                    .len()
                    < first.body["messages"]
                        .as_array()
                        .context("first messages")?
                        .len()
            );
            retry.release
        } else {
            first.release
        });
        let mut phases = Vec::new();
        let mut prompts = 0;
        let mut starts = 0;
        let mut ends = 0;
        let mut executed = decision.approved();
        loop {
            let frame = tokio::select! {
                prompt = approver.recv() => {
                    let prompt: Value = serde_json::from_str(&prompt.context("approver disconnected")?)?;
                    assert_eq!(prompt["event"], "exec.approval.requested");
                    prompts += 1;
                    gateway.resolve(&prompt["payload"], decision).await?;
                    continue;
                },
                frame = writer.recv() => frame.context("writer disconnected")?,
            };
            assert!(!frame.contains("private-signature"));
            let frame: Value = serde_json::from_str(&frame)?;
            assert_ne!(frame["event"], "exec.approval.requested");
            let payload = &frame["payload"];
            if frame["event"] != "chat" {
                continue;
            }
            match payload["state"].as_str() {
                Some("delta") if payload["text"] == endpoint::FIRST => {
                    release
                        .take()
                        .context("duplicate first delta")?
                        .send(())
                        .map_err(|()| anyhow::anyhow!("provider disconnected"))?;
                },
                Some("tool_call_start") => {
                    starts += 1;
                    // Legacy starts before the hook. Moonkit starts after
                    // validation of the hook replacement, without host context.
                    let args = &payload["arguments"];
                    if cfg!(feature = "moonkit-runner") {
                        assert_eq!(args, &json!({"command": decision.command()}));
                    } else {
                        assert_eq!(args["command"], endpoint::COMMAND);
                    }
                },
                Some("tool_call_end") => {
                    ends += 1;
                    if decision == Case::Restricted && payload["success"] == false {
                        // Kernels without Landlock must refuse before spawning.
                        assert!(
                            payload["error"].to_string().contains("Landlock"),
                            "{payload}"
                        );
                        executed = false;
                    }
                    assert_eq!(payload["success"], executed, "{payload}");
                    // The shared runner rejects hook blocks before dispatch.
                    let rejected = decision == Case::HookBlock && cfg!(feature = "moonkit-runner");
                    assert_eq!(payload["rejected"] == true, rejected);
                    assert_eq!(starts, usize::from(!rejected));
                },
                Some("auto_compact") => {
                    assert_eq!(decision, Case::CleanOverflow, "unexpected gateway replay");
                    assert_eq!(payload["reason"], "context_window_exceeded");
                    phases.push(payload["phase"].clone());
                },
                Some("retrying") => anyhow::bail!("unexpected model retry: {payload}"),
                Some("error") => {
                    assert!(decision.failed_turn(), "gateway failed: {payload}");
                    break;
                },
                Some("final") => {
                    assert!(!decision.failed_turn());
                    assert_eq!(payload["provider"], answered_by);
                    assert_eq!(payload["model"], answered_model);
                    assert_eq!(payload["text"], endpoint::FINAL);
                    let index = payload["messageIndex"]
                        .as_u64()
                        .context("missing final index")? as usize;
                    let stored = gateway.store.read(SESSION).await?;
                    assert_eq!(stored[index]["provider"], answered_by);
                    assert_eq!(stored[index]["model"], answered_model);
                    assert_eq!(
                        stored.get(index).context("stale message index")?["content"],
                        endpoint::FINAL
                    );
                    break;
                },
                _ => {},
            }
        }
        assert!(release.is_none());
        assert_eq!(ends, 1);
        assert_eq!(prompts, usize::from(decision.prompt()));
        if decision == Case::CleanOverflow {
            assert_eq!(phases, ["start", "done"]);
        }
        Ok::<_, anyhow::Error>(executed)
    };
    let server = axum::serve(
        listener,
        endpoint::router(decision, false, requests.clone()),
    )
    .into_future();
    tokio::pin!(server);
    let executed = tokio::select! {
        result = axum::serve(backup,endpoint::router(decision, true, requests.clone())).into_future() => anyhow::bail!("fallback stopped: {result:?}"),
        result = &mut server => anyhow::bail!("fixture stopped: {result:?}"),
        result = async { tokio::try_join!(run,observe) } => result?.1,
    };
    if decision == Case::LateLimit {
        let rejected = posted.try_recv()?;
        assert_eq!(rejected.body["model"], MODEL);
        assert!(rejected.body.to_string().contains("fixture-1"));
    }
    let followup = posted.try_recv()?;
    assert_eq!(followup.body["model"], wire_model);
    if decision == Case::LateLimit {
        assert!(!followup.body.to_string().contains("fixture-1"));
        assert!(!followup.body.to_string().contains("private-signature"));
        let rows = followup.body["messages"]
            .as_array()
            .context("fallback history")?;
        let call = rows
            .iter()
            .find(|row| row["tool_calls"].is_array())
            .context("missing call")?;
        let result = rows
            .iter()
            .find(|row| row["role"] == "tool")
            .context("missing result")?;
        assert!(call["tool_calls"][0]["id"].is_string());
        assert_eq!(call["tool_calls"][0]["id"], result["tool_call_id"]);
    }
    let result = followup.body["messages"]
        .as_array()
        .context("no messages")?
        .iter()
        .find(|m| m["role"] == "tool")
        .context("missing tool result")?;
    let content = result["content"].as_str().context("missing output")?;
    if decision == Case::EarlyLimit {
        assert_eq!(
            serde_json::from_str::<Value>(content)?["result"]["api_key"],
            sampled_tools::PRIVATE
        );
    }
    match decision {
        Case::PathDenied => assert!(content.contains("fs_deny_paths"), "{content}"),
        Case::Restricted if !executed => assert!(content.contains("Landlock"), "{content}"),
        Case::RestrictedError | Case::StaticRestrictedError => assert_eq!(
            serde_json::from_str::<Value>(content)?["result"]["exit_code"],
            7
        ),
        Case::Circuit
        | Case::BlockFallback
        | Case::PlainLimit
        | Case::PlainAmbiguous
        | Case::AbortFallback
        | Case::ExactModel => unreachable!(),
        Case::Allow
        | Case::EarlyLimit
        | Case::LateLimit
        | Case::Restricted
        | Case::ToolUnavailable
        | Case::ToolEof
        | Case::ToolOverflow
        | Case::CleanOverflow => assert_eq!(
            serde_json::from_str::<Value>(content)?["result"]["stdout"],
            "gateway-approved"
        ),
        Case::Deny | Case::RestrictedDeny => {
            assert!(content.contains("denied by user"), "{content}")
        },
        Case::HookBlock => assert!(content.contains("blocked by fixture policy"), "{content}"),
    }
    assert!(posted.try_recv().is_err());
    assert!(gateway.approvals.pending_ids().await.is_empty());
    decision.check_effect(root.path(), executed)?;
    if decision == Case::Restricted {
        eprintln!("Landlock enforced in executed child: {executed}");
    }
    if executed {
        let completion = gateway.completed.try_recv()?;
        assert_eq!(completion.command, decision.command());
        if matches!(
            decision,
            Case::RestrictedError | Case::StaticRestrictedError
        ) {
            assert_eq!(completion.exit_code, 7);
        } else {
            assert_eq!(completion.exit_code, 0);
            assert_eq!(completion.stdout_preview, "gateway-approved");
        }
    }
    assert!(
        gateway.completed.try_recv().is_err(),
        "unexpected command execution"
    );
    assert!(approver.try_recv().is_err(), "unexpected approval request");
    while let Ok(frame) = writer.try_recv() {
        let frame: Value = serde_json::from_str(&frame)?;
        assert_ne!(frame["event"], "exec.approval.requested");
        if frame["event"] == "chat" {
            assert!(!matches!(
                frame["payload"]["state"].as_str(),
                Some("error" | "final" | "auto_compact")
            ));
        }
    }
    let stored = gateway.store.read(SESSION).await?;
    assert_eq!(
        stored
            .iter()
            .filter(|m| m["role"] == "user" && m["content"] == INPUT && m["run_id"].is_string())
            .count(),
        1
    );
    assert_eq!(
        stored
            .iter()
            .filter(|m| m["role"] == "assistant" && m.to_string().contains(endpoint::FINAL))
            .count(),
        usize::from(!decision.failed_turn())
    );
    let observed: Vec<_> = std::iter::from_fn(|| hooks.try_recv().ok()).collect();
    let mut expected = vec![HookEvent::BeforeToolCall];
    if decision != Case::HookBlock {
        expected.push(HookEvent::AfterToolCall);
    }
    expected.push(HookEvent::ToolResultPersist);
    if !decision.failed_turn() {
        expected.push(HookEvent::AgentEnd);
    }
    assert_eq!(observed, expected);
    if decision == Case::Allow {
        assert_eq!(result["tool_call_id"], "fixture-1");
        assert!(followup.body.to_string().contains("private-signature"));
        tokio::select! {
            result = &mut server => anyhow::bail!("fixture stopped: {result:?}"),
            result = restart::same_client(&gateway, &mut posted) => result?,
        }
        drop(gateway);
        restart::verify(root.path()).await?;
    }
    Ok(())
}

#[tokio::test]
async fn gateway_dispatches_chat_and_scopes_exec_approvals() -> Result<()> {
    recording::run().await?;
    sampled_tools::run().await?;
    for decision in [
        Case::Allow,
        Case::EarlyLimit,
        Case::BlockFallback,
        Case::Circuit,
        Case::LateLimit,
        Case::AbortFallback,
        Case::PlainLimit,
        Case::PlainAmbiguous,
        Case::ExactModel,
        Case::Deny,
        Case::HookBlock,
        Case::ToolOverflow,
        Case::ToolEof,
        Case::ToolUnavailable,
        Case::Restricted,
        Case::RestrictedDeny,
        Case::PathDenied,
        Case::RestrictedError,
        Case::StaticRestrictedError,
        Case::CleanOverflow,
    ] {
        eprintln!("gateway case {decision:?}");
        timeout(Duration::from_secs(15), scenario(decision, true))
            .await
            .with_context(|| format!("gateway stalled: {decision:?}"))?
            .with_context(|| format!("gateway failed: {decision:?}"))?;
    }
    Ok(())
}

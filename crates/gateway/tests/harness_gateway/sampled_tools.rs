//! Exercise the same live gateway and permission checks with a sampled sink.
use {
    super::*,
    moltis_observability::{Event, Level, ObservationKind, set_global_sink, wait_for_active_turns},
};

pub(super) const PRIVATE: &str = "private-persisted-field";

fn observe() -> (recording::Reset, mpsc::UnboundedReceiver<Event>) {
    let (tx, rx) = mpsc::unbounded_channel();
    set_global_sink(Arc::new(recording::Sink(tx)));
    (recording::Reset, rx)
}

fn verify(
    mut events: mpsc::UnboundedReceiver<Event>,
    case: Case,
    capture: bool,
    cancelled: bool,
) -> Result<()> {
    let mut traces = Vec::new();
    let mut tools = Vec::new();
    let mut generations = Vec::new();
    while let Ok(event) = events.try_recv() {
        let serialized = match event {
            Event::Trace(trace) => {
                let body = serde_json::to_string(&trace)?;
                traces.push(trace);
                body
            },
            Event::ObservationEnd(step) => {
                let body = serde_json::to_string(&step)?;
                match step.kind {
                    ObservationKind::Tool => tools.push(step),
                    ObservationKind::Generation => generations.push(step),
                    _ => {},
                }
                body
            },
            _ => continue,
        };
        for private in [
            PRIVATE,
            "fixture-1",
            "private-signature",
            "_moltis_history_scope",
            "_session_key",
            "_trace_correlation_key",
            "_conn_id",
        ] {
            assert!(
                !serialized.contains(private),
                "private field {private} in {case:?}"
            );
        }
        if !capture {
            assert!(!serialized.contains("gateway-approved"));
            assert!(!serialized.contains("denied by user"));
        }
    }
    assert_eq!(traces.len(), 1);
    let trace = &traces[0];
    assert_eq!(
        trace.metadata.get("runner") == Some(&json!("moonkit")),
        cfg!(feature = "moonkit-runner")
    );
    assert_eq!(
        trace.metadata.contains_key("error"),
        cancelled || case.failed_turn()
    );
    let failover = matches!(case, Case::EarlyLimit | Case::LateLimit);
    let requests = if cancelled {
        1
    } else if failover {
        3
    } else {
        2
    };
    assert_eq!(generations.len(), requests);
    assert!(generations.iter().all(|step| step.trace_id == trace.id));
    assert_eq!(
        generations
            .iter()
            .filter(|step| step.level == Level::Error)
            .count(),
        usize::from(case.failed_turn() || failover)
    );
    assert_eq!(tools.len(), 1);
    let step = &tools[0];
    assert_eq!(step.trace_id, trace.id);
    assert_eq!(step.name, "exec");
    let failed = cancelled || !case.approved() || case == Case::RestrictedError;
    assert_eq!(step.level == Level::Error, failed);
    if capture && case != Case::HookBlock {
        assert_eq!(step.input, Some(json!({"command":case.command()})));
    } else {
        assert!(step.input.is_none());
    }
    if cancelled {
        assert!(
            step.status_message
                .as_deref()
                .is_some_and(|s| s.contains("cancel"))
        );
        assert!(step.output.is_none());
        return Ok(());
    }
    if failed {
        assert_eq!(
            step.status_message.as_deref(),
            Some("tool execution failed")
        );
    }
    if !capture {
        assert!(step.output.is_none());
        return Ok(());
    }
    let output: Value = serde_json::from_str(
        step.output
            .as_ref()
            .and_then(Value::as_str)
            .context("missing tool envelope")?,
    )?;
    match case {
        Case::EarlyLimit => {
            assert_eq!(output["result"]["edited"], true);
            assert_eq!(output["result"]["api_key"], "[REDACTED]");
        },
        Case::Deny => assert_eq!(output, json!({"error":"denied by user"})),
        Case::RestrictedDeny => assert_eq!(output["error"], "blocked by hook: denied by user"),
        Case::HookBlock => assert_eq!(
            output["error"],
            "blocked by hook: blocked by fixture policy"
        ),
        Case::RestrictedError => assert_eq!(output["result"]["exit_code"], 7),
        Case::PathDenied => assert!(
            output["error"]
                .as_str()
                .is_some_and(|e| e.contains("fs_deny_paths"))
        ),
        _ => assert_eq!(output["result"]["stdout"], "gateway-approved"),
    }
    Ok(())
}

async fn cancel_at_approval() -> Result<()> {
    let root = tempfile::tempdir()?;
    moltis_config::set_config_dir(root.path().to_owned());
    moltis_config::set_data_dir(root.path().to_owned());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let backup = TcpListener::bind("127.0.0.1:0").await?;
    let (observed, mut hooks) = mpsc::unbounded_channel();
    let case = Case::Allow;
    let mut gateway = Gateway::new(
        &listener,
        &backup,
        Policy {
            decision: case,
            observed,
        },
        root.path(),
    )
    .await?;
    let mut approver = client(&gateway.state, scopes::APPROVALS).await?;
    let mut writer = client(&gateway.state, scopes::WRITE).await?;
    let (tx, mut posted) = mpsc::unbounded_channel::<endpoint::Request>();
    let (_reset, events) = observe();
    let drive = async {
        let params = json!({
            "text": INPUT, "_session_key": SESSION,
            "model":format!("{PROVIDER}::{MODEL}"), "active_tools":["exec"]
        });
        let response = gateway.rpc(scopes::WRITE, "chat.send", params).await;
        ensure!(response.ok, "send failed {:?}", response.error);
        let run = response.payload.context("missing run")?;
        let request = posted.recv().await.context("missing first request")?;
        loop {
            let frame: Value =
                serde_json::from_str(&writer.recv().await.context("writer closed")?)?;
            if frame["event"] == "chat" && frame["payload"]["state"] == "delta" {
                assert_eq!(frame["payload"]["text"], endpoint::FIRST);
                request
                    .release
                    .send(())
                    .map_err(|_| anyhow::anyhow!("provider disconnected"))?;
                break;
            }
        }
        let frame: Value = serde_json::from_str(&approver.recv().await.context("no approval")?)?;
        assert_eq!(frame["event"], "exec.approval.requested");
        assert_eq!(frame["payload"]["command"], case.command());
        let id = frame["payload"]["requestId"]
            .as_str()
            .context("missing approval ID")?;
        assert_eq!(gateway.approvals.pending_ids().await, [id]);
        let abort = gateway
            .rpc(scopes::WRITE, "chat.abort", json!({"runId":run["runId"]}))
            .await;
        assert_eq!(
            abort.payload.context("missing abort result")?["aborted"],
            true
        );
        loop {
            let frame: Value =
                serde_json::from_str(&writer.recv().await.context("writer closed")?)?;
            if frame["event"] != "chat" {
                continue;
            }
            match frame["payload"]["state"].as_str() {
                Some("aborted") => break,
                Some("error" | "final" | "retrying" | "tool_call_end") => {
                    anyhow::bail!("unexpected terminal frame {frame}")
                },
                _ => {},
            }
        }
        assert!(wait_for_active_turns(Duration::from_secs(2)).await);
        assert!(gateway.approvals.pending_ids().await.is_empty());
        // Even a stale response from an authorized client cannot resume this run.
        let stale = gateway
            .rpc(
                scopes::APPROVALS,
                "exec.approval.resolve",
                json!({"requestId":id,"decision":"approved","command":case.command()}),
            )
            .await;
        assert!(stale.ok, "idempotent resolution RPC failed");
        assert!(posted.try_recv().is_err());
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result = axum::serve(listener, endpoint::router(case,false,tx)).into_future() => anyhow::bail!("fixture stopped {result:?}"),
        result = drive => result?,
    }
    assert!(gateway.completed.try_recv().is_err());
    assert_eq!(hooks.try_recv()?, HookEvent::BeforeToolCall);
    assert!(hooks.try_recv().is_err());
    case.check_effect(root.path(), false)?;
    verify(events, case, true, true)
}

pub(super) async fn run() -> Result<()> {
    eprintln!("gateway sampled abort during approval");
    timeout(Duration::from_secs(12), cancel_at_approval())
        .await
        .context("stalled approval cancellation")??;
    for (case, capture) in [
        (Case::EarlyLimit, true),
        (Case::LateLimit, true),
        (Case::HookBlock, true),
        (Case::Deny, true),
        (Case::RestrictedDeny, true),
        (Case::RestrictedError, true),
        (Case::PathDenied, true),
        (Case::ToolOverflow, true),
        (Case::ToolEof, true),
        (Case::ToolUnavailable, true),
        (Case::Deny, false),
        (Case::EarlyLimit, false),
    ] {
        eprintln!("gateway sampled {case:?}, capture={capture}");
        let (_reset, events) = observe();
        timeout(Duration::from_secs(15), scenario(case, capture))
            .await
            .with_context(|| format!("sampled {case:?} stalled"))??;
        assert!(wait_for_active_turns(Duration::from_secs(2)).await);
        verify(events, case, capture, false)?;
    }
    Ok(())
}

#[tokio::test]
async fn stale_approval_cannot_remember_a_cancelled_command() -> Result<()> {
    use moltis_tools::approval::{ApprovalAction, ApprovalDecision};
    let manager = ApprovalManager::default();
    let command = "fixture-needs-permission";
    let (id, cancelled) = manager.create_request(command, Some(SESSION)).await;
    drop(cancelled);
    manager
        .resolve(&id, ApprovalDecision::Approved, Some(command))
        .await;
    assert_eq!(
        manager.check_command(command).await?,
        ApprovalAction::NeedsApproval
    );
    let (id, active) = manager.create_request(command, Some(SESSION)).await;
    manager
        .resolve(&id, ApprovalDecision::Approved, Some("untrusted"))
        .await;
    assert_eq!(active.await?, ApprovalDecision::Approved);
    assert_eq!(
        manager.check_command(command).await?,
        ApprovalAction::Proceed
    );
    assert_eq!(
        manager.check_command("untrusted").await?,
        ApprovalAction::NeedsApproval
    );
    Ok(())
}

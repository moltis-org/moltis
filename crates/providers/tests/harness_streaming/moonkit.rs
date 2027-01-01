//! Run the very same endpoint and tool through Moonkit's public host API.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use moonkit_harness::{Approval, Host, RunnerEvent as Event, ToolOutcome, Turn, run};

use super::*;

struct FixtureHost {
    events: mpsc::UnboundedSender<RunnerEvent>,
    tools: ToolRegistry,
    approvals: Mutex<std::collections::BTreeSet<String>>,
    finished: AtomicUsize,
}

#[async_trait::async_trait]
impl Host for FixtureHost {
    fn event(&self, event: Event) {
        let observation = match event {
            Event::TextDelta(text) => RunnerEvent::TextDelta(text),
            Event::ThinkingText(text) => RunnerEvent::ThinkingText(text),
            Event::ProgressText(text) => RunnerEvent::ProgressText(text),
            Event::ToolCallStart {
                id,
                name,
                arguments,
                metadata,
            } => RunnerEvent::ToolCallStart {
                id,
                name,
                arguments,
                metadata,
            },
            Event::ToolCallEnd {
                id,
                name,
                success,
                error,
                result,
            } => RunnerEvent::ToolCallEnd {
                id,
                name,
                success,
                error,
                result,
            },
            Event::ToolCallRejected { error, .. } => panic!("unexpected tool rejection: {error}"),
            Event::Finished(status) => {
                assert!(status.is_ok(), "{status:?}");
                self.finished.fetch_add(1, Ordering::Relaxed);
                return;
            },
            _ => return,
        };
        let _ = self.events.send(observation);
    }

    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }

    async fn approve(&self, call: &ToolCall) -> Approval {
        assert_eq!(call.name, "double");
        let value = match call.id.as_str() {
            "call_7" | "a" => 21,
            "b" => 32,
            _ => panic!("unexpected tool call"),
        };
        assert_eq!(call.arguments, json!({"value":value}));
        assert!(
            self.approvals
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(call.id.clone())
        );
        Approval::Allow
    }

    async fn execute(&self, call: &ToolCall) -> ToolOutcome {
        assert!(
            self.approvals
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&call.id)
        );
        let Some(tool) = self.tools.get(&call.name) else {
            return ToolOutcome::Failure("unexpected tool".into());
        };
        match tool.execute(call.arguments.clone()).await {
            Ok(value) => ToolOutcome::Success(value),
            Err(error) => ToolOutcome::Failure(error.to_string()),
        }
    }
}

pub(super) async fn turn(
    base_url: &str,
    tools: ToolRegistry,
    events: mpsc::UnboundedSender<RunnerEvent>,
) -> Result<Report> {
    let endpoint = moonkit_providers::Endpoint::new(INSTANCE, base_url, Some("fixture"))?;
    let models = endpoint.discover().await?;
    assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [
        MODEL
    ]);
    let provider = endpoint
        .model(&models[0].id)
        .with_tool_mode(moltis_config::ToolMode::Native);
    run_provider(provider, tools, events).await
}

pub(super) async fn run_provider(
    provider: moonkit_providers::Provider,
    tools: ToolRegistry,
    events: mpsc::UnboundedSender<RunnerEvent>,
) -> Result<Report> {
    let mut turn = Turn::new(Arc::new(provider), vec![
        ChatMessage::system("Use arithmetic."),
        ChatMessage::user("Double 21"),
    ]);
    turn.tools = tools.list_schemas();
    let host = FixtureHost {
        events,
        tools,
        approvals: Mutex::default(),
        finished: AtomicUsize::new(0),
    };
    let result = run(turn, &host).await?;
    assert_eq!(host.finished.load(Ordering::Relaxed), 1);
    assert!(
        host.approvals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    );
    assert_eq!(result.provider.provider, INSTANCE);
    assert_eq!(result.provider.model, MODEL);
    Ok(Report {
        text: result.text,
        iterations: result.iterations,
        tool_calls_made: result.tool_calls_made,
        request_usage: result.request_usage,
        usage: result.usage,
    })
}

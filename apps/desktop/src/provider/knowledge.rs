//! Only visible, completed text belongs in an export, never reasoning or tool output.
use {
    super::{connection::RuntimeCtx, state::ProviderState},
    crate::{
        data_conv::json_to_data,
        sessions::MAIN_SESSION,
        transcript::{Item, ItemKind},
    },
    moltis_client::{
        Connection, ManagedClient,
        api::Rpc,
        protocol::{
            chat_event::{ChatEvent, ChatEventKind},
            client_api::{events, methods},
            message::PersistedMessage,
        },
    },
    serde_json::{Value, json},
    sha2::{Digest, Sha256},
    std::{
        collections::HashMap,
        sync::{
            Arc, Mutex,
            atomic::{AtomicU64, Ordering},
        },
        time::Duration,
    },
    tokio::sync::{
        broadcast::{
            Receiver,
            error::{RecvError, TryRecvError},
        },
        watch,
    },
};

const LIVENESS_POLL: Duration = Duration::from_secs(30);
const RECONNECT_WAIT: Duration = Duration::from_secs(120);
const RECONNECT_POLL: Duration = Duration::from_millis(250);
const HISTORY_RETRY_DELAY: Duration = Duration::from_millis(250);

type RunKey = (String, String);

#[derive(Default)]
pub(crate) struct KnowledgeRuns {
    active: Arc<Mutex<HashMap<RunKey, (u64, watch::Sender<bool>)>>>,
    next_token: AtomicU64,
}

impl KnowledgeRuns {
    pub(crate) fn cancel(&self, from: &str, id: &Value) {
        let Some(key) = run_key(from, id) else {
            return;
        };
        if let Some((_, tx)) = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key)
        {
            let _ = tx.send(true);
        }
    }

    pub(crate) fn cancel_all(&self) {
        let senders: Vec<_> = {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            active.drain().map(|(_, (_, tx))| tx).collect()
        };
        for tx in senders {
            let _ = tx.send(true);
        }
    }

    pub(crate) fn send_prompt(&self, ctx: RuntimeCtx, from: &str, msg: &Value, prompt: &str) {
        let Some(reply_id) = msg.get("id").cloned() else {
            return;
        };
        let origin = ctx.host.origin();
        // Validate the reviewed connection and model under the same lock used to capture the client.
        let (generation, model, client) = {
            let guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.is_connected()
                || guard.demo
                || !matches_target(
                    msg,
                    guard.generation,
                    guard.data_epoch,
                    guard.active_model.as_deref(),
                )
            {
                let payload = json!({
                    "reply": reply_id,
                    "ok": false,
                    "error": "Server or model changed. Review again.",
                });
                ctx.host
                    .send_to_origin(origin, from, json_to_data(&payload));
                return;
            }
            (
                guard.generation,
                guard.active_model.clone(),
                ctx.live_client(),
            )
        };

        let Some(client) = client else {
            let payload = json!({
                "reply": reply_id,
                "ok": false,
                "error": "Not connected to a Moltis daemon",
            });
            ctx.host
                .send_to_origin(origin, from, json_to_data(&payload));
            return;
        };

        let session_key = crate::sessions::new_session_key();
        let params = send_params(prompt, &session_key, model.as_deref());
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let key = run_key(from, &reply_id);
        if let Some(ref key) = key {
            let previous = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key.clone(), (token, cancel_tx));
            if let Some((_, old)) = previous {
                let _ = old.send(true);
            }
        }

        let active = Arc::clone(&self.active);
        let to = from.to_string();
        tokio::spawn(async move {
            let outcome = run_streamed_prompt(
                &ctx,
                &client,
                generation,
                &session_key,
                params,
                &mut cancel_rx,
            )
            .await;

            if let Some(ref key) = key {
                let mut guard = active.lock().unwrap_or_else(|e| e.into_inner());
                if guard.get(key).is_some_and(|(id, _)| *id == token) {
                    guard.remove(key);
                }
            }

            let Some(result) = outcome else {
                return;
            };
            let payload = match result {
                Ok(text) => json!({ "reply": reply_id, "ok": true, "data": { "text": text } }),
                Err(error) => json!({ "reply": reply_id, "ok": false, "error": error }),
            };
            let guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.generation == generation {
                ctx.host.send_to_origin(origin, &to, json_to_data(&payload));
            }
        });
    }
}

fn run_key(from: &str, id: &Value) -> Option<RunKey> {
    if id.is_null() {
        return None;
    }
    let id_str = id
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| id.to_string());
    Some((from.to_string(), id_str))
}

pub(super) fn selected_model_label(state: &ProviderState) -> Option<String> {
    let model_id = state.active_model.as_deref()?;
    let models = state.models.as_deref().unwrap_or_default();
    Some(crate::models::message_model_label(models, model_id))
}

pub(super) fn review(state: &ProviderState) -> Value {
    let server = state
        .active
        .as_ref()
        .filter(|_| state.is_connected() && !state.demo);
    let model = server.and(state.active_model.as_deref());
    let model_label = server.and_then(|_| selected_model_label(state));
    json!({
        "reply": "knowledge-review",
        "server": server.map(|s| &s.name),
        "model": model,
        "model_label": model_label,
        "generation": state.generation,
        "epoch": state.data_epoch,
        "key": crate::sessions::new_session_key(),
    })
}

pub(super) fn matches_target(
    target: &Value,
    generation: u64,
    epoch: u64,
    active_model: Option<&str>,
) -> bool {
    target["generation"] == generation
        && target["epoch"] == epoch
        && target.get("model").and_then(Value::as_str) == active_model
}

pub(super) fn send_params(prompt: &str, session_key: &str, model: Option<&str>) -> Value {
    let mut params = json!({
        "text": prompt,
        "sessionKey": session_key,
        "_private_context": false,
        "_tool_policy": { "deny": ["*"] },
    });
    if let Some(model) = model {
        params["model"] = Value::String(model.to_string());
    }
    params
}

struct StreamCollector {
    session_key: String,
    run_id: Option<String>,
    streamed_text: String,
}

#[derive(Debug, PartialEq, Eq)]
enum StreamOutcome {
    Continue,
    Done(Result<String, String>),
}

impl StreamCollector {
    fn new(session_key: String, run_id: Option<String>) -> Self {
        Self {
            session_key,
            run_id,
            streamed_text: String::new(),
        }
    }

    fn apply(&mut self, event: &ChatEvent) -> StreamOutcome {
        if event.session_key != self.session_key {
            return StreamOutcome::Continue;
        }
        if let (Some(expected), Some(actual)) = (&self.run_id, &event.run_id)
            && expected != actual
        {
            return StreamOutcome::Continue;
        }
        match &event.kind {
            ChatEventKind::Delta { text } => {
                self.streamed_text.push_str(text);
                StreamOutcome::Continue
            },
            ChatEventKind::Final(final_ev) => {
                let text = if !final_ev.text.is_empty() {
                    final_ev.text.clone()
                } else {
                    self.streamed_text.clone()
                };
                if text.is_empty() {
                    StreamOutcome::Done(Err("No answer returned.".to_string()))
                } else {
                    StreamOutcome::Done(Ok(text))
                }
            },
            ChatEventKind::Error { error } => {
                StreamOutcome::Done(Err(error.display_text().to_string()))
            },
            ChatEventKind::Aborted { .. } => {
                StreamOutcome::Done(Err("Generation was cancelled.".to_string()))
            },
            _ => StreamOutcome::Continue,
        }
    }
}

fn extract_history_answer(messages: &[PersistedMessage]) -> Option<String> {
    messages.iter().rev().find_map(|msg| match msg {
        PersistedMessage::Assistant { content, .. } if !content.is_empty() => Some(content.clone()),
        _ => None,
    })
}

fn same_generation(ctx: &RuntimeCtx, generation: u64) -> bool {
    ctx.state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .generation
        == generation
}

async fn run_streamed_prompt(
    ctx: &RuntimeCtx,
    client: &ManagedClient,
    generation: u64,
    session_key: &str,
    params: Value,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Option<Result<String, String>> {
    let Some(mut connection) = client.connection().filter(|conn| !conn.is_closed()) else {
        return Some(Err("Not connected to a Moltis daemon".to_string()));
    };
    // Subscribe before sending so fast answers or errors cannot be missed.
    let mut events = connection.events();

    let start = tokio::select! {
        _ = cancel_rx.changed() => {
            let _ = client.chat_abort(session_key).await;
            return None;
        },
        res = connection.call(methods::CHAT_SEND, params) => res,
    };
    let start = match start {
        Ok(value) => value,
        Err(error) => return Some(Err(error.to_string())),
    };
    if start.get("rejected").and_then(Value::as_bool) == Some(true) {
        let reason = start
            .get("error")
            .and_then(Value::as_str)
            .or_else(|| start.get("reason").and_then(Value::as_str))
            .unwrap_or("Request was rejected by the gateway.");
        return Some(Err(reason.to_string()));
    }
    let run_id = start
        .get("runId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut collector = StreamCollector::new(session_key.to_string(), run_id);

    loop {
        if *cancel_rx.borrow() {
            let _ = client.chat_abort(session_key).await;
            return None;
        }
        let disconnected = tokio::select! {
            _ = cancel_rx.changed() => {
                let _ = client.chat_abort(session_key).await;
                return None;
            },
            _ = connection.closed() => true,
            recv = events.recv() => match recv {
                Ok(frame) if frame.event == events::CHAT => {
                    if let Some(payload) = frame.payload
                        && let Ok(chat_event) = serde_json::from_value::<ChatEvent>(payload)
                        && let StreamOutcome::Done(result) = collector.apply(&chat_event)
                    {
                        return Some(result);
                    }
                    false
                },
                Ok(_) => false,
                Err(RecvError::Lagged(_)) => {
                    match recover_outcome(client, session_key, &collector.streamed_text).await {
                        Ok(Some(text)) => return Some(Ok(text)),
                        Ok(None) => false,
                        Err(error) => return Some(Err(error)),
                    }
                },
                Err(RecvError::Closed) => true,
            },
            () = tokio::time::sleep(LIVENESS_POLL) => {
                if !same_generation(ctx, generation) {
                    return None;
                }
                match recover_outcome(client, session_key, &collector.streamed_text).await {
                    Ok(Some(text)) => return Some(Ok(text)),
                    Ok(None) => false,
                    Err(error) => return Some(Err(error)),
                }
            },
        };
        if disconnected {
            // Drain any buffered chat frames that arrived right before socket close.
            if let Some(result) = drain_buffered_events(&mut events, &mut collector) {
                return Some(result);
            }
            let reconnected =
                wait_for_reconnect(ctx, client, generation, cancel_rx, RECONNECT_WAIT).await?;
            connection = match reconnected {
                Ok(conn) => conn,
                Err(error) => return Some(Err(error)),
            };
            events = connection.events();
            match recover_outcome(client, session_key, &collector.streamed_text).await {
                Ok(Some(text)) => return Some(Ok(text)),
                Ok(None) => {},
                Err(error) => return Some(Err(error)),
            }
        }
    }
}

fn drain_buffered_events(
    events: &mut Receiver<moltis_client::protocol::EventFrame>,
    collector: &mut StreamCollector,
) -> Option<Result<String, String>> {
    loop {
        match events.try_recv() {
            Ok(frame) => {
                if frame.event == events::CHAT
                    && let Some(payload) = frame.payload
                    && let Ok(chat_event) = serde_json::from_value::<ChatEvent>(payload)
                    && let StreamOutcome::Done(result) = collector.apply(&chat_event)
                {
                    return Some(result);
                }
            },
            Err(TryRecvError::Lagged(_)) => continue,
            Err(TryRecvError::Empty | TryRecvError::Closed) => return None,
        }
    }
}

async fn wait_for_reconnect(
    ctx: &RuntimeCtx,
    client: &ManagedClient,
    generation: u64,
    cancel_rx: &mut watch::Receiver<bool>,
    max_wait: Duration,
) -> Option<Result<Connection, String>> {
    let deadline = tokio::time::Instant::now() + max_wait;
    loop {
        if *cancel_rx.borrow() || !same_generation(ctx, generation) {
            return None;
        }
        if let Some(conn) = client.connection().filter(|conn| !conn.is_closed()) {
            return Some(Ok(conn));
        }
        if tokio::time::Instant::now() >= deadline {
            return Some(Err(
                "Lost connection to the server while waiting for an answer.".to_string(),
            ));
        }
        tokio::select! {
            _ = cancel_rx.changed() => return None,
            () = tokio::time::sleep(RECONNECT_POLL) => {},
        }
    }
}

async fn recover_outcome(
    client: &ManagedClient,
    session_key: &str,
    streamed_text: &str,
) -> Result<Option<String>, String> {
    let peek = client
        .call("chat.peek", json!({ "sessionKey": session_key }))
        .await;
    match peek {
        Ok(value) if value.get("active").and_then(Value::as_bool) == Some(true) => Ok(None),
        Err(moltis_client::Error::Disconnected) => Ok(None),
        Ok(value) if value.get("active").and_then(Value::as_bool) == Some(false) => {
            if let Some(answer) = fetch_history_answer(client, session_key).await {
                return Ok(Some(answer));
            }
            // Allow one brief retry in case persistence finishes right as active flips false.
            tokio::time::sleep(HISTORY_RETRY_DELAY).await;
            if let Some(answer) = fetch_history_answer(client, session_key).await {
                return Ok(Some(answer));
            }
            if !streamed_text.is_empty() {
                return Ok(Some(streamed_text.to_string()));
            }
            Err("No answer returned.".to_string())
        },
        Ok(_) | Err(_) => {
            if let Some(answer) = fetch_history_answer(client, session_key).await {
                return Ok(Some(answer));
            }
            Ok(None)
        },
    }
}

async fn fetch_history_answer(client: &ManagedClient, session_key: &str) -> Option<String> {
    client
        .chat_history(session_key)
        .await
        .ok()
        .and_then(|messages| extract_history_answer(&messages))
}

fn conversation(items: &[Item]) -> String {
    items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::User { text } => Some(format!("## You\n\n{text}")),
            ItemKind::Assistant(answer)
                if !answer.streaming && !answer.aborted && !answer.text.is_empty() =>
            {
                Some(format!("## Moltis\n\n{}", answer.text))
            },
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

// Notes are portable. Never put server addresses or routable session keys in them.
fn source(server: &str, session: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(server.as_bytes());
    digest.update([0]);
    digest.update(session.as_bytes());
    format!("{:x}", digest.finalize())
}

fn profile(state: &ProviderState) -> Option<(&str, &str)> {
    if state.demo {
        return Some((super::demo::DEMO_SERVER_ID, "Demo Workspace"));
    }
    let server = state.active.as_ref()?;
    Some((&server.id, &server.name))
}

pub(super) fn resolve(state: &ProviderState, id: &str) -> Option<String> {
    let (server, _) = profile(state)?;
    state
        .sessions
        .entries()
        .iter()
        .find(|entry| source(server, &entry.key) == id)
        .map(|entry| entry.key.clone())
}

fn suggested_tags(text: &str) -> String {
    let mut tags = Vec::new();
    for tag in text
        .split_whitespace()
        .filter_map(|word| word.strip_prefix('#'))
    {
        let tag = tag.trim_end_matches([',', '.', ';', ':']);
        if tag.starts_with(|c: char| c.is_ascii_alphabetic())
            && tag.len() <= 40
            && tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && !tags.contains(&tag)
        {
            tags.push(tag);
            if tags.len() == 5 {
                break;
            }
        }
    }
    tags.join(", ")
}

pub(super) fn draft(state: &ProviderState, selected: Option<&str>) -> Option<Value> {
    let key = state.sessions.selected().unwrap_or(MAIN_SESSION);
    let items = state.transcripts.get(key)?.items();
    let reply = items.iter().rev().find_map(|item| match &item.kind {
        ItemKind::Assistant(answer)
            if !answer.streaming
                && !answer.aborted
                && !answer.text.is_empty()
                && selected.is_none_or(|text| text == answer.text) =>
        {
            Some(&answer.text)
        },
        _ => None,
    })?;
    let (server, name) = profile(state)?;
    let title = state
        .sessions
        .selected_entry()
        .and_then(|entry| entry.label.as_deref())
        .filter(|label| !label.is_empty())
        .or_else(|| reply.lines().find_map(|line| line.strip_prefix("# ")))
        .unwrap_or("Chat notes");
    Some(json!({
        "id": uuid::Uuid::new_v4().to_string(), "session": key,
        "generation": state.generation, "epoch": state.data_epoch,
        "model": state.active_model, "model_label": selected_model_label(state),
        "title": title, "tags": suggested_tags(reply), "server": name, "demo": state.demo, "source": source(server, key),
        "full": conversation(items), "single": reply, "mode": if selected.is_some() { "summary" } else { "full" },
        "created": time::OffsetDateTime::now_utc().date().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            provider::state::ConnectionPhase, servers::ServerProfile, transcript::AssistantMessage,
        },
        moltis_client::{
            Endpoint, TlsTrust,
            protocol::{
                chat_event::{ChatErrorInfo, ChatFinal},
                client_api::ModelEntry,
            },
        },
    };

    fn local_model() -> ModelEntry {
        ModelEntry {
            id: "ollama::qwen3:32b".into(),
            provider: "ollama".into(),
            display_name: Some("Qwen 3 32B (Local)".into()),
            supports_tools: true,
            supports_vision: false,
            supports_reasoning: false,
            preferred: true,
            recommended: false,
        }
    }

    #[test]
    fn knowledge_drafts_round_trip_on_the_original_profile() -> anyhow::Result<()> {
        let mut state = ProviderState::new(crate::mode::AppMode::RemoteAssistant);
        crate::provider::demo::seed_provider_state(&mut state);
        state.models = Some(vec![local_model()]);
        state.active_model = Some("ollama::qwen3:32b".into());
        let full = draft(&state, None).ok_or_else(|| anyhow::anyhow!("missing draft"))?;
        assert_eq!(full["mode"], "full");
        assert_eq!(full["server"], "Demo Workspace");
        assert_eq!(full["model"], "ollama::qwen3:32b");
        assert_eq!(full["model_label"], "Qwen 3 32B (Local)");
        let single = draft(&state, full["single"].as_str())
            .ok_or_else(|| anyhow::anyhow!("missing reply"))?;
        assert_eq!(single["mode"], "summary");
        assert!(draft(&state, Some("not an answer")).is_none());
        let id = full["source"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing source"))?;
        assert_eq!(resolve(&state, id).as_deref(), Some(MAIN_SESSION));
        state.demo = false;
        state.active = None;
        assert!(resolve(&state, id).is_none());
        Ok(())
    }

    #[test]
    fn knowledge_review_and_send_pin_connection_and_selected_model() -> anyhow::Result<()> {
        let mut state = ProviderState::new(crate::mode::AppMode::RemoteAssistant);
        let endpoint = Endpoint::parse("https://studio.example:13131", TlsTrust::System)?;
        state.active = Some(ServerProfile::direct("Studio", endpoint));
        state.phase = ConnectionPhase::Connected;
        state.generation = 7;
        state.data_epoch = 2;
        state.models = Some(vec![local_model()]);
        state.active_model = Some("ollama::qwen3:32b".into());

        let reviewed = review(&state);
        assert_eq!(reviewed["server"], "Studio");
        assert_eq!(reviewed["model"], "ollama::qwen3:32b");
        assert_eq!(reviewed["model_label"], "Qwen 3 32B (Local)");
        assert_eq!(reviewed["generation"], 7);
        assert_eq!(reviewed["epoch"], 2);

        assert!(matches_target(&reviewed, 7, 2, Some("ollama::qwen3:32b")));
        assert!(!matches_target(&reviewed, 8, 2, Some("ollama::qwen3:32b")));
        assert!(!matches_target(&reviewed, 7, 3, Some("ollama::qwen3:32b")));
        assert!(!matches_target(
            &reviewed,
            7,
            2,
            Some("anthropic::claude-sonnet")
        ));
        assert!(!matches_target(&reviewed, 7, 2, None));
        assert!(!matches_target(&Value::Null, 0, 0, None));

        let key1 = crate::sessions::new_session_key();
        let key2 = crate::sessions::new_session_key();
        let params = send_params("question", &key1, Some("ollama::qwen3:32b"));
        assert_eq!(params["model"], "ollama::qwen3:32b");
        assert_eq!(params["_private_context"], false);
        assert_eq!(params["_tool_policy"]["deny"], json!(["*"]));
        assert_ne!(params["sessionKey"], "main");
        assert_ne!(
            params["sessionKey"],
            send_params("question", &key2, None)["sessionKey"]
        );
        assert!(send_params("question", &key2, None).get("model").is_none());
        Ok(())
    }

    #[test]
    fn knowledge_stream_collector_filters_runs_and_accumulates_deltas() {
        let mut collector = StreamCollector::new("sess-1".into(), Some("run-1".into()));

        // Events for other sessions or runs are ignored.
        assert_eq!(
            collector.apply(&ChatEvent {
                session_key: "other".into(),
                run_id: Some("run-1".into()),
                seq: None,
                kind: ChatEventKind::Final(ChatFinal {
                    text: "wrong session".into(),
                    ..Default::default()
                }),
            }),
            StreamOutcome::Continue
        );
        assert_eq!(
            collector.apply(&ChatEvent {
                session_key: "sess-1".into(),
                run_id: Some("run-2".into()),
                seq: None,
                kind: ChatEventKind::Delta {
                    text: "wrong run".into(),
                },
            }),
            StreamOutcome::Continue
        );

        // Matching deltas accumulate and fall back when final text is empty.
        assert_eq!(
            collector.apply(&ChatEvent {
                session_key: "sess-1".into(),
                run_id: Some("run-1".into()),
                seq: None,
                kind: ChatEventKind::Delta {
                    text: "Part 1 ".into(),
                },
            }),
            StreamOutcome::Continue
        );
        assert_eq!(
            collector.apply(&ChatEvent {
                session_key: "sess-1".into(),
                run_id: Some("run-1".into()),
                seq: None,
                kind: ChatEventKind::Delta {
                    text: "Part 2".into(),
                },
            }),
            StreamOutcome::Continue
        );
        assert_eq!(
            collector.apply(&ChatEvent {
                session_key: "sess-1".into(),
                run_id: Some("run-1".into()),
                seq: None,
                kind: ChatEventKind::Final(ChatFinal::default()),
            }),
            StreamOutcome::Done(Ok("Part 1 Part 2".into()))
        );

        // Errors and aborts surface cleanly.
        let mut err_collector = StreamCollector::new("sess-2".into(), None);
        assert_eq!(
            err_collector.apply(&ChatEvent {
                session_key: "sess-2".into(),
                run_id: None,
                seq: None,
                kind: ChatEventKind::Error {
                    error: ChatErrorInfo {
                        detail: Some("provider overloaded".into()),
                        ..Default::default()
                    },
                },
            }),
            StreamOutcome::Done(Err("provider overloaded".into()))
        );
        assert_eq!(
            err_collector.apply(&ChatEvent {
                session_key: "sess-2".into(),
                run_id: None,
                seq: None,
                kind: ChatEventKind::Aborted {
                    partial_message: None,
                    message_index: None,
                },
            }),
            StreamOutcome::Done(Err("Generation was cancelled.".into()))
        );
    }

    #[test]
    fn knowledge_history_recovery_extracts_latest_nonempty_assistant_message() {
        let messages = vec![
            PersistedMessage::User {
                content: moltis_client::protocol::message::MessageContent::Text("prompt".into()),
                created_at: None,
                audio: None,
                documents: None,
                channel: None,
                seq: None,
                run_id: None,
            },
            PersistedMessage::Assistant {
                content: "Recovered slow summary".into(),
                created_at: None,
                model: Some("ollama::qwen3:32b".into()),
                provider: Some("ollama".into()),
                input_tokens: None,
                output_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                duration_ms: None,
                request_input_tokens: None,
                request_output_tokens: None,
                request_cache_read_tokens: None,
                request_cache_write_tokens: None,
                tool_calls: None,
                reasoning: None,
                llm_api_response: None,
                audio: None,
                seq: None,
                run_id: None,
            },
        ];
        assert_eq!(
            extract_history_answer(&messages).as_deref(),
            Some("Recovered slow summary")
        );
        assert_eq!(extract_history_answer(&[]), None);
    }

    #[test]
    fn knowledge_drain_recovers_buffered_final_after_lag() {
        let (tx, mut rx) = tokio::sync::broadcast::channel(2);
        let noise = moltis_client::protocol::EventFrame {
            r#type: "event".into(),
            event: "tick".into(),
            payload: None,
            seq: None,
            state_version: None,
            stream: None,
            done: None,
            channel: None,
        };
        let _ = tx.send(noise.clone());
        let _ = tx.send(noise.clone());
        let _ = tx.send(noise);
        let _ = tx.send(moltis_client::protocol::EventFrame {
            r#type: "event".into(),
            event: events::CHAT.into(),
            payload: Some(json!({
                "sessionKey": "sess-lag",
                "runId": "run-lag",
                "state": "final",
                "text": "Buffered answer"
            })),
            seq: None,
            state_version: None,
            stream: None,
            done: None,
            channel: None,
        });
        let mut collector = StreamCollector::new("sess-lag".into(), Some("run-lag".into()));
        assert_eq!(
            drain_buffered_events(&mut rx, &mut collector),
            Some(Ok("Buffered answer".into()))
        );
    }

    #[test]
    fn knowledge_export_filters_private_and_incomplete_rows() {
        let answer = |streaming, aborted| Item {
            id: 1,
            kind: ItemKind::Assistant(AssistantMessage {
                target: None,
                text: "**answer**".into(),
                reasoning: Some("private".into()),
                model: None,
                usage: None,
                streaming,
                aborted,
            }),
        };
        let items = [
            Item {
                id: 0,
                kind: ItemKind::User {
                    text: "question?".into(),
                },
            },
            answer(false, false),
            answer(true, false),
            answer(false, true),
            Item {
                id: 4,
                kind: ItemKind::Error {
                    message: "sensitive".into(),
                },
            },
        ];
        assert_eq!(
            conversation(&items),
            "## You\n\nquestion?\n\n## Moltis\n\n**answer**"
        );
        assert_eq!(
            suggested_tags("# Heading #search, #local-first #12 #search."),
            "search, local-first"
        );
        assert_ne!(source("local", "main"), source("remote", "main"));
        assert_ne!(source("a", "bc"), source("ab", "c"));
    }
}

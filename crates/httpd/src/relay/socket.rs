//! Relay connections do not participate in generic RPC dispatch, node
//! registration or wildcard subscriptions, regardless of protocol version.
use std::sync::Arc;

use {
    moltis_gateway::services::ServiceResult,
    moltis_protocol::{ErrorShape, error_codes},
};

use {
    axum::extract::ws::{Message, WebSocket},
    futures::{StreamExt, stream::SplitStream},
    moltis_gateway::{
        pairing::relay::RelayAccess,
        state::{ConnectedClient, GatewayState, RelaySelection},
    },
    moltis_protocol::{Features, GatewayFrame, MAX_PAYLOAD_BYTES, ResponseFrame},
    serde_json::{Value, json},
    tokio::sync::mpsc,
};

use crate::relay::{Operator, SessionView, chat_key, denied, eligible, private_session, turn};

pub(crate) fn features(access: RelayAccess, node: bool) -> Features {
    let mut result = Features {
        methods: Vec::new(),
        events: Vec::new(),
    };
    if !node {
        result.methods.extend(
            [
                "sessions.switch",
                "chat.history",
                "chat.peek",
                "chat.abort",
                "chat.send",
            ]
            .map(String::from),
        );
        result.events.push("chat".into());
        if access == RelayAccess::ChatAndApprovals {
            result
                .methods
                .extend(["exec.approval.request", "exec.approval.resolve"].map(String::from));
            result
                .events
                .extend(["exec.approval.requested", "exec.approval.resolved"].map(String::from));
        }
    }
    result
}

pub(crate) async fn serve(
    state: &Arc<GatewayState>,
    mut client: ConnectedClient,
    socket: &mut SplitStream<WebSocket>,
    operator: Option<Operator>,
) {
    let conn = client.conn_id.clone();
    let sender = client.sender.clone();
    let (filtered, mut events) = mpsc::channel(128);
    let mut selected = None;
    let mut allowed = Vec::new();
    if let Some(operator) = operator {
        allowed = features(operator.access, false).events;
        client.connect_params.auth = None;
        client.subscriptions = Some(allowed.iter().cloned().collect());
        client.sender = filtered;
        state.register_client(client).await;
    }
    loop {
        tokio::select! {
            Some(frame) = events.recv(), if operator.is_some() => {
                // Direct sends can bypass broadcast subscription checks.
                let Some(key) = selected.as_deref() else { continue };
                let Some(frame) = event_frame(&frame, key, &allowed) else { continue };
                if private_session(state, key).await && sender.send(frame).await.is_err() {
                    return;
                }
            }
            message = socket.next() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) if text.len() <= MAX_PAYLOAD_BYTES => text,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => return,
                };
                let Ok(GatewayFrame::Request(request)) = serde_json::from_str(&text) else { continue };
                let result = match operator {
                    Some(grant) if request.channel.is_none() => {
                        dispatch(state, &conn, grant, &mut selected, &request.method, request.params.unwrap_or_default()).await
                    }
                    _ => None,
                };
                let response = match result {
                    Some(Ok(payload)) => ResponseFrame::ok(&request.id, payload),
                    Some(Err(_)) => ResponseFrame::err(&request.id, ErrorShape::new(error_codes::UNAVAILABLE, "chat service unavailable")),
                    None => denied(&request.id),
                };
                let Ok(frame) = serde_json::to_string(&response) else { return };
                if sender.send(frame).await.is_err() { return; }
            }
        }
    }
}

async fn dispatch(
    state: &GatewayState,
    conn: &str,
    grant: Operator,
    selected: &mut Option<String>,
    method: &str,
    params: Value,
) -> Option<ServiceResult> {
    let fields = params.as_object()?;
    if method == "sessions.switch" && fields.len() == 1 {
        let key = params["key"].as_str()?;
        let metadata = state.services.session_metadata.as_ref()?;
        if !chat_key(key)
            || match metadata.get(key).await {
                Some(entry) => !eligible(&entry),
                None => {
                    key != "main"
                        && uuid::Uuid::try_parse(key.strip_prefix("session:").unwrap_or(key))
                            .is_err()
                },
            }
        {
            return None;
        }
        let snapshot = state
            .services
            .session
            .resolve(json!({"key":key}))
            .await
            .ok()?;
        let entry = metadata.get(key).await.filter(eligible)?;
        let replying = state
            .chat()
            .active_session_keys()
            .await
            .iter()
            .any(|k| k == key);
        let mut registry = state.client_registry.write().await;
        registry.clients.get_mut(conn)?.session_filter = Some(key.to_owned());
        registry
            .active_sessions
            .insert(conn.to_owned(), key.to_owned());
        registry
            .relay_operators
            .insert(conn.to_owned(), RelaySelection {
                key_id: grant.key_id,
                uploads: Default::default(),
            });
        *selected = Some(key.to_owned());
        drop(registry);
        return Some(Ok(
            json!({"entry": SessionView::from(entry), "history": transcript(&snapshot["history"]), "replying": replying}),
        ));
    }
    let key = selected.as_deref()?;
    if !private_session(state, key).await {
        return None;
    }
    if method == "exec.approval.resolve"
        && fields.len() == 2
        && grant.access == RelayAccess::ChatAndApprovals
    {
        let id = params["requestId"].as_str()?;
        if !matches!(params["decision"].as_str(), Some("approved" | "denied")) {
            return None;
        }
        let approvals = &state.services.exec_approval;
        // The manager issues unique IDs. Require a live pending request in
        // this session, never a caller-provided command or session assertion.
        let pending = approvals.request(json!({"sessionKey":key})).await.ok()?;
        pending["requests"]
            .as_array()?
            .iter()
            .find(|r| r["id"] == id && r["session_key"] == key)?;
        return Some(approvals.resolve(params).await);
    }
    if params["sessionKey"].as_str()? != key {
        return None;
    }
    if method == "chat.send" {
        let turn = turn::prepare(state, key, conn, params).await?;
        return Some(state.chat().send(turn).await.and_then(send_receipt));
    }
    if fields.len() != 1 {
        return None;
    }
    match method {
        "chat.history" => Some(
            state
                .chat()
                .history(params)
                .await
                .map(|history| transcript(&history)),
        ),
        "chat.peek" => Some(
            state
                .chat()
                .peek(params)
                .await
                .map(|p| json!({"active":p["active"], "sessionKey":key})),
        ),
        "chat.abort" => Some(state.chat().abort(params).await),
        "exec.approval.request" if grant.access == RelayAccess::ChatAndApprovals => {
            Some(state.services.exec_approval.request(params).await)
        },
        _ => None,
    }
}

// A successful RPC can still carry a policy rejection. Never forward the
// host's hook reason or treat an unfamiliar service response as acceptance.
fn send_receipt(payload: Value) -> ServiceResult {
    match (
        payload["ok"].as_bool(),
        payload.get("rejected"),
        payload.get("queued"),
        payload["runId"].as_str(),
        payload["mode"].as_str(),
    ) {
        (Some(false), Some(Value::Bool(true)), ..) => Ok(json!({
            "ok":false, "rejected":true, "reason":"Message rejected",
        })),
        (Some(true), None, None, Some(run), None) => Ok(json!({"ok":true, "runId":run})),
        (Some(true), None, Some(Value::Bool(true)), None, Some(mode)) => {
            Ok(json!({"ok":true, "queued":true, "mode":mode}))
        },
        _ => Err("invalid chat receipt".into()),
    }
}

fn event_frame(frame: &str, key: &str, allowed: &[String]) -> Option<String> {
    let GatewayFrame::Event(event) = serde_json::from_str(frame).ok()? else {
        return None;
    };
    let payload = event.payload?;
    if event.channel.is_some() || !allowed.contains(&event.event) || payload["sessionKey"] != key {
        return None;
    }
    // Never forward raw tool inputs, command output or provider error details.
    let mut view = json!({"sessionKey": key});
    if event.event == "chat" {
        let state = payload["state"].as_str()?;
        match state {
            "delta" | "final" | "user_message" => view["text"] = json!(payload["text"].as_str()),
            "aborted" | "session_cleared" | "thinking" | "thinking_done" | "retrying" => {},
            "error" => view["message"] = json!("chat failed"),
            _ => return None,
        }
        view["runId"] = json!(payload["runId"].as_str());
        view["state"] = json!(state);
    } else {
        // Both clients refresh the scoped pending list on an approval signal.
        view["requestId"] = json!(payload["requestId"].as_str()?);
    }
    serde_json::to_string(
        &json!({"type":"event","event":event.event,"seq":event.seq,"payload":view}),
    )
    .ok()
}

fn transcript(history: &Value) -> Value {
    Value::Array(history.as_array().into_iter().flatten().filter_map(|message| {
        let role = message["role"].as_str()?;
        if !matches!(role, "user" | "assistant") { return None; }
        let content = match &message["content"] {
            Value::String(text) => json!(text),
            Value::Array(parts) => Value::Array(parts.iter().filter_map(|part| match part["type"].as_str()? {
                "text" => Some(json!({"type":"text","text":part["text"].as_str()?})),
                "image_url" => Some(json!({"type":"image_url"})),
                _ => None,
            }).collect()),
            _ => return None,
        };
        let documents = message["documents"].as_array().into_iter().flatten()
            .filter_map(|doc| Some(json!({"display_name":doc["display_name"].as_str()?}))).collect::<Vec<_>>();
        Some(json!({"role":role,"content":content,"documents":documents,"run_id":message["run_id"].as_str()}))
    }).collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::relay::socket::send_receipt;

    #[test]
    fn relay_send_receipt_exposes_only_known_outcomes() {
        for receipt in [
            json!({"ok":true,"runId":"run"}),
            json!({"ok":true,"queued":true,"mode":"followup"}),
        ] {
            let mut raw = receipt.clone();
            raw["internal"] = json!("private");
            assert_eq!(send_receipt(raw).ok(), Some(receipt));
        }
        for invalid in [
            json!({"ok":false,"reason":"private"}),
            json!({"ok":true,"rejected":true,"runId":"run"}),
            json!({"ok":true,"queued":true}),
            json!({"ok":true,"rejected":"true","runId":"run"}),
            json!({"runId":"run"}),
        ] {
            assert!(send_receipt(invalid).is_err());
        }
    }
}

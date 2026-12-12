//! Seed transcripts, sessions, models, approvals, and simulated streaming chat
//! turns for Demo Mode.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use {
    moltis_client::protocol::{
        chat_event::{ChatEvent, ChatEventKind, ChatFinal},
        client_api::{
            AgentIdentity, ContextTokenUsage, ExecApprovalRequest, ModelEntry, SessionEntry,
        },
    },
    moonframe::Handle,
    serde_json::json,
};

use crate::{provider::state::ProviderState, sessions::MAIN_SESSION};

pub(super) fn demo_event(
    session_key: &str,
    run_id: Option<&str>,
    kind: ChatEventKind,
) -> ChatEvent {
    ChatEvent {
        session_key: session_key.into(),
        run_id: run_id.map(Into::into),
        seq: None,
        kind,
    }
}

/// Populate `ProviderState` with rich Demo Mode sessions, transcripts,
/// models, token context, identity, and one pending command approval.
pub fn seed_provider_state(state: &mut ProviderState) {
    let now = time::OffsetDateTime::now_utc();
    let updated_at = |age: time::Duration| {
        let timestamp = now.saturating_sub(age) - time::OffsetDateTime::UNIX_EPOCH;
        u64::try_from(timestamp.whole_milliseconds()).unwrap_or_default()
    };

    state.reset_for_server_switch();
    state.demo = true;
    state.phase = crate::provider::state::ConnectionPhase::Connected;
    state.connected_once = true;
    state.daemon_version = Some("demo-2026.12".into());
    state.identity = Some(AgentIdentity {
        name: "Moltis".into(),
        emoji: Some("🐙".into()),
        user_name: Some("Alex".into()),
    });
    state.models = Some(vec![
        ModelEntry {
            id: "claude-sonnet-4-5".into(),
            provider: "anthropic".into(),
            display_name: Some("Claude Sonnet 4.5".into()),
            supports_tools: true,
            supports_vision: true,
            supports_reasoning: true,
            preferred: true,
            recommended: true,
        },
        ModelEntry {
            id: "claude-opus-4-5".into(),
            provider: "anthropic".into(),
            display_name: Some("Claude Opus 4.5".into()),
            supports_tools: true,
            supports_vision: true,
            supports_reasoning: true,
            ..ModelEntry::default()
        },
        ModelEntry {
            id: "gpt-5.2".into(),
            provider: "openai".into(),
            display_name: Some("GPT-5.2".into()),
            supports_tools: true,
            supports_vision: true,
            supports_reasoning: true,
            ..ModelEntry::default()
        },
        ModelEntry {
            id: "llama-3.3-70b-local".into(),
            provider: "ollama".into(),
            display_name: Some("Llama 3.3 70B (Local)".into()),
            supports_tools: true,
            ..ModelEntry::default()
        },
    ]);
    state.active_model = Some("claude-sonnet-4-5".into());

    let sessions = vec![
        SessionEntry {
            key: MAIN_SESSION.into(),
            label: Some("Moonframe Desktop Walkthrough".into()),
            preview: Some("Here's the architecture summary and a pending sandbox command…".into()),
            updated_at: updated_at(time::Duration::minutes(1)),
            message_count: 4,
            last_seen_message_count: 4,
            model: Some("claude-sonnet-4-5".into()),
            agent_id: Some("main".into()),
            ..SessionEntry::default()
        },
        SessionEntry {
            key: "demo:rust-review".into(),
            label: Some("Audit TLS Pinning & Keychain".into()),
            preview: Some("All 56 unit tests pass with zero unwrap() calls.".into()),
            updated_at: updated_at(time::Duration::hours(2)),
            message_count: 2,
            last_seen_message_count: 2,
            model: Some("claude-opus-4-5".into()),
            agent_id: Some("reviewer".into()),
            ..SessionEntry::default()
        },
        SessionEntry {
            key: "demo:morning-brief".into(),
            label: Some("Morning Engineering Digest".into()),
            preview: Some("4 PRs ready for review, 0 failed cron jobs overnight.".into()),
            updated_at: updated_at(time::Duration::hours(5)),
            message_count: 2,
            last_seen_message_count: 2,
            model: Some("claude-sonnet-4-5".into()),
            agent_id: Some("main".into()),
            ..SessionEntry::default()
        },
        SessionEntry {
            key: "demo:homelab".into(),
            label: Some("Homelab Tailscale Migration".into()),
            preview: Some("pi-gateway.lan reachable on Tailscale MagicDNS.".into()),
            updated_at: updated_at(time::Duration::days(2)),
            message_count: 2,
            last_seen_message_count: 2,
            model: Some("gpt-5.2".into()),
            agent_id: Some("ops".into()),
            ..SessionEntry::default()
        },
    ];
    state.sessions.replace(sessions);
    state.sessions.select(MAIN_SESSION);

    seed_main_transcript(state);
    seed_secondary_transcript(
        state,
        "demo:rust-review",
        "Review apps/desktop/src/keychain.rs and provider/connection.rs for panic safety.",
        "Checked both modules:\n\n- **Zero `.unwrap()` / `.expect()`** in production paths — locks recover via `.unwrap_or_else(|e| e.into_inner())`.\n- **TOFU pinning** rejects changed SHA-256 fingerprints before sending credentials.\n- **Secret hygiene**: API keys stay wrapped in `SecretString` until the Authorization header.",
        "claude-opus-4-5",
        18_400,
    );
    seed_secondary_transcript(
        state,
        "demo:morning-brief",
        "Give me today's engineering digest.",
        "### Today's Digest\n\n- **CI**: `main` is green across Linux & macOS.\n- **Channels**: Telegram (`@moltis_demo_bot`) and Discord (`eng-guild`) connected; 2 pending OTP senders awaiting approval in **Channels**.\n- **Crons**: `Morning Engineering Digest` ran at 08:00 (4.2s, ok).",
        "claude-sonnet-4-5",
        9_120,
    );
    seed_secondary_transcript(
        state,
        "demo:homelab",
        "Verify pi-gateway.lan reachability over Tailscale.",
        "`pi-gateway.lan` responded in `11ms` over Tailscale. Daemon version `20261206.01` matches your local bundle.",
        "gpt-5.2",
        12_650,
    );

    // Seed 1 pending command approval so the user can try inline approval,
    // the cross-page approval banner, and the macOS Dock badge.
    state.approvals = vec![ExecApprovalRequest {
        request_id: "demo-appr-1".into(),
        command: "docker system prune --filter \"label=moltis-sandbox\" -f".into(),
        session_key: Some(MAIN_SESSION.into()),
    }];
}

/// Spawn a realistic simulated streaming chat turn in Demo Mode.
pub fn spawn_demo_chat_turn(
    state: Arc<Mutex<ProviderState>>,
    host: Handle,
    generation: u64,
    chat_key: String,
    prompt: String,
) {
    tokio::spawn(async move {
        let (model, run_id) = {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.demo || guard.generation != generation {
                return;
            }
            guard.seq += 1;
            let run_id = format!("demo-run-{}", guard.seq);
            let model = guard
                .active_model
                .clone()
                .unwrap_or_else(|| "claude-sonnet-4-5".into());
            let user_ev = demo_event(&chat_key, None, ChatEventKind::UserMessage {
                text: prompt.clone(),
            });
            guard.transcripts.apply(&user_ev);
            guard.sessions.apply_chat_event(&user_ev);
            let think_ev = demo_event(&chat_key, Some(&run_id), ChatEventKind::Thinking);
            guard.transcripts.apply(&think_ev);
            guard.sessions.apply_chat_event(&think_ev);
            host.publish_json(&guard.snapshot());
            (model, run_id)
        };

        tokio::time::sleep(Duration::from_millis(260)).await;
        apply_live_and_publish(
            &state,
            &host,
            generation,
            demo_event(&chat_key, Some(&run_id), ChatEventKind::ThinkingText {
                text: format!(
                    "Analyzing request in Demo Mode: \"{prompt}\". Checking workspace tools and formulating response."
                ),
            }),
        );

        tokio::time::sleep(Duration::from_millis(280)).await;
        let tool_id = format!("call-{run_id}");
        apply_live_and_publish(
            &state,
            &host,
            generation,
            demo_event(&chat_key, Some(&run_id), ChatEventKind::ToolCallStart {
                tool_call_id: tool_id.clone(),
                tool_name: "exec".into(),
                arguments: Some(json!({ "command": "moltis status --json" })),
                execution_mode: Some("sandbox".into()),
            }),
        );

        tokio::time::sleep(Duration::from_millis(340)).await;
        apply_live_and_publish(
            &state,
            &host,
            generation,
            demo_event(&chat_key, Some(&run_id), ChatEventKind::ToolCallEnd {
                tool_call_id: tool_id,
                tool_name: "exec".into(),
                success: true,
                result: Some(json!({
                    "stdout": "{\n  \"mode\": \"demo\",\n  \"channels_connected\": 2,\n  \"mcp_servers\": 2,\n  \"sandbox\": \"healthy\"\n}\n"
                })),
                error: None,
            }),
        );

        // Trigger a live command approval card if the prompt mentions approval/deploy/delete.
        let lower = prompt.to_ascii_lowercase();
        if lower.contains("approv") || lower.contains("deploy") || lower.contains("delete") {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.demo || guard.generation != generation {
                return;
            }
            let req_id = format!("demo-appr-{}", guard.seq);
            guard.approvals.push(ExecApprovalRequest {
                request_id: req_id,
                command: format!("moltis deploy --confirm \"{prompt}\""),
                session_key: Some(chat_key.clone()),
            });
            host.publish_json(&guard.snapshot());
        }

        let reply = format!(
            "Running in **Demo Mode** — here is a simulated streaming response to:\n\n> {prompt}\n\n```rust\n// Everything in this workspace is interactive!\n// Try typing \"deploy\" or \"approval\" to trigger a live command approval.\nlet status = \"ok\";\n```\n\nYou can also explore **Agents**, **Channels**, **LLMs & Models**, **Monitoring**, and **Settings** in the sidebar without starting a `moltis` daemon."
        );
        for chunk in reply.as_bytes().chunks(36) {
            let text = String::from_utf8_lossy(chunk).into_owned();
            apply_live_and_publish(
                &state,
                &host,
                generation,
                demo_event(&chat_key, Some(&run_id), ChatEventKind::Delta { text }),
            );
            tokio::time::sleep(Duration::from_millis(28)).await;
        }

        apply_live_and_publish(
            &state,
            &host,
            generation,
            demo_event(
                &chat_key,
                Some(&run_id),
                ChatEventKind::Final(ChatFinal {
                    text: reply,
                    model,
                    provider: "demo".into(),
                    input_tokens: 1_240,
                    output_tokens: 96,
                    duration_ms: 1_420,
                    ..ChatFinal::default()
                }),
            ),
        );
    });
}

fn apply_live_and_publish(
    state: &Arc<Mutex<ProviderState>>,
    host: &Handle,
    generation: u64,
    event: ChatEvent,
) {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if !guard.demo || guard.generation != generation {
        return;
    }
    guard.transcripts.apply(&event);
    guard.sessions.apply_chat_event(&event);
    host.publish_json(&guard.snapshot());
}

fn seed_main_transcript(state: &mut ProviderState) {
    state.transcripts.insert_draft(MAIN_SESSION);
    let events = [
        demo_event(MAIN_SESSION, None, ChatEventKind::UserMessage {
            text: "Show me how Moltis Desktop is wired up and check if any sandbox containers need cleanup.".into(),
        }),
        demo_event(MAIN_SESSION, Some("seed-1"), ChatEventKind::ThinkingText {
            text: "Inspecting local daemon architecture and running sandbox containers in Demo Mode.".into(),
        }),
        demo_event(MAIN_SESSION, Some("seed-1"), ChatEventKind::ToolCallStart {
            tool_call_id: "seed-tool-1".into(),
            tool_name: "exec".into(),
            arguments: Some(json!({ "command": "moltis sandbox list --json" })),
            execution_mode: Some("sandbox".into()),
        }),
        demo_event(MAIN_SESSION, Some("seed-1"), ChatEventKind::ToolCallEnd {
            tool_call_id: "seed-tool-1".into(),
            tool_name: "exec".into(),
            success: true,
            result: Some(json!({
                "stdout": "NAME                  IMAGE                     STATUS    MEM\nmoltis-sandbox-rust   moltis/sandbox:rust-1.99  running   412MB\nmoltis-sandbox-py     moltis/sandbox:py313      exited    0MB\n"
            })),
            error: None,
        }),
        demo_event(
            MAIN_SESSION,
            Some("seed-1"),
            ChatEventKind::Final(ChatFinal {
                text: "Welcome to **Moltis Desktop (Demo Mode)**!\n\n- **Persistent Background Daemon**: Locally, the app talks to your independent `moltis` service over WebSocket RPC v4 + REST so quitting the app never stops your channels or cron jobs.\n- **Sandbox Status**: `moltis-sandbox-rust` is active (`412 MB`) and 1 exited Python container can be pruned.\n\nI queued a cleanup approval card below so you can try approving or denying it (or switch to another page to see the cross-page approval banner & Dock badge!). Send any message below to test streaming replies.".into(),
                model: "claude-sonnet-4-5".into(),
                provider: "anthropic".into(),
                input_tokens: 14_200,
                output_tokens: 148,
                duration_ms: 1_840,
                ..ChatFinal::default()
            }),
        ),
    ];
    for ev in &events {
        state.transcripts.apply(ev);
    }
    state
        .contexts
        .insert(MAIN_SESSION.into(), ContextTokenUsage {
            current_total: 24_800,
            context_window: 200_000,
            ..ContextTokenUsage::default()
        });
}

fn seed_secondary_transcript(
    state: &mut ProviderState,
    key: &str,
    user_text: &str,
    assistant_text: &str,
    model: &str,
    tokens: u32,
) {
    state.transcripts.insert_draft(key);
    let run_id = format!("seed-{key}");
    state
        .transcripts
        .apply(&demo_event(key, None, ChatEventKind::UserMessage {
            text: user_text.into(),
        }));
    state.transcripts.apply(&demo_event(
        key,
        Some(&run_id),
        ChatEventKind::Final(ChatFinal {
            text: assistant_text.into(),
            model: model.into(),
            provider: "anthropic".into(),
            input_tokens: tokens,
            output_tokens: 112,
            duration_ms: 1_150,
            ..ChatFinal::default()
        }),
    ));
    state.contexts.insert(key.into(), ContextTokenUsage {
        current_total: u64::from(tokens),
        context_window: 200_000,
        ..ContextTokenUsage::default()
    });
}

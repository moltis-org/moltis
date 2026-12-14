//! Projects Moltis session state ([`Transcript`], approvals, models, context)
//! into the view schema consumed by Moonframe's `agent-chat` component
//! (`tool-group`, `chat-working`, `chat-waiting`, `chat-markdown`, `thinking`).

use {
    moltis_protocol::client_api::{
        AgentIdentity, ContextTokenUsage, ExecApprovalRequest, ModelEntry,
    },
    serde::Serialize,
};

use crate::transcript::{ItemKind, RunState, ToolCall, ToolStatus, Transcript, Usage};

/// Bytes returned per page when the user expands a tool's output.
const OUTPUT_PAGE_BYTES: usize = 8_000;

/// Built-in slash commands offered in the composer completion menu.
const SLASH_COMMANDS: &[(&str, &str)] = &[
    ("new", "Start a new chat session"),
    ("clear", "Clear messages in this session"),
    ("compact", "Compact the conversation context"),
    ("abort", "Stop the current reply"),
    ("context", "Refresh token and context usage"),
    ("models", "Refresh available models"),
];

/// Top-level chat wrapper expected by Moonframe's `agent-chat` `view` prop.
#[derive(Debug, Clone, Serialize)]
pub struct AgentChatProjection {
    pub id: String,
    /// `"live"`, `"starting"`, `"reconnecting"`, `"ended"`, `"failed"`.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub view: ChatViewData,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatViewData {
    pub agent: String,
    /// `"starting"`, `"idle"`, `"working"`, `"failed"`, `"exited"`.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub accepts: bool,
    pub rows: Vec<RowView>,
    pub hidden: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<PickerView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<PickerView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<UsageView>,
    pub permissions: Vec<PermissionView>,
    pub queue: Vec<serde_json::Value>,
    pub activities: Vec<serde_json::Value>,
    pub commands: Vec<CommandView>,
    pub auto_accept: bool,
    pub can_steer: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum RowView {
    User {
        key: String,
        text: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        files: Vec<String>,
        context: bool,
    },
    Answer {
        key: String,
        text: crate::rich_reply::Reply,
        streaming: bool,
    },
    Thought {
        key: String,
        text: String,
        gist: String,
        streaming: bool,
    },
    Tools(ToolGroupView),
    Notice {
        key: String,
        level: &'static str,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        details: Option<String>,
    },
    Turn {
        key: String,
        end: &'static str,
        duration_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        tokens: Option<u64>,
        text: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolGroupView {
    pub key: String,
    pub title: String,
    pub status: &'static str,
    pub live: bool,
    pub count: usize,
    pub failed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    pub files: Vec<serde_json::Value>,
    pub more: usize,
    pub items: Vec<ToolItemView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum ToolItemView {
    Tool(ToolCallView),
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolCallView {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_key: Option<String>,
    pub kind: &'static str,
    pub title: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub files: Vec<serde_json::Value>,
    pub steps: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PickerView {
    pub id: String,
    pub name: String,
    pub send: &'static str,
    pub kind: &'static str,
    pub current: String,
    pub current_name: String,
    pub choices: Vec<ChoiceView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChoiceView {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageView {
    pub used: u64,
    pub size: u64,
    pub percent: u8,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PermissionView {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    pub options: Vec<PermissionOptionView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PermissionOptionView {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: &'static str,
    pub allows: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandView {
    pub name: &'static str,
    pub description: &'static str,
}

/// Inputs required to build one session's `agent-chat` projection.
pub struct ProjectInput<'a> {
    pub generation: u64,
    pub epoch: u64,
    pub feedback: bool,
    pub voice: bool,
    pub player_error: Option<&'static str>,
    pub session_key: &'a str,
    pub connected: bool,
    pub reconnecting: bool,
    pub transcript: Option<&'a Transcript>,
    pub models: &'a [ModelEntry],
    pub active_model: Option<&'a str>,
    pub context: Option<ContextTokenUsage>,
    pub identity: Option<&'a AgentIdentity>,
    pub approvals: &'a [ExecApprovalRequest],
    pub auto_accept: bool,
}

/// Build the `agent-chat` projection for a Moltis session.
#[must_use]
pub fn project(input: &ProjectInput<'_>) -> AgentChatProjection {
    let agent_name = input
        .identity
        .map(|id| id.name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Moltis")
        .to_string();

    let run_state = input.transcript.map_or(RunState::Idle, Transcript::state);
    let working = !matches!(run_state, RunState::Idle);
    let rows = input
        .transcript
        .map_or_else(Vec::new, |t| build_rows(t, working, input, &agent_name));

    let chat_status = if input.connected {
        "live"
    } else if input.reconnecting {
        "reconnecting"
    } else {
        "starting"
    };

    let view_status = if !input.connected {
        "starting"
    } else if working {
        "working"
    } else {
        "idle"
    };

    let permissions = input
        .approvals
        .iter()
        .filter(|req| {
            req.session_key
                .as_deref()
                .is_none_or(|key| key.is_empty() || key == input.session_key)
        })
        .map(|req| PermissionView {
            id: req.request_id.clone(),
            title: "Approve command execution?".into(),
            tool: Some(req.command.clone()),
            options: vec![
                PermissionOptionView {
                    id: "approved",
                    name: "Approve",
                    kind: "allow_once",
                    allows: true,
                },
                PermissionOptionView {
                    id: "denied",
                    name: "Deny",
                    kind: "reject_once",
                    allows: false,
                },
            ],
        })
        .collect();

    let (model, effort) = build_model_pickers(input.models, input.active_model);
    let usage = input.context.and_then(build_usage);

    let commands = SLASH_COMMANDS
        .iter()
        .map(|(name, description)| CommandView { name, description })
        .collect();

    AgentChatProjection {
        id: input.session_key.to_string(),
        status: chat_status,
        error: None,
        view: ChatViewData {
            agent: agent_name,
            status: view_status,
            message: None,
            accepts: input.connected,
            rows,
            hidden: 0,
            model,
            effort,
            usage,
            permissions,
            queue: Vec::new(),
            activities: Vec::new(),
            commands,
            auto_accept: input.auto_accept,
            can_steer: false,
        },
    }
}

/// Read one page of full tool output by `tool_id` for expandable tool inspection.
#[must_use]
pub fn tool_output_page(
    transcript: &Transcript,
    tool_id: &str,
    page: usize,
) -> Option<(String, bool)> {
    let tool = transcript
        .items()
        .iter()
        .rev()
        .find_map(|item| match &item.kind {
            ItemKind::Tool(tool) if tool.id == tool_id => Some(tool),
            _ => None,
        })?;
    let full = tool.output.as_deref().unwrap_or("");
    let start = page.saturating_mul(OUTPUT_PAGE_BYTES);
    if start >= full.len() {
        return Some((String::new(), false));
    }
    let slice_start = floor_char_boundary(full, start);
    let slice_end = floor_char_boundary(full, (slice_start + OUTPUT_PAGE_BYTES).min(full.len()));
    let more = slice_end < full.len();
    Some((full[slice_start..slice_end].to_string(), more))
}

fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn build_rows(
    transcript: &Transcript,
    working: bool,
    input: &ProjectInput<'_>,
    author: &str,
) -> Vec<RowView> {
    let items = transcript.items();
    let mut rows = Vec::with_capacity(items.len());
    let mut pending_tools: Vec<(u64, &ToolCall)> = Vec::new();

    for (idx, item) in items.iter().enumerate() {
        if let ItemKind::Tool(tool) = &item.kind {
            pending_tools.push((item.id, tool));
            continue;
        }
        if !pending_tools.is_empty() {
            let group = finish_tool_group(&pending_tools, false);
            rows.push(RowView::Tools(group));
            pending_tools.clear();
        }
        match &item.kind {
            ItemKind::User { text } => {
                rows.push(RowView::User {
                    key: format!("u-{}", item.id),
                    text: text.clone(),
                    files: Vec::new(),
                    context: false,
                });
            },
            ItemKind::Assistant(msg) => {
                if let Some(reasoning) = msg.reasoning.as_deref().filter(|r| !r.is_empty()) {
                    rows.push(RowView::Thought {
                        key: format!("th-{}", item.id),
                        gist: first_line(reasoning, 96),
                        text: reasoning.to_string(),
                        streaming: msg.streaming && msg.text.is_empty(),
                    });
                }
                if !msg.text.is_empty() || msg.streaming {
                    let mut text = crate::rich_reply::Reply::new(
                        input.session_key,
                        item.id,
                        author,
                        &msg.text,
                        !msg.streaming && !msg.aborted,
                        idx + 1 == items.len(),
                    );
                    if input.connected
                        && let Some(target) = &msg.target
                    {
                        text.actions = Some(Box::new(crate::rich_reply::ReplyActions {
                            id: format!("reply-{}-{}-{}", input.generation, input.epoch, item.id),
                            session: input.session_key.into(),
                            generation: input.generation,
                            epoch: input.epoch,
                            feedback: input.feedback,
                            voice: input.voice,
                            player_error: input.player_error,
                            working,
                            target: target.clone(),
                        }));
                    }
                    rows.push(RowView::Answer {
                        key: format!("a-{}", item.id),
                        text,
                        streaming: msg.streaming,
                    });
                }
                if msg.aborted {
                    rows.push(RowView::Turn {
                        key: format!("turn-{}", item.id),
                        end: "cancelled",
                        duration_ms: 0,
                        tokens: None,
                        text: "Stopped".into(),
                    });
                } else if !msg.streaming
                    && let Some(usage) = &msg.usage
                {
                    let is_last_or_next_is_user = items
                        .get(idx + 1)
                        .is_none_or(|next| matches!(next.kind, ItemKind::User { .. }));
                    if is_last_or_next_is_user {
                        rows.push(RowView::Turn {
                            key: format!("turn-{}", item.id),
                            end: "done",
                            duration_ms: usage.duration_ms,
                            tokens: Some(u64::from(usage.input_tokens + usage.output_tokens)),
                            text: format_turn_summary(
                                usage,
                                msg.model
                                    .as_deref()
                                    .map(|id| crate::models::message_model_label(input.models, id))
                                    .as_deref(),
                            ),
                        });
                    }
                }
            },
            ItemKind::Notice { title, message } => {
                rows.push(RowView::Notice {
                    key: format!("n-{}", item.id),
                    level: "info",
                    text: if title.is_empty() {
                        message.clone()
                    } else {
                        format!("{title}: {message}")
                    },
                    details: None,
                });
            },
            ItemKind::Error { message } => {
                rows.push(RowView::Notice {
                    key: format!("e-{}", item.id),
                    level: "error",
                    text: message.clone(),
                    details: None,
                });
            },
            ItemKind::Tool(_) => {},
        }
    }

    if !pending_tools.is_empty() {
        let live = working
            || pending_tools
                .iter()
                .any(|(_, t)| t.status == ToolStatus::Running);
        rows.push(RowView::Tools(finish_tool_group(&pending_tools, live)));
    }

    rows
}

fn finish_tool_group(tools: &[(u64, &ToolCall)], live: bool) -> ToolGroupView {
    let first_id = tools.first().map_or(0, |(id, _)| *id);
    let mut failed = 0usize;
    let mut running_title = None;
    let mut items = Vec::with_capacity(tools.len());

    for (_, tool) in tools {
        let status = match tool.status {
            ToolStatus::Running => {
                running_title = Some(tool_headline(tool));
                "running"
            },
            ToolStatus::Succeeded => "done",
            ToolStatus::Failed => {
                failed += 1;
                "failed"
            },
        };
        let detail = tool
            .output
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| tail_snippet(s, 320));
        let output_key = tool
            .output
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|_| tool.id.clone());

        items.push(ToolItemView::Tool(ToolCallView {
            id: tool.id.clone(),
            output_key,
            kind: classify_tool_kind(&tool.name),
            title: tool_headline(tool),
            status,
            detail,
            files: Vec::new(),
            steps: 0,
        }));
    }

    let status = if running_title.is_some() {
        "running"
    } else if tools
        .last()
        .is_some_and(|(_, t)| t.status == ToolStatus::Failed)
    {
        "failed"
    } else {
        "done"
    };

    let title = if tools.len() == 1 {
        tool_headline(tools[0].1)
    } else if let Some(current) = &running_title {
        format!("{} ({} calls)", current, tools.len())
    } else {
        format!("Ran {} tools", tools.len())
    };

    ToolGroupView {
        key: format!("tg-{first_id}"),
        title,
        status,
        live,
        count: tools.len(),
        failed,
        current: running_title,
        files: Vec::new(),
        more: 0,
        items,
    }
}

fn tool_headline(tool: &ToolCall) -> String {
    if tool.summary.is_empty() {
        tool.name.clone()
    } else {
        format!("{}: {}", tool.name, first_line(&tool.summary, 80))
    }
}

fn classify_tool_kind(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.contains("exec")
        || lower.contains("bash")
        || lower.contains("shell")
        || lower.contains("run")
    {
        "execute"
    } else if lower.contains("read")
        || lower.contains("cat")
        || lower.contains("view")
        || lower.contains("file")
    {
        "read"
    } else if lower.contains("edit") || lower.contains("write") || lower.contains("patch") {
        "edit"
    } else if lower.contains("delete") || lower.contains("remove") {
        "delete"
    } else if lower.contains("search")
        || lower.contains("grep")
        || lower.contains("find")
        || lower.contains("memory")
    {
        "search"
    } else if lower.contains("fetch")
        || lower.contains("web")
        || lower.contains("http")
        || lower.contains("browse")
    {
        "fetch"
    } else if lower.contains("agent") || lower.contains("spawn") || lower.contains("delegate") {
        "subagent"
    } else {
        "other"
    }
}

fn build_model_pickers(
    models: &[ModelEntry],
    active_model: Option<&str>,
) -> (Option<PickerView>, Option<PickerView>) {
    use crate::models::{
        default_model_id, effort_label, group_models, selected_model_name, split_reasoning_suffix,
        with_reasoning_effort,
    };
    let groups = group_models(models);
    let default = default_model_id(models);
    let Some(current) = active_model
        .filter(|id| models.iter().any(|entry| entry.id == *id))
        .or(default.as_deref())
    else {
        return (None, None);
    };
    let (base, effort) = split_reasoning_suffix(current);
    let choices = groups
        .iter()
        .map(|group| {
            let id = group.select_model_id(effort);
            let capabilities = models
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| {
                    [
                        (
                            group.supports_reasoning() || entry.supports_reasoning,
                            "reasoning",
                        ),
                        (entry.supports_vision, "vision"),
                        (entry.supports_tools, "tools"),
                    ]
                    .into_iter()
                    .filter_map(|(enabled, capability)| enabled.then_some(capability))
                    .collect::<Vec<_>>()
                    .join(" · ")
                })
                .filter(|text| !text.is_empty());
            ChoiceView {
                id,
                name: group.display_name.clone(),
                description: capabilities,
                group: (!group.provider.is_empty()).then(|| group.provider.clone()),
            }
        })
        .collect();
    let model_picker = PickerView {
        id: "model".into(),
        name: "Model".into(),
        send: "setting",
        kind: "select",
        current: current.into(),
        current_name: selected_model_name(&groups, Some(current)),
        choices,
    };
    let effort_picker = groups
        .iter()
        .find(|group| group.id == base && group.supports_reasoning())
        .map(|group| {
            let choices = group
                .has_base
                .then_some(None)
                .into_iter()
                .chain(group.efforts.iter().map(|effort| Some(effort.as_str())))
                .map(|level| ChoiceView {
                    id: with_reasoning_effort(base, level),
                    name: effort_label(level).into_owned(),
                    description: None,
                    group: None,
                })
                .collect();
            PickerView {
                id: "effort".into(),
                name: "Reasoning".into(),
                send: "setting",
                kind: "select",
                current: current.into(),
                current_name: effort_label(effort).into_owned(),
                choices,
            }
        });
    (Some(model_picker), effort_picker)
}

fn build_usage(context: ContextTokenUsage) -> Option<UsageView> {
    let size = context.context_window;
    if size == 0 {
        return None;
    }
    let used = context.current_total;
    let pct = ((used.saturating_mul(100)) / size).min(100) as u8;
    Some(UsageView {
        used,
        size,
        percent: pct,
        text: format!("{} / {}", format_tokens(used), format_tokens(size)),
    })
}

fn format_tokens(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

fn format_turn_summary(usage: &Usage, model: Option<&str>) -> String {
    let mut parts = Vec::new();
    if usage.duration_ms > 0 {
        let secs = usage.duration_ms as f64 / 1000.0;
        if secs >= 60.0 {
            let mins = (secs / 60.0).floor() as u64;
            let rem = (secs % 60.0).round() as u64;
            parts.push(format!("{mins}m {rem:02}s"));
        } else {
            parts.push(format!("{secs:.1}s"));
        }
    }
    let total = u64::from(usage.input_tokens + usage.output_tokens);
    if total > 0 {
        parts.push(format!("{} tokens", format_tokens(total)));
    }
    if let Some(tps) = usage.tokens_per_second() {
        parts.push(format!("{tps:.0} tok/s"));
    }
    if let Some(model) = model.filter(|m| !m.is_empty()) {
        parts.push(model.to_string());
    }
    if parts.is_empty() {
        "Done".into()
    } else {
        parts.join(" · ")
    }
}

fn first_line(text: &str, max_chars: usize) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    let count = line.chars().count();
    if count <= max_chars {
        line.to_string()
    } else {
        let truncated: String = line.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{truncated}…")
    }
}

fn tail_snippet(text: &str, max_bytes: usize) -> String {
    let trimmed = text.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let start = trimmed.len() - max_bytes;
    let boundary = ceil_char_boundary(trimmed, start);
    format!("…{}", &trimmed[boundary..])
}

fn ceil_char_boundary(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use {
        crate::chat_view::*,
        moltis_protocol::chat_event::{ChatEventKind, ChatFinal},
        serde_json::json,
    };

    #[test]
    fn projects_streaming_tools_thoughts_and_approvals() {
        let mut transcript = Transcript::default();
        transcript.apply(&ChatEventKind::UserMessage {
            text: "List files".into(),
        });
        transcript.apply(&ChatEventKind::ThinkingText {
            text: "Checking the directory\nLet's run ls".into(),
        });
        transcript.apply(&ChatEventKind::ToolCallStart {
            tool_call_id: "tc-1".into(),
            tool_name: "exec".into(),
            arguments: Some(json!({ "command": "ls -la" })),
            execution_mode: None,
        });
        transcript.apply(&ChatEventKind::ToolCallEnd {
            tool_call_id: "tc-1".into(),
            tool_name: "exec".into(),
            success: true,
            result: Some(json!({ "stdout": "README.md\nCargo.toml\n" })),
            error: None,
        });
        transcript.apply_run(
            &ChatEventKind::Final(ChatFinal {
                message_index: Some(7),
                text: "Here are the files.".into(),
                model: "claude-sonnet".into(),
                input_tokens: 500,
                output_tokens: 120,
                duration_ms: 1_500,
                ..ChatFinal::default()
            }),
            Some("run7"),
        );

        let base = ModelEntry {
            id: "claude-sonnet".into(),
            provider: "anthropic".into(),
            display_name: Some("Claude Sonnet".into()),
            supports_tools: true,
            supports_vision: true,
            supports_reasoning: true,
            preferred: true,
            recommended: true,
        };
        let models = vec![base.clone(), ModelEntry {
            id: "claude-sonnet@reasoning-high".into(),
            preferred: false,
            ..base
        }];
        let approvals = vec![ExecApprovalRequest {
            request_id: "req-1".into(),
            command: "rm -rf /tmp/test".into(),
            session_key: Some("main".into()),
        }];
        let context = ContextTokenUsage {
            current_total: 20_000,
            context_window: 200_000,
            ..ContextTokenUsage::default()
        };

        let projection = project(&ProjectInput {
            generation: 9,
            epoch: 4,
            voice: true,
            player_error: None,
            feedback: true,
            session_key: "main",
            connected: true,
            reconnecting: false,
            transcript: Some(&transcript),
            models: &models,
            active_model: Some("claude-sonnet"),
            context: Some(context),
            identity: None,
            approvals: &approvals,
            auto_accept: false,
        });

        assert_eq!(projection.status, "live");
        assert_eq!(projection.view.status, "idle");
        assert!(projection.view.accepts);
        assert_eq!(projection.view.permissions.len(), 1);
        assert_eq!(projection.view.permissions[0].id, "req-1");
        assert_eq!(
            projection.view.model.as_ref().unwrap().current,
            "claude-sonnet"
        );
        assert_eq!(
            projection.view.usage.as_ref().unwrap().text,
            "20.0k / 200.0k"
        );

        // User, Thought, ToolGroup, Answer, Turn
        assert!(matches!(projection.view.rows[0], RowView::User { .. }));
        assert!(matches!(projection.view.rows[1], RowView::Thought { .. }));
        assert!(matches!(projection.view.rows[2], RowView::Tools(_)));
        let RowView::Answer { text, .. } = &projection.view.rows[3] else {
            panic!("missing final reply")
        };
        let actions = text.actions.as_ref().unwrap();
        assert_eq!(actions.target.index, Some(7));
        assert_eq!(actions.target.run_id.as_deref(), Some("run7"));
        assert_eq!(actions.session, "main");
        assert!(actions.voice && actions.feedback && !actions.working);
        assert!(matches!(projection.view.rows[4], RowView::Turn { .. }));

        let model = projection.view.model.as_ref().unwrap();
        assert_eq!(model.choices.len(), 1);
        let effort = projection.view.effort.as_ref().unwrap();
        assert_eq!(effort.choices.len(), 2);
        assert_eq!(effort.choices[1].id, "claude-sonnet@reasoning-high");

        let (page, more) = tool_output_page(&transcript, "tc-1", 0).unwrap();
        assert!(page.contains("README.md"));
        assert!(!more);
    }
}

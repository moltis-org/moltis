//! Only visible, completed text belongs in an export, never reasoning or tool output.
use {
    super::state::ProviderState,
    crate::{
        sessions::MAIN_SESSION,
        transcript::{Item, ItemKind},
    },
    serde_json::{Value, json},
    sha2::{Digest, Sha256},
};

pub(super) fn matches_target(target: &Value, generation: u64, epoch: u64) -> bool {
    target["generation"] == generation && target["epoch"] == epoch
}

pub(super) fn prompt_request(message: &Value, prompt: &str) -> Value {
    json!({
        "id": message["id"], "rpc": "chat.send_sync",
        "knowledge_target": {"generation": message["generation"], "epoch": message["epoch"]},
        "params": {"text": prompt, "sessionKey": crate::sessions::new_session_key(),
            "_private_context": false, "_tool_policy": {"deny": ["*"]}}
    })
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
        "title": title, "tags": suggested_tags(reply), "server": name, "demo": state.demo, "source": source(server, key),
        "full": conversation(items), "single": reply, "mode": if selected.is_some() { "summary" } else { "full" },
        "created": time::OffsetDateTime::now_utc().date().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use {super::*, crate::transcript::AssistantMessage};

    #[test]
    fn knowledge_drafts_round_trip_on_the_original_profile() -> anyhow::Result<()> {
        let mut state = ProviderState::new(crate::mode::AppMode::RemoteAssistant);
        crate::provider::demo::seed_provider_state(&mut state);
        let full = draft(&state, None).ok_or_else(|| anyhow::anyhow!("missing draft"))?;
        assert_eq!(full["mode"], "full");
        assert_eq!(full["server"], "Demo Workspace");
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
    fn knowledge_shared_text_is_isolated_and_pinned_to_the_reviewed_connection() {
        let msg = json!({"generation":7, "epoch":2, "id":"review", "sessionKey":"main"});
        let request = prompt_request(&msg, "question");
        assert!(matches_target(&request["knowledge_target"], 7, 2));
        assert!(!matches_target(&request["knowledge_target"], 8, 2));
        assert!(!matches_target(&request["knowledge_target"], 7, 3));
        assert!(!matches_target(&Value::Null, 0, 0));
        assert_eq!(request["params"]["_private_context"], false);
        assert_eq!(request["params"]["_tool_policy"]["deny"], json!(["*"]));
        assert_ne!(request["params"]["sessionKey"], "main");
        assert_ne!(
            request["params"]["sessionKey"],
            prompt_request(&msg, "question")["params"]["sessionKey"]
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

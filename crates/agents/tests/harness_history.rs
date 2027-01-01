//! The host supplies document resolution and the tool budget when loading sessions.
//! Hook payloads are already provider input and therefore bypass orphan filtering.
use {
    moltis_agents::model::{
        ChatMessage, ContentPart, ToolCallArgumentSource, UserContent,
        provider_values_to_chat_messages, values_to_chat_messages,
        values_to_chat_messages_with_tool_result_limit,
    },
    moonkit_llm::HistoryOptions,
    serde_json::json,
};

#[test]
fn session_replay_preserves_media_and_private_tool_context() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    moltis_config::set_data_dir(dir.path().to_owned());
    let sessions = dir.path().join("sessions");
    let history = [
        json!({"role":"notice","content":"UI only"}),
        json!({"role":"user","channel":{"sender_name":"Ada"},"content":[
            {"type":"text","text":"Inspect"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,YQ=="}}
        ],"documents":[{"display_name":"notes.txt","mime_type":"text/plain","media_ref":"notes.txt"}]}),
        json!({"role":"assistant","tool_calls":[{
            "id":"call","extra_content":{"google":{"thought_signature":"sig"}},
            "function":{"name":"read","arguments":"{\"path\":\"notes.txt\",}"}
        }]}),
        json!({"role":"tool_result","tool_call_id":"call","reasoning":"read notes","result":"ok✓done"}),
        json!({"role":"tool","tool_call_id":"orphan","content":"exclude"}),
    ];
    let replay = values_to_chat_messages(&history);
    let shared = HistoryOptions {
        sessions_dir: Some(&sessions),
        max_tool_result_bytes: None,
    };
    assert_eq!(shared.convert(&history), replay);
    let [
        ChatMessage::User {
            content: UserContent::Multimodal(parts),
            name,
        },
        ChatMessage::Assistant {
            reasoning,
            tool_calls,
            ..
        },
        ChatMessage::Tool { content, .. },
    ] = replay.as_slice()
    else {
        panic!("unexpected session roles");
    };
    assert_eq!(name.as_deref(), Some("Ada"));
    let [
        ContentPart::Text(text),
        ContentPart::Image { media_type, data },
    ] = parts.as_slice()
    else {
        panic!("missing document or image");
    };
    assert!(text.contains(sessions.join("notes.txt").to_string_lossy().as_ref()));
    assert_eq!(media_type, "image/png");
    assert_eq!(data, "YQ==");
    assert_eq!(reasoning.as_deref(), Some("read notes"));
    let [call] = tool_calls.as_slice() else {
        panic!("missing call");
    };
    assert_eq!(call.arguments, json!({"path":"notes.txt"}));
    assert_eq!(
        call.argument_diagnostic.as_ref().map(|d| &d.source),
        Some(&ToolCallArgumentSource::RepairedString)
    );
    assert_eq!(
        replay[1].to_openai_value()["tool_calls"][0]["thought_signature"],
        "sig"
    );
    assert_eq!(content, "ok✓done");
    // Model-bound conversion without a proven destination keeps visible
    // results and media while dropping private context from old rows.
    let bounded = values_to_chat_messages_with_tool_result_limit(&history, 3);
    let shared_bounded = HistoryOptions {
        max_tool_result_bytes: Some(3),
        ..shared
    }
    .convert(&history);
    assert_eq!(bounded[0], shared_bounded[0]);
    let [
        _,
        ChatMessage::Assistant {
            reasoning: None,
            tool_calls,
            ..
        },
        ChatMessage::Tool {
            content,
            tool_call_id,
        },
    ] = bounded.as_slice()
    else {
        panic!("unexpected bounded history");
    };
    assert_eq!(shared_bounded[2].to_openai_value()["content"], *content);
    assert_ne!(tool_call_id, "call");
    assert_eq!(&tool_calls[0].id, tool_call_id);
    assert!(tool_calls[0].metadata.is_none());
    assert!(tool_calls[0].argument_diagnostic.is_none());
    assert!(content.starts_with("ok\n\n[truncated"));
    assert!(!content.contains('�'));
    let payload = &history[2..];
    let provider = provider_values_to_chat_messages(payload);
    assert_eq!(
        moonkit_llm::provider_values_to_chat_messages(payload),
        provider
    );
    assert!(
        matches!(provider.last(),Some(ChatMessage::Tool { tool_call_id, .. }) if tool_call_id == "orphan")
    );
    Ok(())
}

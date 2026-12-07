use moltis_agents::model::{AgentToolControls, ChatMessage};

use crate::{
    model_capabilities::prefers_developer_message_for_instructions,
    openai_compat::{
        derive_prompt_cache_key, split_responses_instructions_and_input_for_model,
        to_responses_api_tools,
    },
};

use super::OpenAiCodexProvider;

/// Minimal non-empty top-level `instructions` sent to `/codex/responses` when
/// the real system prompt has been moved to a leading `developer` message in
/// `input` (GPT-6.2+).
///
/// The ChatGPT Codex backend rejects requests whose `instructions` field is
/// missing or empty (`400: Instructions are required`), while GPT-6.2+ bills
/// top-level `instructions` after `input` at the uncached rate. Keeping this
/// placeholder tiny (~5 tokens) satisfies the backend schema while letting the
/// full system prompt in `input[0]` hit the prompt cache.
pub(super) const CODEX_DEVELOPER_INSTRUCTIONS_PLACEHOLDER: &str =
    "Follow the developer instructions.";

pub(super) const CODEX_DEFAULT_INSTRUCTIONS: &str = "You are a helpful assistant.";

impl OpenAiCodexProvider {
    /// Build a Responses API request body for `/codex/responses`.
    ///
    /// Shared by both `complete_with_options` and `stream_with_tools_and_options`
    /// so every call produces an identical, cache-stable prefix.
    pub(super) fn build_responses_request_body(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
    ) -> anyhow::Result<serde_json::Value> {
        let (instructions, input) =
            split_responses_instructions_and_input_for_model(&self.model, messages.to_vec());

        let has_leading_developer = input
            .first()
            .and_then(|item| item.get("role"))
            .and_then(serde_json::Value::as_str)
            == Some("developer");

        let top_level_instructions = match instructions {
            Some(text) => text,
            None if prefers_developer_message_for_instructions(&self.model)
                && has_leading_developer =>
            {
                CODEX_DEVELOPER_INSTRUCTIONS_PLACEHOLDER.to_string()
            },
            None => CODEX_DEFAULT_INSTRUCTIONS.to_string(),
        };

        // The Codex API requires stream=true, so we stream and collect.
        let mut body = serde_json::json!({
            "model": self.model,
            "store": false,
            "stream": true,
            "input": input,
            "instructions": top_level_instructions,
            "text": {"verbosity": "medium"},
            "include": ["reasoning.encrypted_content"],
        });

        if !matches!(self.cache_retention, moltis_config::CacheRetention::None)
            && let Some(cache_key) = options
                .session_key
                .as_deref()
                .and_then(derive_prompt_cache_key)
        {
            body["prompt_cache_key"] = serde_json::Value::String(cache_key);
        }

        self.apply_reasoning(&mut body);

        if !tools.is_empty() {
            body["tools"] = serde_json::Value::Array(to_responses_api_tools(tools));
        }
        crate::openai::provider::core::apply_openai_responses_tool_choice(&mut body, options)?;

        Ok(body)
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        moltis_agents::model::{ReasoningEffort, ToolCall},
    };

    fn sample_tools_ab() -> Vec<serde_json::Value> {
        vec![
            serde_json::json!({
                "name": "zeta_exec",
                "description": "Run command",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "timeout": { "type": "integer" },
                        "command": { "type": "string" }
                    },
                    "required": ["command"]
                }
            }),
            serde_json::json!({
                "name": "alpha_read",
                "description": "Read file",
                "parameters": {
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "required": ["path"]
                }
            }),
        ]
    }

    #[test]
    fn gpt6_2_moves_system_prompt_to_leading_developer_message_and_sets_cache_key() {
        let provider = OpenAiCodexProvider::new("gpt-6.2-sol".to_string());
        let messages = vec![
            ChatMessage::system("Long static workspace system prompt."),
            ChatMessage::user("Inspect the logs"),
        ];
        let options = AgentToolControls {
            session_key: Some("session:cron-daily-check".to_string()),
            ..Default::default()
        };

        let body = provider
            .build_responses_request_body(&messages, &sample_tools_ab(), &options)
            .unwrap();

        assert_eq!(
            body["instructions"],
            CODEX_DEVELOPER_INSTRUCTIONS_PLACEHOLDER
        );
        let input = body["input"].as_array().unwrap();
        assert_eq!(input.len(), 2);
        assert_eq!(input[0]["role"], "developer");
        assert_eq!(input[0]["content"][0]["type"], "input_text");
        assert_eq!(
            input[0]["content"][0]["text"],
            "Long static workspace system prompt."
        );
        assert_eq!(input[1]["role"], "user");
        assert_eq!(input[1]["content"][0]["text"], "Inspect the logs");

        let expected_key = derive_prompt_cache_key("session:cron-daily-check").unwrap();
        assert_eq!(body["prompt_cache_key"], expected_key);
    }

    #[test]
    fn gpt5_6_keeps_top_level_instructions_and_sets_prompt_cache_key() {
        let provider = OpenAiCodexProvider::new("gpt-5.6-sol".to_string());
        let messages = vec![
            ChatMessage::system("System prompt"),
            ChatMessage::user("Hello"),
        ];
        let options = AgentToolControls {
            session_key: Some("session:main".to_string()),
            ..Default::default()
        };

        let body = provider
            .build_responses_request_body(&messages, &[], &options)
            .unwrap();

        assert_eq!(body["instructions"], "System prompt");
        let input = body["input"].as_array().unwrap();
        assert_eq!(input.len(), 1);
        assert_eq!(input[0]["role"], "user");
        assert_eq!(
            body["prompt_cache_key"],
            derive_prompt_cache_key("session:main").unwrap()
        );
    }

    #[test]
    fn prompt_cache_key_omitted_without_session_or_when_retention_none() {
        let provider = OpenAiCodexProvider::new("gpt-6.2-astra".to_string());
        let messages = vec![ChatMessage::user("Ping")];

        let body_no_session = provider
            .build_responses_request_body(&messages, &[], &AgentToolControls::default())
            .unwrap();
        assert!(body_no_session.get("prompt_cache_key").is_none());
        assert_eq!(body_no_session["instructions"], CODEX_DEFAULT_INSTRUCTIONS);

        let disabled = provider.with_cache_retention(moltis_config::CacheRetention::None);
        let options = AgentToolControls {
            session_key: Some("session:disabled".to_string()),
            ..Default::default()
        };
        let body_disabled = disabled
            .build_responses_request_body(&messages, &[], &options)
            .unwrap();
        assert!(body_disabled.get("prompt_cache_key").is_none());
    }

    #[test]
    fn consecutive_turns_preserve_byte_identical_prefix_and_tool_order() {
        let mut provider = OpenAiCodexProvider::new("gpt-6.2-astra".to_string());
        provider.reasoning_effort = Some(ReasoningEffort::High);

        let options = AgentToolControls {
            session_key: Some("session:multi-turn".to_string()),
            ..Default::default()
        };
        let tools_turn1 = sample_tools_ab();
        let mut tools_turn2 = tools_turn1.clone();
        tools_turn2.reverse();

        let turn1_messages = vec![
            ChatMessage::system("Stable system prompt"),
            ChatMessage::user("Check status"),
        ];
        let mut turn2_messages = turn1_messages.clone();
        turn2_messages.push(ChatMessage::assistant_with_tools(None, vec![ToolCall {
            id: "call_1".to_string(),
            name: "alpha_read".to_string(),
            arguments: serde_json::json!({"path": "/tmp/status"}),
            argument_diagnostic: None,
            metadata: None,
        }]));
        turn2_messages.push(ChatMessage::tool("call_1", "healthy"));

        let body1 = provider
            .build_responses_request_body(&turn1_messages, &tools_turn1, &options)
            .unwrap();
        let body2 = provider
            .build_responses_request_body(&turn2_messages, &tools_turn2, &options)
            .unwrap();

        assert_eq!(body1["prompt_cache_key"], body2["prompt_cache_key"]);
        assert_eq!(body1["instructions"], body2["instructions"]);
        assert_eq!(body1["reasoning"], body2["reasoning"]);
        assert_eq!(
            serde_json::to_string(&body1["tools"]).unwrap(),
            serde_json::to_string(&body2["tools"]).unwrap(),
            "tools prefix must be byte-for-byte identical across consecutive turns"
        );
        let input1 = body1["input"].as_array().unwrap();
        let input2 = body2["input"].as_array().unwrap();
        assert!(input2.len() > input1.len());
        assert_eq!(
            serde_json::to_string(input1).unwrap(),
            serde_json::to_string(&input2[..input1.len()]).unwrap(),
            "input prefix (developer + initial user message) must be byte-for-byte identical"
        );
    }
}

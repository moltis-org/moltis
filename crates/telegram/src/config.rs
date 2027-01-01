use std::collections::HashMap;

use {
    moltis_channels::{
        config_view::{ChannelConfigView, UntrustedAudience, UntrustedTools},
        gating::{DmPolicy, GroupPolicy, MentionMatch, MentionMode},
    },
    moltis_common::secret_serde,
    secrecy::Secret,
    serde::{Deserialize, Serialize, ser::SerializeStruct},
};

pub(crate) const DEFAULT_STREAM_PROGRESS_MAX_CHARS: usize = 3500;

/// Per-channel model/provider override.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChannelOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

/// Per-user model/provider override.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

/// How streaming responses are delivered.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StreamMode {
    /// Edit a placeholder message in place as tokens arrive.
    #[default]
    EditInPlace,
    /// No streaming — send the final response as a single message.
    Off,
}

/// Configuration for a single Telegram bot account.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramAccountConfig {
    /// Bot token from @BotFather.
    #[serde(serialize_with = "secret_serde::serialize_secret")]
    pub token: Secret<String>,

    /// DM access policy.
    pub dm_policy: DmPolicy,

    /// Group access policy.
    pub group_policy: GroupPolicy,

    /// Mention activation mode for groups.
    pub mention_mode: MentionMode,

    /// Trigger word matched when `mention_mode = "word"` (case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_word: Option<String>,

    /// How `mention_word` is matched (`"start"` or `"contains"`).
    #[serde(default)]
    pub mention_match: MentionMatch,

    /// User/peer allowlist for DMs.
    pub allowlist: Vec<String>,

    /// Exact sender IDs allowed to run privileged channel commands.
    /// Empty grants nobody privileged access.
    #[serde(default)]
    pub operators: Vec<String>,

    /// Tool audience ceiling for shared chats and guest DMs on this account.
    pub untrusted_audience: UntrustedAudience,

    /// Whether untrusted turns deny every tool or defer to configured policies.
    pub untrusted_tools: UntrustedTools,

    /// Group/chat ID allowlist.
    pub group_allowlist: Vec<String>,

    /// How streaming responses are delivered.
    pub stream_mode: StreamMode,

    /// Minimum interval between edit-in-place updates (ms).
    pub edit_throttle_ms: u64,

    /// Send a short non-silent message when edit-in-place streaming finishes.
    /// This can trigger a reliable "completion" push notification in Telegram.
    pub stream_notify_on_complete: bool,

    /// Minimum number of characters to accumulate before sending the first
    /// streamed message. Helps avoid early push notifications with tiny drafts.
    pub stream_min_initial_chars: usize,

    /// Maximum number of recent progress characters to show in the temporary
    /// progress message. Older progress is discarded from the visible tail.
    pub stream_progress_max_chars: usize,

    /// Default model ID for this bot's sessions (e.g. "claude-sonnet-4-5-20250929").
    /// When set, channel messages use this model instead of the first registered provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,

    /// Provider name associated with `model` (e.g. "anthropic").
    /// Stored alongside the model ID for display and debugging; the registry
    /// resolves the provider from the model ID at runtime.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,

    /// Default agent ID for this bot's sessions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,

    /// Enable OTP self-approval for non-allowlisted DM users (default: true).
    pub otp_self_approval: bool,

    /// Cooldown in seconds after 3 failed OTP attempts (default: 300).
    pub otp_cooldown_secs: u64,

    /// Send bot responses as Telegram replies to the user's message.
    /// When false (default), responses are sent as standalone messages.
    pub reply_to_message: bool,

    /// Per-channel model/provider overrides (chat_id -> override).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub channel_overrides: HashMap<String, ChannelOverride>,

    /// Per-user model/provider overrides (user_id -> override).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub user_overrides: HashMap<String, UserOverride>,
}

impl std::fmt::Debug for TelegramAccountConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramAccountConfig")
            .field("token", &"[REDACTED]")
            .field("dm_policy", &self.dm_policy)
            .field("group_policy", &self.group_policy)
            .field("mention_mode", &self.mention_mode)
            .field("mention_word", &self.mention_word)
            .field("mention_match", &self.mention_match)
            .field("channel_overrides", &self.channel_overrides)
            .field("user_overrides", &self.user_overrides)
            .finish_non_exhaustive()
    }
}

/// Wrapper that serializes secret fields as `"[REDACTED]"` for API responses.
pub struct RedactedConfig<'a>(pub &'a TelegramAccountConfig);

impl Serialize for RedactedConfig<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let c = self.0;
        let mut count = 18; // always-present fields
        count += c.mention_word.is_some() as usize;
        count += c.model.is_some() as usize;
        count += c.model_provider.is_some() as usize;
        count += c.agent_id.is_some() as usize;
        count += !c.channel_overrides.is_empty() as usize;
        count += !c.user_overrides.is_empty() as usize;
        let mut s = serializer.serialize_struct("TelegramAccountConfig", count)?;
        s.serialize_field("token", secret_serde::REDACTED)?;
        s.serialize_field("dm_policy", &c.dm_policy)?;
        s.serialize_field("group_policy", &c.group_policy)?;
        s.serialize_field("mention_mode", &c.mention_mode)?;
        if c.mention_word.is_some() {
            s.serialize_field("mention_word", &c.mention_word)?;
        }
        s.serialize_field("mention_match", &c.mention_match)?;
        s.serialize_field("allowlist", &c.allowlist)?;
        s.serialize_field("operators", &c.operators)?;
        s.serialize_field("untrusted_audience", &c.untrusted_audience)?;
        s.serialize_field("untrusted_tools", &c.untrusted_tools)?;
        s.serialize_field("group_allowlist", &c.group_allowlist)?;
        s.serialize_field("stream_mode", &c.stream_mode)?;
        s.serialize_field("edit_throttle_ms", &c.edit_throttle_ms)?;
        s.serialize_field("stream_notify_on_complete", &c.stream_notify_on_complete)?;
        s.serialize_field("stream_min_initial_chars", &c.stream_min_initial_chars)?;
        s.serialize_field("stream_progress_max_chars", &c.stream_progress_max_chars)?;
        if c.model.is_some() {
            s.serialize_field("model", &c.model)?;
        }
        if c.model_provider.is_some() {
            s.serialize_field("model_provider", &c.model_provider)?;
        }
        if c.agent_id.is_some() {
            s.serialize_field("agent_id", &c.agent_id)?;
        }
        s.serialize_field("otp_self_approval", &c.otp_self_approval)?;
        s.serialize_field("otp_cooldown_secs", &c.otp_cooldown_secs)?;
        s.serialize_field("reply_to_message", &c.reply_to_message)?;
        if !c.channel_overrides.is_empty() {
            s.serialize_field("channel_overrides", &c.channel_overrides)?;
        }
        if !c.user_overrides.is_empty() {
            s.serialize_field("user_overrides", &c.user_overrides)?;
        }
        s.end()
    }
}

impl ChannelConfigView for TelegramAccountConfig {
    fn allowlist(&self) -> &[String] {
        &self.allowlist
    }

    fn operators(&self) -> &[String] {
        &self.operators
    }

    fn untrusted_audience(&self) -> UntrustedAudience {
        self.untrusted_audience
    }

    fn untrusted_tools(&self) -> UntrustedTools {
        self.untrusted_tools
    }

    fn group_allowlist(&self) -> &[String] {
        &self.group_allowlist
    }

    fn dm_policy(&self) -> DmPolicy {
        self.dm_policy.clone()
    }

    fn group_policy(&self) -> GroupPolicy {
        self.group_policy.clone()
    }

    fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    fn model_provider(&self) -> Option<&str> {
        self.model_provider.as_deref()
    }

    fn agent_id(&self) -> Option<&str> {
        self.agent_id.as_deref()
    }

    fn channel_model(&self, channel_id: &str) -> Option<&str> {
        self.channel_overrides
            .get(channel_id)
            .and_then(|o| o.model.as_deref())
    }

    fn channel_model_provider(&self, channel_id: &str) -> Option<&str> {
        self.channel_overrides
            .get(channel_id)
            .and_then(|o| o.model_provider.as_deref())
    }

    fn channel_agent_id(&self, channel_id: &str) -> Option<&str> {
        self.channel_overrides
            .get(channel_id)
            .and_then(|o| o.agent_id.as_deref())
    }

    fn user_model(&self, user_id: &str) -> Option<&str> {
        self.user_overrides
            .get(user_id)
            .and_then(|o| o.model.as_deref())
    }

    fn user_model_provider(&self, user_id: &str) -> Option<&str> {
        self.user_overrides
            .get(user_id)
            .and_then(|o| o.model_provider.as_deref())
    }

    fn user_agent_id(&self, user_id: &str) -> Option<&str> {
        self.user_overrides
            .get(user_id)
            .and_then(|o| o.agent_id.as_deref())
    }
}

impl Default for TelegramAccountConfig {
    fn default() -> Self {
        Self {
            token: Secret::new(String::new()),
            dm_policy: DmPolicy::default(),
            group_policy: GroupPolicy::default(),
            mention_mode: MentionMode::default(),
            mention_word: None,
            mention_match: MentionMatch::default(),
            allowlist: Vec::new(),
            operators: Vec::new(),
            untrusted_audience: UntrustedAudience::default(),
            untrusted_tools: UntrustedTools::default(),
            group_allowlist: Vec::new(),
            stream_mode: StreamMode::default(),
            edit_throttle_ms: 2000,
            stream_notify_on_complete: false,
            stream_min_initial_chars: 30,
            stream_progress_max_chars: DEFAULT_STREAM_PROGRESS_MAX_CHARS,
            model: None,
            model_provider: None,
            agent_id: None,
            otp_self_approval: true,
            otp_cooldown_secs: 300,
            reply_to_message: false,
            channel_overrides: HashMap::new(),
            user_overrides: HashMap::new(),
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;

    #[test]
    fn default_config() {
        let cfg = TelegramAccountConfig::default();
        assert_eq!(cfg.dm_policy, DmPolicy::Allowlist);
        assert_eq!(cfg.group_policy, GroupPolicy::Open);
        assert_eq!(cfg.mention_mode, MentionMode::Mention);
        assert_eq!(cfg.stream_mode, StreamMode::EditInPlace);
        assert_eq!(cfg.edit_throttle_ms, 2000);
        assert!(!cfg.stream_notify_on_complete);
        assert_eq!(cfg.stream_min_initial_chars, 30);
        assert_eq!(cfg.stream_progress_max_chars, 3500);
    }

    #[test]
    fn deserialize_from_json() {
        let json = r#"{
            "token": "123:ABC",
            "dm_policy": "allowlist",
            "stream_mode": "off",
            "stream_notify_on_complete": true,
            "stream_min_initial_chars": 42,
            "stream_progress_max_chars": 1234,
            "allowlist": ["user1", "user2"]
        }"#;
        let cfg: TelegramAccountConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.token.expose_secret(), "123:ABC");
        assert_eq!(cfg.dm_policy, DmPolicy::Allowlist);
        assert_eq!(cfg.stream_mode, StreamMode::Off);
        assert!(cfg.stream_notify_on_complete);
        assert_eq!(cfg.stream_min_initial_chars, 42);
        assert_eq!(cfg.stream_progress_max_chars, 1234);
        assert_eq!(cfg.allowlist, vec!["user1", "user2"]);
        // defaults for unspecified fields
        assert_eq!(cfg.group_policy, GroupPolicy::Open);
    }

    #[test]
    fn default_config_has_empty_overrides() {
        let cfg = TelegramAccountConfig::default();
        assert!(cfg.channel_overrides.is_empty());
        assert!(cfg.user_overrides.is_empty());
    }

    #[test]
    fn untrusted_tool_ceiling_round_trips_and_redacts() {
        for (audience, tools) in [
            ("public", "deny_all"),
            ("public", "policy"),
            ("trusted", "deny_all"),
            ("trusted", "policy"),
        ] {
            let cfg: TelegramAccountConfig = serde_json::from_value(serde_json::json!({
                "token": "test-token",
                "untrusted_audience": audience,
                "untrusted_tools": tools,
            }))
            .unwrap();
            let stored = serde_json::to_value(&cfg).unwrap();
            let round_tripped: TelegramAccountConfig = serde_json::from_value(stored).unwrap();
            let view: &dyn ChannelConfigView = &round_tripped;
            assert_eq!(
                serde_json::to_value(view.untrusted_audience()).unwrap(),
                audience
            );
            assert_eq!(serde_json::to_value(view.untrusted_tools()).unwrap(), tools);

            let redacted = serde_json::to_value(RedactedConfig(&round_tripped)).unwrap();
            assert_eq!(redacted["untrusted_audience"], audience);
            assert_eq!(redacted["untrusted_tools"], tools);
            assert_eq!(redacted["token"], "[REDACTED]");
        }
    }

    #[test]
    fn untrusted_tool_ceiling_defaults_are_fail_closed() {
        for cfg in [
            TelegramAccountConfig::default(),
            serde_json::from_value(serde_json::json!({})).unwrap(),
        ] {
            assert_eq!(cfg.untrusted_audience(), UntrustedAudience::Public);
            assert_eq!(cfg.untrusted_tools(), UntrustedTools::DenyAll);
        }
    }

    #[test]
    fn invalid_untrusted_tool_ceiling_is_rejected() {
        for invalid in [
            serde_json::json!({ "untrusted_audience": "everyone" }),
            serde_json::json!({ "untrusted_tools": "allow_all" }),
        ] {
            assert!(serde_json::from_value::<TelegramAccountConfig>(invalid).is_err());
        }
    }

    #[test]
    fn resolve_model_user_overrides_channel() {
        let mut cfg = TelegramAccountConfig {
            model: Some("default-model".into()),
            ..Default::default()
        };
        cfg.channel_overrides
            .insert("-100123".into(), ChannelOverride {
                model: Some("channel-model".into()),
                ..Default::default()
            });
        cfg.user_overrides.insert("456".into(), UserOverride {
            model: Some("user-model".into()),
            ..Default::default()
        });

        // User override wins
        assert_eq!(cfg.resolve_model("-100123", "456"), Some("user-model"));
        // Channel override wins when no user override
        assert_eq!(cfg.resolve_model("-100123", "999"), Some("channel-model"));
        // Account default when no overrides
        assert_eq!(cfg.resolve_model("-100999", "999"), Some("default-model"));
    }

    #[test]
    fn resolve_agent_user_overrides_channel() {
        let mut cfg = TelegramAccountConfig {
            agent_id: Some("default-agent".into()),
            ..Default::default()
        };
        cfg.channel_overrides
            .insert("-100123".into(), ChannelOverride {
                agent_id: Some("channel-agent".into()),
                ..Default::default()
            });
        cfg.user_overrides.insert("456".into(), UserOverride {
            agent_id: Some("user-agent".into()),
            ..Default::default()
        });

        assert_eq!(cfg.resolve_agent_id("-100123", "456"), Some("user-agent"));
        assert_eq!(
            cfg.resolve_agent_id("-100123", "999"),
            Some("channel-agent")
        );
        assert_eq!(
            cfg.resolve_agent_id("-100999", "999"),
            Some("default-agent")
        );
    }

    #[test]
    fn overrides_round_trip() {
        let json = serde_json::json!({
            "token": "123:ABC",
            "channel_overrides": {
                "-100123": { "model": "gpt-4", "agent_id": "group-agent" }
            },
            "user_overrides": {
                "456": { "model": "claude-sonnet", "model_provider": "anthropic", "agent_id": "user-agent" }
            }
        });
        let cfg: TelegramAccountConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.channel_model("-100123"), Some("gpt-4"));
        assert!(cfg.channel_model_provider("-100123").is_none());
        assert_eq!(cfg.channel_agent_id("-100123"), Some("group-agent"));
        assert_eq!(cfg.user_model("456"), Some("claude-sonnet"));
        assert_eq!(cfg.user_model_provider("456"), Some("anthropic"));
        assert_eq!(cfg.user_agent_id("456"), Some("user-agent"));

        // Round-trip preserves overrides
        let value = serde_json::to_value(&cfg).unwrap();
        let cfg2: TelegramAccountConfig = serde_json::from_value(value).unwrap();
        assert_eq!(cfg2.channel_model("-100123"), Some("gpt-4"));
        assert_eq!(cfg2.user_model("456"), Some("claude-sonnet"));
        assert_eq!(cfg2.channel_agent_id("-100123"), Some("group-agent"));
        assert_eq!(cfg2.user_agent_id("456"), Some("user-agent"));
    }

    #[test]
    fn redacted_hides_token() {
        let cfg = TelegramAccountConfig {
            token: Secret::new("123:ABC".into()),
            model: Some("gpt-4o".into()),
            agent_id: Some("research".into()),
            ..Default::default()
        };
        let redacted = serde_json::to_value(RedactedConfig(&cfg)).unwrap();
        assert_eq!(redacted["token"], "[REDACTED]");
        assert_eq!(redacted["model"], "gpt-4o");
        assert_eq!(redacted["agent_id"], "research");
        assert_eq!(
            redacted["stream_mode"],
            serde_json::to_value(&cfg.stream_mode).unwrap()
        );
        assert_eq!(redacted["stream_progress_max_chars"], 3500);

        // Storage path still exposes the token
        let storage = serde_json::to_value(&cfg).unwrap();
        assert_eq!(storage["token"], "123:ABC");
    }

    #[test]
    fn serialize_roundtrip() {
        let cfg = TelegramAccountConfig {
            token: Secret::new("tok".into()),
            dm_policy: DmPolicy::Disabled,
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let cfg2: TelegramAccountConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg2.dm_policy, DmPolicy::Disabled);
        assert_eq!(cfg2.token.expose_secret(), "tok");
    }
}

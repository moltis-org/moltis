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

use crate::client::DEFAULT_SLACK_API_BASE_URL;

/// Per-channel model/provider override.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChannelOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
}

/// Per-user model/provider override.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
}

/// How this Slack account connects to Slack.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    /// Use Socket Mode (requires `app_token`).
    #[default]
    SocketMode,
    /// Use Events API / HTTP webhook (requires `signing_secret`).
    EventsApi,
}

/// Stream mode for Slack responses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamMode {
    /// Edit the placeholder message in-place as tokens arrive.
    #[default]
    EditInPlace,
    /// Use Slack's native chat streaming API (startStream/appendStream/stopStream).
    Native,
    /// Disable streaming — send the full response once complete.
    Off,
}

/// Configuration for a single Slack bot account.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SlackAccountConfig {
    /// Bot user OAuth token (`xoxb-...`).
    #[serde(serialize_with = "secret_serde::serialize_secret")]
    pub bot_token: Secret<String>,

    /// App-level token for Socket Mode (`xapp-...`).
    /// Required when `connection_mode` is `socket_mode`.
    #[serde(serialize_with = "secret_serde::serialize_secret")]
    pub app_token: Secret<String>,

    /// Slack Web API base URL.
    pub api_base_url: String,

    /// How this account connects to Slack.
    pub connection_mode: ConnectionMode,

    /// Signing secret for Events API request verification.
    /// Required when `connection_mode` is `events_api`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "secret_serde::serialize_option_secret"
    )]
    pub signing_secret: Option<Secret<String>>,

    /// DM access policy.
    pub dm_policy: DmPolicy,

    /// Channel/group access policy.
    pub group_policy: GroupPolicy,

    /// Mention activation mode for channels.
    pub mention_mode: MentionMode,

    /// Trigger word matched when `mention_mode = "word"` (case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_word: Option<String>,

    /// How `mention_word` is matched (`"start"` or `"contains"`).
    #[serde(default)]
    pub mention_match: MentionMatch,

    /// DM user allowlist (Slack user IDs).
    #[serde(default)]
    pub allowlist: Vec<String>,

    /// Exact sender IDs allowed to run privileged channel commands.
    /// Empty grants nobody privileged access.
    #[serde(default)]
    pub operators: Vec<String>,

    /// Channel allowlist (Slack channel IDs).
    #[serde(default)]
    pub channel_allowlist: Vec<String>,

    /// Tool audience ceiling for turns outside an operator direct chat
    /// (default: `public`).
    #[serde(default)]
    pub untrusted_audience: UntrustedAudience,

    /// Name policy for turns outside an operator direct chat
    /// (default: `deny_all`).
    #[serde(default)]
    pub untrusted_tools: UntrustedTools,

    /// Default model for this account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,

    /// Provider for the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,

    /// Agent ID override for this account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,

    /// Stream mode for responses.
    pub stream_mode: StreamMode,

    /// Minimum milliseconds between edit-in-place updates.
    pub edit_throttle_ms: u64,

    /// Reply in threads (default: true).
    pub thread_replies: bool,

    /// Render replies as Block Kit blocks (headings, dividers, code, sections)
    /// instead of a single flat mrkdwn message. Falls back to plain text when
    /// content cannot be represented within Slack's limits. Default: false.
    pub rich_blocks: bool,

    /// Acknowledge inbound messages with emoji reactions (👀 on receipt, ✅ on
    /// success, ❌ on error). Only applied when the bot is directly addressed
    /// (DM or @mention). Default: true.
    pub ack_reactions: bool,

    /// Route inbound emoji reactions from users into the agent as messages
    /// (e.g. "react ✅ to approve"). The bot's own acknowledgment reactions are
    /// always ignored. Default: false.
    pub reaction_triggers: bool,

    /// When `reaction_triggers` is enabled, only these emoji (shortcodes, no
    /// colons — e.g. `white_check_mark`) trigger the agent. Empty means any
    /// emoji triggers. Default: empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reaction_trigger_emojis: Vec<String>,

    /// Per-channel model/provider overrides (channel_id -> override).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub channel_overrides: HashMap<String, ChannelOverride>,

    /// Per-user model/provider overrides (user_id -> override).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub user_overrides: HashMap<String, UserOverride>,

    /// Enable OTP self-approval for non-allowlisted DM users.
    pub otp_self_approval: bool,

    /// Cooldown in seconds after failed OTP attempts.
    pub otp_cooldown_secs: u64,
}

impl std::fmt::Debug for SlackAccountConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlackAccountConfig")
            .field("bot_token", &"[REDACTED]")
            .field("app_token", &"[REDACTED]")
            .field("api_base_url", &self.api_base_url)
            .field("connection_mode", &self.connection_mode)
            .field(
                "signing_secret",
                &self.signing_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("dm_policy", &self.dm_policy)
            .field("group_policy", &self.group_policy)
            .field("mention_mode", &self.mention_mode)
            .field("mention_word", &self.mention_word)
            .field("mention_match", &self.mention_match)
            .field("allowlist", &self.allowlist)
            .field("operators", &self.operators)
            .field("channel_allowlist", &self.channel_allowlist)
            .field("untrusted_audience", &self.untrusted_audience)
            .field("untrusted_tools", &self.untrusted_tools)
            .field("model", &self.model)
            .field("model_provider", &self.model_provider)
            .field("agent_id", &self.agent_id)
            .field("stream_mode", &self.stream_mode)
            .field("edit_throttle_ms", &self.edit_throttle_ms)
            .field("thread_replies", &self.thread_replies)
            .field("rich_blocks", &self.rich_blocks)
            .field("ack_reactions", &self.ack_reactions)
            .field("reaction_triggers", &self.reaction_triggers)
            .field("reaction_trigger_emojis", &self.reaction_trigger_emojis)
            .field("channel_overrides", &self.channel_overrides)
            .field("user_overrides", &self.user_overrides)
            .field("otp_self_approval", &self.otp_self_approval)
            .field("otp_cooldown_secs", &self.otp_cooldown_secs)
            .finish()
    }
}

impl Default for SlackAccountConfig {
    fn default() -> Self {
        Self {
            bot_token: Secret::new(String::new()),
            app_token: Secret::new(String::new()),
            api_base_url: DEFAULT_SLACK_API_BASE_URL.to_string(),
            connection_mode: ConnectionMode::SocketMode,
            signing_secret: None,
            dm_policy: DmPolicy::Allowlist,
            group_policy: GroupPolicy::Open,
            mention_mode: MentionMode::Mention,
            mention_word: None,
            mention_match: MentionMatch::default(),
            allowlist: Vec::new(),
            operators: Vec::new(),
            channel_allowlist: Vec::new(),
            untrusted_audience: UntrustedAudience::default(),
            untrusted_tools: UntrustedTools::default(),
            model: None,
            model_provider: None,
            agent_id: None,
            stream_mode: StreamMode::EditInPlace,
            edit_throttle_ms: 500,
            thread_replies: true,
            rich_blocks: false,
            ack_reactions: true,
            reaction_triggers: false,
            reaction_trigger_emojis: Vec::new(),
            channel_overrides: HashMap::new(),
            user_overrides: HashMap::new(),
            otp_self_approval: true,
            otp_cooldown_secs: 300,
        }
    }
}

impl ChannelConfigView for SlackAccountConfig {
    fn allowlist(&self) -> &[String] {
        &self.allowlist
    }

    fn operators(&self) -> &[String] {
        &self.operators
    }

    fn group_allowlist(&self) -> &[String] {
        &self.channel_allowlist
    }

    fn untrusted_audience(&self) -> UntrustedAudience {
        self.untrusted_audience
    }

    fn untrusted_tools(&self) -> UntrustedTools {
        self.untrusted_tools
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
}

/// Wrapper that serializes secret fields as `"[REDACTED]"` for API responses.
pub struct RedactedConfig<'a>(pub &'a SlackAccountConfig);

impl Serialize for RedactedConfig<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let c = self.0;
        let mut count = 21; // always-present fields
        count += c.mention_word.is_some() as usize;
        count += c.signing_secret.is_some() as usize;
        count += !c.reaction_trigger_emojis.is_empty() as usize;
        count += c.model.is_some() as usize;
        count += c.model_provider.is_some() as usize;
        count += c.agent_id.is_some() as usize;
        count += !c.channel_overrides.is_empty() as usize;
        count += !c.user_overrides.is_empty() as usize;
        let mut s = serializer.serialize_struct("SlackAccountConfig", count)?;
        s.serialize_field("bot_token", secret_serde::REDACTED)?;
        s.serialize_field("app_token", secret_serde::REDACTED)?;
        s.serialize_field("api_base_url", &c.api_base_url)?;
        s.serialize_field("connection_mode", &c.connection_mode)?;
        if c.signing_secret.is_some() {
            s.serialize_field("signing_secret", secret_serde::REDACTED)?;
        }
        s.serialize_field("dm_policy", &c.dm_policy)?;
        s.serialize_field("group_policy", &c.group_policy)?;
        s.serialize_field("mention_mode", &c.mention_mode)?;
        if c.mention_word.is_some() {
            s.serialize_field("mention_word", &c.mention_word)?;
        }
        s.serialize_field("mention_match", &c.mention_match)?;
        s.serialize_field("allowlist", &c.allowlist)?;
        s.serialize_field("operators", &c.operators)?;
        s.serialize_field("channel_allowlist", &c.channel_allowlist)?;
        s.serialize_field("untrusted_audience", &c.untrusted_audience)?;
        s.serialize_field("untrusted_tools", &c.untrusted_tools)?;
        if c.model.is_some() {
            s.serialize_field("model", &c.model)?;
        }
        if c.model_provider.is_some() {
            s.serialize_field("model_provider", &c.model_provider)?;
        }
        if c.agent_id.is_some() {
            s.serialize_field("agent_id", &c.agent_id)?;
        }
        s.serialize_field("stream_mode", &c.stream_mode)?;
        s.serialize_field("edit_throttle_ms", &c.edit_throttle_ms)?;
        s.serialize_field("thread_replies", &c.thread_replies)?;
        s.serialize_field("rich_blocks", &c.rich_blocks)?;
        s.serialize_field("ack_reactions", &c.ack_reactions)?;
        s.serialize_field("reaction_triggers", &c.reaction_triggers)?;
        if !c.reaction_trigger_emojis.is_empty() {
            s.serialize_field("reaction_trigger_emojis", &c.reaction_trigger_emojis)?;
        }
        if !c.channel_overrides.is_empty() {
            s.serialize_field("channel_overrides", &c.channel_overrides)?;
        }
        if !c.user_overrides.is_empty() {
            s.serialize_field("user_overrides", &c.user_overrides)?;
        }
        s.serialize_field("otp_self_approval", &c.otp_self_approval)?;
        s.serialize_field("otp_cooldown_secs", &c.otp_cooldown_secs)?;
        s.end()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;

    #[test]
    fn default_config_round_trips() {
        let cfg = SlackAccountConfig::default();
        let json = serde_json::to_value(&cfg).unwrap();
        let _: SlackAccountConfig = serde_json::from_value(json).unwrap();
    }

    #[test]
    fn config_view_defaults() {
        let cfg = SlackAccountConfig::default();
        assert!(cfg.allowlist().is_empty());
        assert!(cfg.group_allowlist().is_empty());
        assert_eq!(cfg.dm_policy(), DmPolicy::Allowlist);
        assert_eq!(cfg.group_policy(), GroupPolicy::Open);
        assert_eq!(cfg.untrusted_audience(), UntrustedAudience::Public);
        assert_eq!(cfg.untrusted_tools(), UntrustedTools::DenyAll);
        assert!(cfg.model().is_none());
        assert!(cfg.model_provider().is_none());
    }

    #[test]
    fn config_with_tokens_round_trip() {
        let json = serde_json::json!({
            "bot_token": "xoxb-test-token",
            "app_token": "xapp-test-token",
            "dm_policy": "open",
            "group_policy": "allowlist",
            "mention_mode": "always",
            "allowlist": ["U123", "U456"],
            "channel_allowlist": ["C789"],
            "model": "claude-sonnet-4-20250514",
            "model_provider": "anthropic",
            "stream_mode": "edit_in_place",
            "edit_throttle_ms": 300,
            "thread_replies": false,
        });
        let cfg: SlackAccountConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.bot_token.expose_secret(), "xoxb-test-token");
        assert_eq!(cfg.app_token.expose_secret(), "xapp-test-token");
        assert_eq!(cfg.api_base_url, DEFAULT_SLACK_API_BASE_URL);
        assert_eq!(cfg.dm_policy, DmPolicy::Open);
        assert_eq!(cfg.group_policy, GroupPolicy::Allowlist);
        assert_eq!(cfg.mention_mode, MentionMode::Always);
        assert_eq!(cfg.allowlist, vec!["U123", "U456"]);
        assert_eq!(cfg.channel_allowlist, vec!["C789"]);
        assert_eq!(cfg.model.as_deref(), Some("claude-sonnet-4-20250514"));
        assert_eq!(cfg.stream_mode, StreamMode::EditInPlace);
        assert_eq!(cfg.edit_throttle_ms, 300);
        assert!(!cfg.thread_replies);

        // Round-trip
        let value = serde_json::to_value(&cfg).unwrap();
        let _: SlackAccountConfig = serde_json::from_value(value).unwrap();
    }

    #[test]
    fn stream_mode_off() {
        let json = serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
            "stream_mode": "off",
        });
        let cfg: SlackAccountConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.stream_mode, StreamMode::Off);
    }

    #[test]
    fn stream_mode_native() {
        let json = serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
            "stream_mode": "native",
        });
        let cfg: SlackAccountConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.stream_mode, StreamMode::Native);
    }

    #[test]
    fn debug_redacts_tokens() {
        let cfg = SlackAccountConfig {
            bot_token: Secret::new("super-secret-bot".into()),
            app_token: Secret::new("super-secret-app".into()),
            ..Default::default()
        };
        let debug = format!("{cfg:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("super-secret-bot"));
        assert!(!debug.contains("super-secret-app"));
    }

    #[test]
    fn defaults_are_sensible() {
        let cfg = SlackAccountConfig::default();
        assert_eq!(cfg.connection_mode, ConnectionMode::SocketMode);
        assert!(cfg.signing_secret.is_none());
        assert_eq!(cfg.stream_mode, StreamMode::EditInPlace);
        assert_eq!(cfg.edit_throttle_ms, 500);
        assert!(cfg.thread_replies);
        assert!(cfg.ack_reactions);
        assert!(!cfg.rich_blocks);
        assert!(cfg.otp_self_approval);
        assert_eq!(cfg.otp_cooldown_secs, 300);
        assert_eq!(cfg.mention_mode, MentionMode::Mention);
        assert_eq!(cfg.api_base_url, DEFAULT_SLACK_API_BASE_URL);
        assert!(cfg.channel_overrides.is_empty());
        assert!(cfg.user_overrides.is_empty());
    }

    #[test]
    fn ack_reactions_round_trip_and_redaction() {
        // Defaults to true when absent.
        let cfg: SlackAccountConfig = serde_json::from_value(serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
        }))
        .unwrap();
        assert!(cfg.ack_reactions);

        // Explicit false round-trips through the redacted view.
        let cfg: SlackAccountConfig = serde_json::from_value(serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
            "ack_reactions": false,
        }))
        .unwrap();
        assert!(!cfg.ack_reactions);
        let redacted = serde_json::to_value(RedactedConfig(&cfg)).unwrap();
        assert_eq!(redacted["ack_reactions"], serde_json::json!(false));
    }

    #[test]
    fn untrusted_tool_ceiling_round_trips_and_redacts() {
        let cfg: SlackAccountConfig = serde_json::from_value(serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
            "untrusted_audience": "trusted",
            "untrusted_tools": "policy",
        }))
        .unwrap();

        assert_eq!(cfg.untrusted_audience(), UntrustedAudience::Trusted);
        assert_eq!(cfg.untrusted_tools(), UntrustedTools::Policy);

        let stored = serde_json::to_value(&cfg).unwrap();
        let round_tripped: SlackAccountConfig = serde_json::from_value(stored).unwrap();
        assert_eq!(
            round_tripped.untrusted_audience(),
            UntrustedAudience::Trusted
        );
        assert_eq!(round_tripped.untrusted_tools(), UntrustedTools::Policy);

        let redacted = serde_json::to_value(RedactedConfig(&round_tripped)).unwrap();
        assert_eq!(redacted["untrusted_audience"], "trusted");
        assert_eq!(redacted["untrusted_tools"], "policy");
    }

    #[test]
    fn invalid_untrusted_tool_ceiling_is_rejected() {
        let invalid_audience = serde_json::json!({ "untrusted_audience": "everyone" });
        assert!(serde_json::from_value::<SlackAccountConfig>(invalid_audience).is_err());

        let invalid_tools = serde_json::json!({ "untrusted_tools": "allow_all" });
        assert!(serde_json::from_value::<SlackAccountConfig>(invalid_tools).is_err());
    }

    #[test]
    fn connection_mode_events_api_round_trip() {
        let json = serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "",
            "connection_mode": "events_api",
            "signing_secret": "abc123secret",
        });
        let cfg: SlackAccountConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.connection_mode, ConnectionMode::EventsApi);
        assert_eq!(
            cfg.signing_secret.as_ref().unwrap().expose_secret(),
            "abc123secret"
        );

        // Round-trip
        let value = serde_json::to_value(&cfg).unwrap();
        let cfg2: SlackAccountConfig = serde_json::from_value(value).unwrap();
        assert_eq!(cfg2.connection_mode, ConnectionMode::EventsApi);
        assert_eq!(
            cfg2.signing_secret.as_ref().unwrap().expose_secret(),
            "abc123secret"
        );
    }

    #[test]
    fn redacted_hides_all_secrets() {
        let cfg = SlackAccountConfig {
            bot_token: Secret::new("xoxb-secret".into()),
            app_token: Secret::new("xapp-secret".into()),
            signing_secret: Some(Secret::new("sign-secret".into())),
            model: Some("gpt-4o".into()),
            ..Default::default()
        };
        let redacted = serde_json::to_value(RedactedConfig(&cfg)).unwrap();
        assert_eq!(redacted["bot_token"], "[REDACTED]");
        assert_eq!(redacted["app_token"], "[REDACTED]");
        assert_eq!(redacted["signing_secret"], "[REDACTED]");
        assert_eq!(redacted["api_base_url"], DEFAULT_SLACK_API_BASE_URL);
        // Non-secret fields preserved
        assert_eq!(redacted["model"], "gpt-4o");
        assert!(redacted["thread_replies"].is_boolean());

        // Storage path still exposes secrets
        let storage = serde_json::to_value(&cfg).unwrap();
        assert_eq!(storage["bot_token"], "xoxb-secret");
        assert_eq!(storage["app_token"], "xapp-secret");
        assert_eq!(storage["signing_secret"], "sign-secret");
    }

    #[test]
    fn otp_fields_round_trip() {
        let json = serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
            "otp_self_approval": false,
            "otp_cooldown_secs": 60,
        });
        let cfg: SlackAccountConfig = serde_json::from_value(json).unwrap();
        assert!(!cfg.otp_self_approval);
        assert_eq!(cfg.otp_cooldown_secs, 60);

        let value = serde_json::to_value(&cfg).unwrap();
        let cfg2: SlackAccountConfig = serde_json::from_value(value).unwrap();
        assert!(!cfg2.otp_self_approval);
        assert_eq!(cfg2.otp_cooldown_secs, 60);
    }

    #[test]
    fn redacted_omits_none_signing_secret() {
        let cfg = SlackAccountConfig::default();
        let redacted = serde_json::to_value(RedactedConfig(&cfg)).unwrap();
        assert!(redacted.get("signing_secret").is_none());
    }

    #[test]
    fn custom_api_base_url_round_trips_and_redacts() {
        let json = serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
            "api_base_url": "https://proxy.example/api",
        });
        let cfg: SlackAccountConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.api_base_url, "https://proxy.example/api");

        let value = serde_json::to_value(&cfg).unwrap();
        let cfg2: SlackAccountConfig = serde_json::from_value(value).unwrap();
        assert_eq!(cfg2.api_base_url, "https://proxy.example/api");

        let redacted = serde_json::to_value(RedactedConfig(&cfg2)).unwrap();
        assert_eq!(redacted["api_base_url"], "https://proxy.example/api");
    }

    #[test]
    fn debug_redacts_signing_secret() {
        let cfg = SlackAccountConfig {
            signing_secret: Some(Secret::new("very-secret".into())),
            ..Default::default()
        };
        let debug = format!("{cfg:?}");
        assert!(!debug.contains("very-secret"));
        assert!(debug.contains("[REDACTED]"));
    }

    #[test]
    fn resolve_model_user_overrides_channel() {
        let mut cfg = SlackAccountConfig {
            model: Some("default-model".into()),
            ..Default::default()
        };
        cfg.channel_overrides
            .insert("C123".into(), ChannelOverride {
                model: Some("channel-model".into()),
                ..Default::default()
            });
        cfg.user_overrides.insert("U456".into(), UserOverride {
            model: Some("user-model".into()),
            ..Default::default()
        });

        // User override wins
        assert_eq!(cfg.resolve_model("C123", "U456"), Some("user-model"));
        // Channel override wins when no user override
        assert_eq!(cfg.resolve_model("C123", "U999"), Some("channel-model"));
        // Account default when no overrides
        assert_eq!(cfg.resolve_model("C999", "U999"), Some("default-model"));
    }

    #[test]
    fn overrides_round_trip() {
        let json = serde_json::json!({
            "bot_token": "xoxb-test",
            "app_token": "xapp-test",
            "channel_overrides": {
                "C123": { "model": "gpt-4" }
            },
            "user_overrides": {
                "U456": { "model": "claude-sonnet", "model_provider": "anthropic" }
            }
        });
        let cfg: SlackAccountConfig = serde_json::from_value(json).unwrap();
        assert_eq!(cfg.channel_model("C123"), Some("gpt-4"));
        assert!(cfg.channel_model_provider("C123").is_none());
        assert_eq!(cfg.user_model("U456"), Some("claude-sonnet"));
        assert_eq!(cfg.user_model_provider("U456"), Some("anthropic"));

        // Round-trip preserves overrides
        let value = serde_json::to_value(&cfg).unwrap();
        let cfg2: SlackAccountConfig = serde_json::from_value(value).unwrap();
        assert_eq!(cfg2.channel_model("C123"), Some("gpt-4"));
        assert_eq!(cfg2.user_model("U456"), Some("claude-sonnet"));
    }
}

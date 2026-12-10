//! Outbound chat access-policy evaluation for channel-bound turns.
//!
//! Inbound channel messages pass through each adapter's own access gate
//! (`dm_policy`/`allowlist`, `group_policy`/`group_allowlist`, mention mode).
//! Non-gateway turns (web UI, cron, webhooks, `sessions_send`) running on a
//! channel-bound session bypass those inbound adapters, so before delivering
//! their replies back to the bound chat we evaluate the account's chat access
//! policy here, failing closed whenever permission cannot be verified.
//!
//! Access-policy scope selection is deliberately decoupled from
//! [`ChannelReplyTarget::is_shared_chat`], which governs tool/private-context
//! trust rather than whether `dm_policy` or `group_policy` applies (for
//! example, telephony calls are always untrusted because caller ID is
//! spoofable, yet are governed by `dm_policy` / `inbound_policy`, whereas
//! Microsoft Teams targets do not encode DM-vs-group topology and must fail
//! closed).

use thiserror::Error;

use crate::{
    config_view::ChannelConfigView,
    gating::{self, DmPolicy, GroupPolicy},
    plugin::{ChannelReplyTarget, ChannelType},
};

/// Reason outbound delivery to a channel chat was refused by policy.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChannelChatAccessDenial {
    /// Channel registry is unavailable in this runtime.
    #[error("channel registry unavailable")]
    RegistryUnavailable,
    /// Target channel account is not active, unknown, or mismatches channel type.
    #[error("channel account is not configured or active")]
    AccountNotConfigured,
    /// Conversation kind (DM vs group) cannot be verified for this channel target.
    #[error("conversation kind cannot be verified for this channel target")]
    ConversationKindUnverifiable,
    /// Direct messages are disabled for this channel account.
    #[error("DMs are disabled for this channel account")]
    DmsDisabled,
    /// Direct chat is not permitted by the account's DM allowlist.
    #[error("DM chat is not permitted by the account allowlist")]
    DmNotOnAllowlist,
    /// Group/shared chats are disabled for this channel account.
    #[error("group chats are disabled for this channel account")]
    GroupsDisabled,
    /// Group/shared chat is not permitted by the account's group allowlist.
    #[error("group chat is not permitted by the account allowlist")]
    GroupNotOnAllowlist,
}

/// Which account access policy governs a [`ChannelReplyTarget`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccessPolicyScope {
    Dm,
    Group,
    /// Require both `dm_policy` and `group_policy` to allow the target.
    ///
    /// Used when a stored `direct_chat: true` hint could have gone stale after
    /// the room topology changed (for example, a Matrix 1:1 DM room that later
    /// gained a third member while keeping the same `!room:server` ID).
    DmAndGroup,
    Unverifiable,
}

/// Resolve whether `target` is governed by `dm_policy` or `group_policy`.
///
/// Separate from [`ChannelReplyTarget::is_shared_chat`] so trust-only rules
/// (like telephony caller-ID spoofing or Teams' lack of topology hints) cannot
/// route a target to the wrong access policy.
fn resolve_access_policy_scope(target: &ChannelReplyTarget) -> AccessPolicyScope {
    let chat_id = target.chat_id.as_str();
    if chat_id.is_empty() {
        return AccessPolicyScope::Unverifiable;
    }

    match target.channel_type {
        ChannelType::Telegram => {
            if chat_id.chars().all(|c| c.is_ascii_digit()) {
                AccessPolicyScope::Dm
            } else if chat_id.starts_with('-')
                && chat_id.len() > 1
                && chat_id[1..].chars().all(|c| c.is_ascii_digit())
            {
                AccessPolicyScope::Group
            } else {
                AccessPolicyScope::Unverifiable
            }
        },
        ChannelType::Signal => {
            if chat_id.starts_with("group:") {
                AccessPolicyScope::Group
            } else {
                AccessPolicyScope::Dm
            }
        },
        ChannelType::Slack => {
            if chat_id.starts_with('D') {
                AccessPolicyScope::Dm
            } else if chat_id.starts_with('C') || chat_id.starts_with('G') {
                AccessPolicyScope::Group
            } else {
                AccessPolicyScope::Unverifiable
            }
        },
        ChannelType::Whatsapp => {
            // WhatsApp DMs use `@s.whatsapp.net` / `@lid` JIDs, or a bare
            // ASCII-digit phone number for owner self-chat sessions (resolved
            // to `<number>@s.whatsapp.net` by WhatsApp outbound).
            if chat_id.ends_with("@s.whatsapp.net")
                || chat_id.ends_with("@lid")
                || chat_id.chars().all(|c| c.is_ascii_digit())
            {
                AccessPolicyScope::Dm
            } else if chat_id.ends_with("@g.us") {
                AccessPolicyScope::Group
            } else {
                AccessPolicyScope::Unverifiable
            }
        },
        ChannelType::Nostr => {
            if chat_id.starts_with("group:") {
                AccessPolicyScope::Group
            } else {
                AccessPolicyScope::Dm
            }
        },
        // Discord 1:1 DM channels (`ChannelType::Private`) have immutable
        // topology — adding a third user creates a distinct group channel ID.
        ChannelType::Discord => {
            if target.direct_chat {
                AccessPolicyScope::Dm
            } else {
                AccessPolicyScope::Group
            }
        },
        // Matrix rooms keep the same `!room:server` ID if a third user is later
        // invited or joins, so a serialized `direct_chat: true` snapshot in
        // `channel_binding` can go stale. Require both `dm_policy` and
        // `group_policy` to permit the room so stale DM snapshots cannot bypass
        // `group_policy` / `group_allowlist`.
        ChannelType::Matrix => {
            if target.direct_chat {
                AccessPolicyScope::DmAndGroup
            } else {
                AccessPolicyScope::Group
            }
        },
        // Telephony calls are always 1:1 calls governed by `dm_policy`
        // (`inbound_policy`) and caller `allowlist`, even though caller ID is
        // untrusted for tool/private-context privilege (`is_shared_chat() == true`).
        ChannelType::Telephony => AccessPolicyScope::Dm,
        // Microsoft Teams chat IDs do not carry DM-vs-group topology into
        // `ChannelReplyTarget`, so applying `group_policy` could bypass
        // `dm_policy = disabled` on personal chats. Fail closed.
        ChannelType::MsTeams => AccessPolicyScope::Unverifiable,
    }
}

/// Check whether `target` is permitted by `config`'s chat access policy.
///
/// Fails closed when:
/// - The target's conversation kind (DM vs group) cannot be verified (e.g.
///   Microsoft Teams or malformed chat IDs).
/// - The chat's policy is `Disabled`.
/// - The policy is `Allowlist` and the allowlist is empty.
/// - The policy is `Allowlist` and `target.chat_id` is not on the allowlist, or
///   the platform's allowlist is keyed by a different identifier space (e.g.
///   Discord guild IDs vs channel IDs, or Slack/Discord/Matrix user IDs vs
///   room/DM channel IDs) so membership cannot be verified from the reply
///   target alone.
pub fn check_channel_chat_access(
    target: &ChannelReplyTarget,
    config: &dyn ChannelConfigView,
) -> Result<(), ChannelChatAccessDenial> {
    match resolve_access_policy_scope(target) {
        AccessPolicyScope::Dm => check_dm_chat_access(target, config),
        AccessPolicyScope::Group => check_group_chat_access(target, config),
        AccessPolicyScope::DmAndGroup => {
            check_dm_chat_access(target, config)?;
            check_group_chat_access(target, config)
        },
        AccessPolicyScope::Unverifiable => {
            Err(ChannelChatAccessDenial::ConversationKindUnverifiable)
        },
    }
}

fn check_group_chat_access(
    target: &ChannelReplyTarget,
    config: &dyn ChannelConfigView,
) -> Result<(), ChannelChatAccessDenial> {
    match config.group_policy() {
        GroupPolicy::Disabled => Err(ChannelChatAccessDenial::GroupsDisabled),
        GroupPolicy::Open => Ok(()),
        GroupPolicy::Allowlist => {
            let allowlist = config.group_allowlist();
            if allowlist.is_empty() {
                return Err(ChannelChatAccessDenial::GroupNotOnAllowlist);
            }
            let allowed = match target.channel_type {
                // Signal and Nostr store group targets as `group:<id>`, while
                // `group_allowlist` / `groups` stores bare `<id>` (accept either).
                ChannelType::Signal | ChannelType::Nostr => {
                    let bare = target
                        .chat_id
                        .strip_prefix("group:")
                        .unwrap_or(&target.chat_id);
                    gating::is_allowed(bare, allowlist)
                        || gating::is_allowed(&target.chat_id, allowlist)
                },
                // Discord's `group_allowlist` holds guild IDs, whereas
                // `target.chat_id` is a channel snowflake. Without a verified
                // guild ID we cannot prove membership, so fail closed.
                ChannelType::Discord => false,
                _ => gating::is_allowed(&target.chat_id, allowlist),
            };
            if allowed {
                Ok(())
            } else {
                Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
            }
        },
    }
}

fn check_dm_chat_access(
    target: &ChannelReplyTarget,
    config: &dyn ChannelConfigView,
) -> Result<(), ChannelChatAccessDenial> {
    match config.dm_policy() {
        DmPolicy::Disabled => Err(ChannelChatAccessDenial::DmsDisabled),
        DmPolicy::Open => Ok(()),
        DmPolicy::Allowlist => {
            let allowlist = config.allowlist();
            if allowlist.is_empty() {
                return Err(ChannelChatAccessDenial::DmNotOnAllowlist);
            }
            let allowed = match target.channel_type {
                // Slack DM `chat_id` is a DM channel ID (`D...`), Discord DM
                // `chat_id` is a DM channel snowflake, and Matrix DM `chat_id`
                // is a room ID (`!room:server`), whereas their DM allowlists
                // contain user IDs. Fail closed since peer membership cannot be
                // proved from `chat_id` alone.
                ChannelType::Slack | ChannelType::Discord | ChannelType::Matrix => false,
                _ => config.sender_on_allowlist(&target.chat_id),
            };
            if allowed {
                Ok(())
            } else {
                Err(ChannelChatAccessDenial::DmNotOnAllowlist)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct MockConfig {
        dm_policy: DmPolicy,
        allowlist: Vec<String>,
        group_policy: GroupPolicy,
        group_allowlist: Vec<String>,
    }

    impl Default for MockConfig {
        fn default() -> Self {
            Self {
                dm_policy: DmPolicy::Disabled,
                allowlist: Vec::new(),
                group_policy: GroupPolicy::Disabled,
                group_allowlist: Vec::new(),
            }
        }
    }

    impl ChannelConfigView for MockConfig {
        fn allowlist(&self) -> &[String] {
            &self.allowlist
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
            None
        }

        fn model_provider(&self) -> Option<&str> {
            None
        }
    }

    fn target(channel_type: ChannelType, chat_id: &str, direct_chat: bool) -> ChannelReplyTarget {
        ChannelReplyTarget {
            channel_type,
            account_id: "acct".into(),
            chat_id: chat_id.into(),
            message_id: None,
            thread_id: None,
            ack_message_id: None,
            direct_chat,
        }
    }

    #[test]
    fn whatsapp_group_allowlist_blocks_unlisted_and_allows_listed() {
        let cfg = MockConfig {
            dm_policy: DmPolicy::Disabled,
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec!["allowed-group@g.us".into()],
            ..Default::default()
        };

        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "unlisted-group@g.us", false),
                &cfg,
            ),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "allowed-group@g.us", false),
                &cfg,
            ),
            Ok(())
        );
    }

    #[test]
    fn whatsapp_dm_policy_checks_phone_and_jid() {
        let disabled = MockConfig {
            dm_policy: DmPolicy::Disabled,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "15551234567@s.whatsapp.net", false),
                &disabled,
            ),
            Err(ChannelChatAccessDenial::DmsDisabled)
        );

        let allowlisted = MockConfig {
            dm_policy: DmPolicy::Allowlist,
            allowlist: vec!["15551234567".into()],
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "15551234567@s.whatsapp.net", false),
                &allowlisted,
            ),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "15559999999@s.whatsapp.net", false),
                &allowlisted,
            ),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );
    }

    #[test]
    fn whatsapp_bare_phone_self_chat_uses_dm_policy() {
        let open_dm = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Disabled,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "15551234567", false),
                &open_dm
            ),
            Ok(())
        );

        let allowlisted_dm = MockConfig {
            dm_policy: DmPolicy::Allowlist,
            allowlist: vec!["15551234567".into()],
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "15551234567", false),
                &allowlisted_dm,
            ),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "15559999999", false),
                &allowlisted_dm,
            ),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );

        let disabled_dm = MockConfig {
            dm_policy: DmPolicy::Disabled,
            group_policy: GroupPolicy::Open,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "15551234567", false),
                &disabled_dm,
            ),
            Err(ChannelChatAccessDenial::DmsDisabled)
        );
    }

    #[test]
    fn empty_allowlists_fail_closed() {
        let cfg = MockConfig {
            dm_policy: DmPolicy::Allowlist,
            allowlist: vec![],
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec![],
        };
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Telegram, "12345", false), &cfg),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Telegram, "-100123", false), &cfg),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );
    }

    #[test]
    fn telegram_dm_and_group_policies_enforced() {
        let cfg = MockConfig {
            dm_policy: DmPolicy::Allowlist,
            allowlist: vec!["12345".into()],
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec!["-100999".into()],
        };
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Telegram, "12345", false), &cfg),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Telegram, "99999", false), &cfg),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Telegram, "-100999", false), &cfg),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Telegram, "-100111", false), &cfg),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );
    }

    #[test]
    fn signal_and_nostr_groups_strip_group_prefix() {
        let cfg = MockConfig {
            dm_policy: DmPolicy::Disabled,
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec!["ops-room".into()],
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Signal, "group:ops-room", false), &cfg),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Signal, "group:other", false), &cfg),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Nostr, "group:ops-room", false), &cfg),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Nostr, "group:other", false), &cfg),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );
    }

    #[test]
    fn matrix_and_slack_rooms_check_allowlist_and_dms_fail_closed_on_user_allowlist() {
        let cfg = MockConfig {
            dm_policy: DmPolicy::Allowlist,
            allowlist: vec!["@alice:example.org".into(), "U123".into()],
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec!["!allowed:example.org".into(), "C123".into()],
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Matrix, "!allowed:example.org", false),
                &cfg,
            ),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Matrix, "!denied:example.org", false),
                &cfg,
            ),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Matrix, "!dm:example.org", true), &cfg),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Slack, "C123", false), &cfg),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Slack, "C999", false), &cfg),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Slack, "D123", false), &cfg),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );
    }

    #[test]
    fn discord_allowlist_policies_fail_closed_while_open_and_disabled_apply() {
        let allowlist_cfg = MockConfig {
            dm_policy: DmPolicy::Allowlist,
            allowlist: vec!["12345".into()],
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec!["12345".into()],
        };
        // Even if the snowflake happens to match a string, Discord's allowlists
        // are user/guild IDs rather than channel IDs — must fail closed.
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Discord, "12345", true), &allowlist_cfg),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Discord, "12345", false),
                &allowlist_cfg,
            ),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );

        let open_cfg = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Open,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Discord, "12345", true), &open_cfg),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Discord, "12345", false), &open_cfg),
            Ok(())
        );

        let disabled_cfg = MockConfig::default();
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Discord, "12345", true), &disabled_cfg),
            Err(ChannelChatAccessDenial::DmsDisabled)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Discord, "12345", false), &disabled_cfg),
            Err(ChannelChatAccessDenial::GroupsDisabled)
        );
    }

    #[test]
    fn msteams_fails_closed_even_when_group_policy_is_open() {
        // Teams targets do not distinguish personal DMs from group chats, so a
        // personal chat must never bypass `dm_policy = Disabled` via `group_policy = Open`.
        let dm_disabled_group_open = MockConfig {
            dm_policy: DmPolicy::Disabled,
            group_policy: GroupPolicy::Open,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::MsTeams, "a:personal-chat", false),
                &dm_disabled_group_open,
            ),
            Err(ChannelChatAccessDenial::ConversationKindUnverifiable)
        );

        let both_open = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Open,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::MsTeams, "19:group@thread.v2", false),
                &both_open,
            ),
            Err(ChannelChatAccessDenial::ConversationKindUnverifiable)
        );
    }

    #[test]
    fn telephony_uses_dm_policy_even_though_group_policy_is_disabled() {
        let open_calls = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Disabled,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Telephony, "+15551234567", false),
                &open_calls
            ),
            Ok(())
        );

        let allowlisted_calls = MockConfig {
            dm_policy: DmPolicy::Allowlist,
            allowlist: vec!["+15551234567".into()],
            group_policy: GroupPolicy::Disabled,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Telephony, "+15551234567", false),
                &allowlisted_calls,
            ),
            Ok(())
        );
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Telephony, "+15559999999", false),
                &allowlisted_calls,
            ),
            Err(ChannelChatAccessDenial::DmNotOnAllowlist)
        );

        let disabled_calls = MockConfig::default();
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Telephony, "+15551234567", false),
                &disabled_calls,
            ),
            Err(ChannelChatAccessDenial::DmsDisabled)
        );
    }

    #[test]
    fn malformed_or_unrecognized_chat_ids_fail_closed() {
        let open_all = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Open,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Telegram, "not-a-number", false),
                &open_all
            ),
            Err(ChannelChatAccessDenial::ConversationKindUnverifiable)
        );
        assert_eq!(
            check_channel_chat_access(
                &target(ChannelType::Whatsapp, "status@broadcast", false),
                &open_all,
            ),
            Err(ChannelChatAccessDenial::ConversationKindUnverifiable)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Slack, "X123", false), &open_all),
            Err(ChannelChatAccessDenial::ConversationKindUnverifiable)
        );
        assert_eq!(
            check_channel_chat_access(&target(ChannelType::Telegram, "", false), &open_all),
            Err(ChannelChatAccessDenial::ConversationKindUnverifiable)
        );
    }

    #[tokio::test]
    async fn registry_check_chat_access_enforces_account_policy_and_fails_closed() {
        use {
            crate::{
                Result,
                plugin::{
                    ChannelOutbound, ChannelPlugin, ChannelStatus, ChannelStreamOutbound,
                    StreamReceiver,
                },
                registry::ChannelRegistry,
            },
            async_trait::async_trait,
            moltis_common::types::ReplyPayload,
            std::{
                collections::HashMap,
                sync::{Arc, Mutex},
            },
            tokio::sync::RwLock,
        };

        struct NoopOutbound;

        #[async_trait]
        impl ChannelOutbound for NoopOutbound {
            async fn send_text(&self, _: &str, _: &str, _: &str, _: Option<&str>) -> Result<()> {
                Ok(())
            }

            async fn send_media(
                &self,
                _: &str,
                _: &str,
                _: &ReplyPayload,
                _: Option<&str>,
            ) -> Result<()> {
                Ok(())
            }
        }

        struct NoopStream;

        #[async_trait]
        impl ChannelStreamOutbound for NoopStream {
            async fn send_stream(
                &self,
                _: &str,
                _: &str,
                _: Option<&str>,
                _: StreamReceiver,
            ) -> Result<()> {
                Ok(())
            }
        }

        struct PolicyPlugin {
            id: String,
            configs: Mutex<HashMap<String, MockConfig>>,
        }

        #[async_trait]
        impl ChannelPlugin for PolicyPlugin {
            fn id(&self) -> &str {
                &self.id
            }

            fn name(&self) -> &str {
                &self.id
            }

            async fn start_account(
                &mut self,
                account_id: &str,
                _config: serde_json::Value,
            ) -> Result<()> {
                self.configs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entry(account_id.to_string())
                    .or_default();
                Ok(())
            }

            async fn stop_account(&mut self, account_id: &str) -> Result<()> {
                self.configs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(account_id);
                Ok(())
            }

            fn outbound(&self) -> Option<&dyn ChannelOutbound> {
                None
            }

            fn status(&self) -> Option<&dyn ChannelStatus> {
                None
            }

            fn has_account(&self, account_id: &str) -> bool {
                self.configs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(account_id)
            }

            fn account_ids(&self) -> Vec<String> {
                self.configs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .keys()
                    .cloned()
                    .collect()
            }

            async fn account_config(&self, account_id: &str) -> Option<Box<dyn ChannelConfigView>> {
                let guard = self.configs.lock().unwrap_or_else(|e| e.into_inner());
                let cfg = guard.get(account_id)?;
                Some(Box::new(MockConfig {
                    dm_policy: cfg.dm_policy.clone(),
                    allowlist: cfg.allowlist.clone(),
                    group_policy: cfg.group_policy.clone(),
                    group_allowlist: cfg.group_allowlist.clone(),
                }))
            }

            async fn update_account_config(
                &self,
                _account_id: &str,
                _config: serde_json::Value,
            ) -> Result<()> {
                Ok(())
            }

            fn shared_outbound(&self) -> Arc<dyn ChannelOutbound> {
                Arc::new(NoopOutbound)
            }

            fn shared_stream_outbound(&self) -> Arc<dyn ChannelStreamOutbound> {
                Arc::new(NoopStream)
            }
        }

        let mut registry = ChannelRegistry::new();
        let plugin = Arc::new(RwLock::new(PolicyPlugin {
            id: "whatsapp".into(),
            configs: Mutex::new(HashMap::new()),
        }));
        registry.register(plugin.clone()).await;
        assert!(
            registry
                .start_account("whatsapp", "wa-main", serde_json::json!({}))
                .await
                .is_ok()
        );
        plugin
            .read()
            .await
            .configs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("wa-main".into(), MockConfig {
                dm_policy: DmPolicy::Disabled,
                allowlist: vec![],
                group_policy: GroupPolicy::Allowlist,
                group_allowlist: vec!["allowed-group@g.us".into()],
            });

        let unlisted = ChannelReplyTarget {
            channel_type: ChannelType::Whatsapp,
            account_id: "wa-main".into(),
            chat_id: "unlisted-group@g.us".into(),
            message_id: None,
            thread_id: None,
            ack_message_id: None,
            direct_chat: false,
        };
        assert_eq!(
            registry.check_chat_access(&unlisted).await,
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );

        let allowed = ChannelReplyTarget {
            chat_id: "allowed-group@g.us".into(),
            ..unlisted.clone()
        };
        assert_eq!(registry.check_chat_access(&allowed).await, Ok(()));

        let mismatched_channel = ChannelReplyTarget {
            channel_type: ChannelType::Telegram,
            ..allowed.clone()
        };
        assert_eq!(
            registry.check_chat_access(&mismatched_channel).await,
            Err(ChannelChatAccessDenial::AccountNotConfigured)
        );

        let unknown_account = ChannelReplyTarget {
            account_id: "wa-missing".into(),
            ..allowed
        };
        assert_eq!(
            registry.check_chat_access(&unknown_account).await,
            Err(ChannelChatAccessDenial::AccountNotConfigured)
        );
    }

    #[test]
    fn matrix_direct_chat_snapshot_also_enforces_group_policy() {
        let dm_room = target(ChannelType::Matrix, "!dm:example.org", true);

        // Stale `direct_chat: true` snapshot must not bypass `group_policy = Disabled`.
        let dm_open_group_disabled = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Disabled,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(&dm_room, &dm_open_group_disabled),
            Err(ChannelChatAccessDenial::GroupsDisabled)
        );

        // Stale `direct_chat: true` snapshot must not bypass `group_policy = Allowlist`
        // when the room is absent from `group_allowlist`.
        let dm_open_group_other_allowlist = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec!["!other:example.org".into()],
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(&dm_room, &dm_open_group_other_allowlist),
            Err(ChannelChatAccessDenial::GroupNotOnAllowlist)
        );

        // Allowed when both DM policy and group allowlist permit the room.
        let dm_open_group_allowlisted = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Allowlist,
            group_allowlist: vec!["!dm:example.org".into()],
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(&dm_room, &dm_open_group_allowlisted),
            Ok(())
        );

        // Allowed when both DM policy and group policy are open.
        let both_open = MockConfig {
            dm_policy: DmPolicy::Open,
            group_policy: GroupPolicy::Open,
            ..Default::default()
        };
        assert_eq!(check_channel_chat_access(&dm_room, &both_open), Ok(()));

        // Still denied by DM policy even if group policy is open.
        let dm_disabled_group_open = MockConfig {
            dm_policy: DmPolicy::Disabled,
            group_policy: GroupPolicy::Open,
            ..Default::default()
        };
        assert_eq!(
            check_channel_chat_access(&dm_room, &dm_disabled_group_open),
            Err(ChannelChatAccessDenial::DmsDisabled)
        );
    }
}

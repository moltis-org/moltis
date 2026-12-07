use serde_json::Value;

use super::*;

fn apply_public_context_ceiling(params: &mut Value) -> Result<(), String> {
    tool_policy::parse_request_tool_policy(params)?;
    tool_policy::apply_untrusted_request_context(params);
    params["channel"] = serde_json::json!({ "sender_id": "web" });
    Ok(())
}

/// Verify whether a non-gateway channel-bound turn may deliver to `target`.
///
/// Logs a warning and returns `false` (fail-closed) when the channel account's
/// chat access policy forbids delivery.
pub(super) async fn allow_channel_bound_delivery(
    state: &Arc<dyn crate::runtime::ChatRuntime>,
    session_key: &str,
    target: &moltis_channels::ChannelReplyTarget,
) -> bool {
    match state.check_channel_chat_access(target).await {
        Ok(()) => true,
        Err(reason) => {
            tracing::warn!(
                session = session_key,
                channel_type = target.channel_type.as_str(),
                account_id = %target.account_id,
                chat_id = %target.chat_id,
                %reason,
                "suppressing channel reply delivery for non-gateway turn: \
                 target chat is not permitted by channel account access policy"
            );
            false
        },
    }
}

pub(super) async fn apply_channel_bound_public_context_with(
    session_metadata: &moltis_sessions::metadata::SqliteSessionMetadata,
    state: &Arc<dyn crate::runtime::ChatRuntime>,
    params: &mut Value,
    session_key: &str,
) -> Result<bool, String> {
    if params
        .get("_native_channel_request")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return Ok(false);
    }
    let Some(entry) = session_metadata.get(session_key).await else {
        return Ok(false);
    };
    let Some(binding_json) = entry.channel_binding.as_deref() else {
        return Ok(false);
    };

    apply_public_context_ceiling(params)?;
    tracing::info!(
        session = session_key,
        "session is bound to a channel; running this turn without tools or \
         private context. Clear the binding to restore full access."
    );

    let ephemeral = params
        .get("_ephemeral")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    match serde_json::from_str::<moltis_channels::ChannelReplyTarget>(binding_json) {
        Ok(target) => {
            params["channel"]["channel_type"] =
                Value::String(target.channel_type.as_str().to_string());
            let active_session = session_metadata
                .get_active_session(
                    target.channel_type.as_str(),
                    &target.account_id,
                    &target.chat_id,
                    target.thread_id.as_deref(),
                )
                .await;
            let is_active = active_session.as_deref().map_or_else(
                || target.default_session_key() == session_key,
                |active| active == session_key,
            );
            // Ephemeral side questions (e.g. `/btw`) must stay strictly local
            // and never deliver their replies to the external channel.
            if !ephemeral
                && is_active
                && allow_channel_bound_delivery(state, session_key, &target).await
            {
                params[crate::params::CHANNEL_REPLY_TARGET] = serde_json::to_value(&target)
                    .map_err(|error| {
                        format!("failed to serialize channel reply target: {error}")
                    })?;
            } else if let Some(object) = params.as_object_mut() {
                object.remove(crate::params::CHANNEL_REPLY_TARGET);
            }
        },
        Err(error) => {
            if let Some(object) = params.as_object_mut() {
                object.remove(crate::params::CHANNEL_REPLY_TARGET);
            }
            tracing::warn!(
                session = session_key,
                %error,
                "channel-bound request has an invalid reply target; keeping public context"
            );
        },
    }
    Ok(true)
}

impl LiveChatService {
    /// Apply the public-channel ceiling to web/API turns whose session can
    /// deliver its response to a channel. Native channel requests already
    /// carry a `channel` object and are authorized by the gateway.
    ///
    /// This applies to *every* non-native caller, including cron jobs, webhooks,
    /// and the `sessions_send` tool — a channel-bound session's history contains
    /// messages the bot did not author, so a turn over it cannot be trusted with
    /// tools or owner-private context no matter who scheduled it. The downgrade
    /// is logged because it is otherwise invisible: an affected cron job simply
    /// answers as if it had no tools. Clear the binding
    /// (`sessions.patch { channelBinding: null }`) to restore a session that was
    /// attached to a channel and no longer needs to be.
    pub(super) async fn apply_channel_bound_public_context(
        &self,
        params: &mut Value,
        session_key: &str,
    ) -> Result<bool, String> {
        apply_channel_bound_public_context_with(
            &self.session_metadata,
            &self.state,
            params,
            session_key,
        )
        .await
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use {
        super::*,
        async_trait::async_trait,
        moltis_channels::{ChannelChatAccessDenial, ChannelReplyTarget, ChannelType},
        moltis_sessions::metadata::SqliteSessionMetadata,
        sqlx::sqlite::SqlitePoolOptions,
    };

    struct PolicyTestRuntime {
        policy_result: Result<(), ChannelChatAccessDenial>,
        tts: moltis_service_traits::NoopTtsService,
        project: moltis_service_traits::NoopProjectService,
        mcp: moltis_service_traits::NoopMcpService,
    }

    impl PolicyTestRuntime {
        fn into_runtime(
            policy_result: Result<(), ChannelChatAccessDenial>,
        ) -> Arc<dyn crate::runtime::ChatRuntime> {
            Arc::new(Self {
                policy_result,
                tts: moltis_service_traits::NoopTtsService,
                project: moltis_service_traits::NoopProjectService,
                mcp: moltis_service_traits::NoopMcpService,
            })
        }
    }

    #[async_trait]
    impl crate::runtime::ChatRuntime for PolicyTestRuntime {
        async fn broadcast(&self, _topic: &str, _payload: Value) {}

        async fn push_channel_reply(&self, _session_key: &str, _target: ChannelReplyTarget) {}

        async fn drain_channel_replies(&self, _session_key: &str) -> Vec<ChannelReplyTarget> {
            Vec::new()
        }

        async fn peek_channel_replies(&self, _session_key: &str) -> Vec<ChannelReplyTarget> {
            Vec::new()
        }

        async fn push_channel_status_log(&self, _session_key: &str, _message: String) {}

        async fn drain_channel_status_log(&self, _session_key: &str) -> Vec<String> {
            Vec::new()
        }

        async fn set_run_error(&self, _run_id: &str, _error: String) {}

        async fn active_session_key(&self, _conn_id: &str) -> Option<String> {
            None
        }

        async fn active_project_id(&self, _conn_id: &str) -> Option<String> {
            None
        }

        fn hostname(&self) -> &str {
            "test-host"
        }

        fn sandbox_router(&self) -> Option<&Arc<moltis_tools::sandbox::SandboxRouter>> {
            None
        }

        fn memory_manager(&self) -> Option<&moltis_memory::runtime::DynMemoryRuntime> {
            None
        }

        async fn cached_location(&self) -> Option<moltis_config::GeoLocation> {
            None
        }

        async fn tts_overrides(
            &self,
            _session_key: &str,
            _channel_key: &str,
        ) -> (
            Option<crate::runtime::TtsOverride>,
            Option<crate::runtime::TtsOverride>,
        ) {
            (None, None)
        }

        fn channel_outbound(&self) -> Option<Arc<dyn moltis_channels::ChannelOutbound>> {
            None
        }

        fn channel_stream_outbound(
            &self,
        ) -> Option<Arc<dyn moltis_channels::ChannelStreamOutbound>> {
            None
        }

        async fn check_channel_chat_access(
            &self,
            _target: &ChannelReplyTarget,
        ) -> Result<(), ChannelChatAccessDenial> {
            self.policy_result.clone()
        }

        fn tts_service(&self) -> &dyn moltis_service_traits::TtsService {
            &self.tts
        }

        fn project_service(&self) -> &dyn moltis_service_traits::ProjectService {
            &self.project
        }

        fn mcp_service(&self) -> &dyn moltis_service_traits::McpService {
            &self.mcp
        }

        async fn chat_service(&self) -> Arc<dyn ChatService> {
            Arc::new(moltis_service_traits::NoopChatService)
        }

        async fn last_run_error(&self, _run_id: &str) -> Option<String> {
            None
        }

        async fn send_push_notification(
            &self,
            _title: &str,
            _body: &str,
            _url: Option<&str>,
            _session_key: Option<&str>,
        ) -> crate::error::Result<usize> {
            Ok(0)
        }

        async fn ensure_local_model_cached(&self, _model_id: &str) -> crate::error::Result<bool> {
            Ok(false)
        }

        async fn connected_nodes(&self) -> Vec<crate::runtime::ConnectedNodeSummary> {
            Vec::new()
        }
    }

    async fn test_metadata() -> SqliteSessionMetadata {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE projects (id TEXT PRIMARY KEY)")
            .execute(&pool)
            .await
            .unwrap();
        SqliteSessionMetadata::init(&pool).await.unwrap();
        SqliteSessionMetadata::new(pool)
    }

    fn whatsapp_group_target(chat_id: &str) -> ChannelReplyTarget {
        ChannelReplyTarget {
            channel_type: ChannelType::Whatsapp,
            account_id: "acct".into(),
            chat_id: chat_id.into(),
            message_id: None,
            thread_id: None,
            ack_message_id: None,
            direct_chat: false,
        }
    }

    #[test]
    fn public_ceiling_overrides_caller_supplied_private_access() {
        let mut params = serde_json::json!({
            "_private_context": true,
            "_tool_policy": {"allow": ["*"]},
        });

        assert!(apply_public_context_ceiling(&mut params).is_ok());

        assert_eq!(params["_private_context"], false);
        assert_eq!(params["channel"]["sender_id"], "web");
        assert_eq!(params["_tool_audience"], "public");
        assert_eq!(params["_tool_policy"]["deny"], serde_json::json!(["*"]));
    }

    #[test]
    fn public_ceiling_cannot_be_widened_by_request_policy() {
        let mut params = serde_json::json!({
            "_tool_policy": {"allow": ["calc"]},
        });

        assert!(apply_public_context_ceiling(&mut params).is_ok());

        assert_eq!(params["_tool_audience"], "public");
        assert_eq!(params["_tool_policy"]["deny"], serde_json::json!(["*"]));

        let mut deny_all = serde_json::json!({
            "_tool_policy": {"deny": ["*"]},
        });
        assert!(apply_public_context_ceiling(&mut deny_all).is_ok());
        assert_eq!(deny_all["_tool_policy"]["deny"], serde_json::json!(["*"]));
    }

    #[tokio::test]
    async fn disallowed_chat_policy_suppresses_reply_target_but_keeps_public_ceiling() {
        let metadata = test_metadata().await;
        let target = whatsapp_group_target("unlisted-group@g.us");
        let session_key = target.default_session_key();
        metadata.upsert(&session_key, None).await.unwrap();
        metadata
            .set_channel_binding(&session_key, Some(serde_json::to_string(&target).unwrap()))
            .await;

        let runtime =
            PolicyTestRuntime::into_runtime(Err(ChannelChatAccessDenial::GroupNotOnAllowlist));
        // Even if a queued replay carried a stale `_channel_reply_target`,
        // policy denial must strip it.
        let mut params = serde_json::json!({
            "text": "sensitive private message",
            crate::params::CHANNEL_REPLY_TARGET: &target,
        });

        let bound =
            apply_channel_bound_public_context_with(&metadata, &runtime, &mut params, &session_key)
                .await
                .unwrap();

        assert!(bound);
        assert_eq!(params["_private_context"], false);
        assert_eq!(params["_tool_audience"], "public");
        assert_eq!(params["_tool_policy"]["deny"], serde_json::json!(["*"]));
        assert_eq!(params["channel"]["channel_type"], "whatsapp");
        assert!(
            params.get(crate::params::CHANNEL_REPLY_TARGET).is_none(),
            "disallowed chat must not receive _channel_reply_target"
        );
    }

    #[tokio::test]
    async fn permitted_chat_policy_attaches_reply_target_for_active_session() {
        let metadata = test_metadata().await;
        let target = whatsapp_group_target("allowed-group@g.us");
        let session_key = target.default_session_key();
        metadata.upsert(&session_key, None).await.unwrap();
        metadata
            .set_channel_binding(&session_key, Some(serde_json::to_string(&target).unwrap()))
            .await;

        let runtime = PolicyTestRuntime::into_runtime(Ok(()));
        let mut params = serde_json::json!({ "text": "hello allowed group" });

        let bound =
            apply_channel_bound_public_context_with(&metadata, &runtime, &mut params, &session_key)
                .await
                .unwrap();

        assert!(bound);
        assert_eq!(params["_private_context"], false);
        assert_eq!(params["_tool_audience"], "public");
        let attached: ChannelReplyTarget =
            serde_json::from_value(params[crate::params::CHANNEL_REPLY_TARGET].clone()).unwrap();
        assert_eq!(attached.chat_id, "allowed-group@g.us");
        assert_eq!(attached.account_id, "acct");
    }

    #[tokio::test]
    async fn ephemeral_turn_suppresses_reply_target_but_keeps_public_ceiling() {
        let metadata = test_metadata().await;
        let target = whatsapp_group_target("allowed-group@g.us");
        let session_key = target.default_session_key();
        metadata.upsert(&session_key, None).await.unwrap();
        metadata
            .set_channel_binding(&session_key, Some(serde_json::to_string(&target).unwrap()))
            .await;

        let runtime = PolicyTestRuntime::into_runtime(Ok(()));
        let mut params = serde_json::json!({
            "text": "private side question",
            "_ephemeral": true,
            crate::params::CHANNEL_REPLY_TARGET: &target,
        });

        let bound =
            apply_channel_bound_public_context_with(&metadata, &runtime, &mut params, &session_key)
                .await
                .unwrap();

        assert!(bound);
        assert_eq!(params["_private_context"], false);
        assert_eq!(params["_tool_audience"], "public");
        assert!(
            params.get(crate::params::CHANNEL_REPLY_TARGET).is_none(),
            "ephemeral side questions must never deliver to the channel"
        );
    }

    #[tokio::test]
    async fn native_channel_request_skips_channel_bound_public_context_rewrite() {
        let metadata = test_metadata().await;
        let target = whatsapp_group_target("unlisted-group@g.us");
        let session_key = target.default_session_key();
        metadata.upsert(&session_key, None).await.unwrap();
        metadata
            .set_channel_binding(&session_key, Some(serde_json::to_string(&target).unwrap()))
            .await;

        let runtime =
            PolicyTestRuntime::into_runtime(Err(ChannelChatAccessDenial::GroupNotOnAllowlist));
        let mut params = serde_json::json!({
            "text": "native inbound",
            "_native_channel_request": true,
            crate::params::CHANNEL_REPLY_TARGET: &target,
        });

        let bound =
            apply_channel_bound_public_context_with(&metadata, &runtime, &mut params, &session_key)
                .await
                .unwrap();

        assert!(!bound);
        assert!(params.get(crate::params::CHANNEL_REPLY_TARGET).is_some());
    }
}

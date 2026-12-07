//! Chat execution engine — re-exported from [`moltis_chat`] with the gateway
//! runtime adapter.

pub use moltis_chat::*;

use std::sync::Arc;

use {async_trait::async_trait, serde_json::Value};

use {
    moltis_channels::{ChannelActivity, ChannelReplyTarget},
    moltis_tools::sandbox::SandboxRouter,
};

use crate::state::GatewayState;

// ── GatewayChatRuntime ──────────────────────────────────────────────────────

/// Adapts [`GatewayState`] to the [`ChatRuntime`] trait expected by
/// `moltis-chat`.
pub struct GatewayChatRuntime {
    state: Arc<GatewayState>,
}

impl GatewayChatRuntime {
    pub fn from_state(state: Arc<GatewayState>) -> Arc<dyn ChatRuntime> {
        Arc::new(Self { state })
    }
}

#[async_trait]
impl ChatRuntime for GatewayChatRuntime {
    // ── Broadcasting ────────────────────────────────────────────────────────

    async fn broadcast(&self, topic: &str, payload: Value) {
        crate::broadcast::broadcast(
            &self.state,
            topic,
            payload,
            crate::broadcast::BroadcastOpts::default(),
        )
        .await;
    }

    fn feedback(&self) -> Option<Arc<moltis_channels::FeedbackService>> {
        Some(Arc::clone(&self.state.feedback))
    }

    // ── Channel reply queue ─────────────────────────────────────────────────

    async fn push_channel_reply(&self, session_key: &str, target: ChannelReplyTarget) {
        self.state.push_channel_reply(session_key, target).await;
    }

    async fn drain_channel_replies(&self, session_key: &str) -> Vec<ChannelReplyTarget> {
        self.state.drain_channel_replies(session_key).await
    }

    async fn peek_channel_replies(&self, session_key: &str) -> Vec<ChannelReplyTarget> {
        self.state.peek_channel_replies(session_key).await
    }

    // ── Channel acknowledgment reactions ────────────────────────────────────

    async fn note_channel_activity(&self, activity_id: &str, activity: ChannelActivity) {
        self.state
            .channel_reaction_controllers
            .note(activity_id, activity)
            .await;
    }

    async fn activate_channel_acks(
        &self,
        activity_id: &str,
        session_key: &str,
        ack_keys: Vec<String>,
    ) {
        self.state
            .channel_reaction_controllers
            .activate(activity_id, session_key, ack_keys)
            .await;
    }

    async fn finalize_active_channel_acks(
        &self,
        activity_id: &str,
        outcome: moltis_channels::ChannelAckOutcome,
    ) {
        self.state
            .channel_reaction_controllers
            .finalize_active(activity_id, outcome)
            .await;
    }

    async fn finalize_channel_acks(
        &self,
        ack_keys: Vec<String>,
        outcome: moltis_channels::ChannelAckOutcome,
    ) {
        self.state
            .channel_reaction_controllers
            .finalize_keys(&ack_keys, outcome)
            .await;
    }

    // ── Channel status log ──────────────────────────────────────────────────

    async fn push_channel_status_log(&self, session_key: &str, message: String) {
        self.state
            .push_channel_status_log(session_key, message)
            .await;
    }

    async fn drain_channel_status_log(&self, session_key: &str) -> Vec<String> {
        self.state.drain_channel_status_log(session_key).await
    }

    // ── Run error tracking ──────────────────────────────────────────────────

    async fn set_run_error(&self, run_id: &str, error: String) {
        self.state.set_run_error(run_id, error).await;
    }

    // ── Connection → session/project mapping ────────────────────────────────

    async fn active_session_key(&self, conn_id: &str) -> Option<String> {
        self.state
            .client_registry
            .read()
            .await
            .active_sessions
            .get(conn_id)
            .cloned()
    }

    async fn active_project_id(&self, conn_id: &str) -> Option<String> {
        self.state
            .client_registry
            .read()
            .await
            .active_projects
            .get(conn_id)
            .cloned()
    }

    // ── Immutable accessors ─────────────────────────────────────────────────

    fn hostname(&self) -> &str {
        &self.state.hostname
    }

    fn sandbox_router(&self) -> Option<&Arc<SandboxRouter>> {
        self.state.sandbox_router.as_ref()
    }

    fn memory_manager(&self) -> Option<&moltis_memory::runtime::DynMemoryRuntime> {
        self.state.memory_manager.as_ref()
    }

    // ── Cached location ─────────────────────────────────────────────────────

    async fn cached_location(&self) -> Option<moltis_config::GeoLocation> {
        self.state.inner.read().await.cached_location.clone()
    }

    // ── TTS overrides ───────────────────────────────────────────────────────

    async fn tts_overrides(
        &self,
        session_key: &str,
        channel_key: &str,
    ) -> (Option<TtsOverride>, Option<TtsOverride>) {
        let inner = self.state.inner.read().await;
        let channel = inner
            .tts_channel_overrides
            .get(channel_key)
            .map(|o| TtsOverride {
                provider: o.provider.clone(),
                voice_id: o.voice_id.clone(),
                model: o.model.clone(),
            });
        let session = inner
            .tts_session_overrides
            .get(session_key)
            .map(|o| TtsOverride {
                provider: o.provider.clone(),
                voice_id: o.voice_id.clone(),
                model: o.model.clone(),
            });
        (channel, session)
    }

    // ── Services ────────────────────────────────────────────────────────────

    fn channel_outbound(&self) -> Option<Arc<dyn moltis_channels::ChannelOutbound>> {
        self.state.services.channel_outbound_arc()
    }

    fn channel_stream_outbound(&self) -> Option<Arc<dyn moltis_channels::ChannelStreamOutbound>> {
        self.state.services.channel_stream_outbound_arc()
    }

    async fn check_channel_chat_access(
        &self,
        target: &ChannelReplyTarget,
    ) -> Result<(), moltis_channels::ChannelChatAccessDenial> {
        let Some(ref registry) = self.state.services.channel_registry else {
            return Err(moltis_channels::ChannelChatAccessDenial::RegistryUnavailable);
        };
        registry.check_chat_access(target).await
    }

    fn tts_service(&self) -> &dyn moltis_service_traits::TtsService {
        &*self.state.services.tts
    }

    fn project_service(&self) -> &dyn moltis_service_traits::ProjectService {
        &*self.state.services.project
    }

    fn mcp_service(&self) -> &dyn moltis_service_traits::McpService {
        &*self.state.services.mcp
    }

    async fn chat_service(&self) -> Arc<dyn moltis_service_traits::ChatService> {
        self.state.chat()
    }

    async fn last_run_error(&self, run_id: &str) -> Option<String> {
        self.state.last_run_error(run_id).await
    }

    // ── Push notifications ──────────────────────────────────────────────────

    async fn session_label(&self, session_key: &str) -> Option<String> {
        let metadata = self.state.services.session_metadata.as_ref()?;
        metadata.get(session_key).await?.label
    }

    async fn send_push_notification(
        &self,
        title: &str,
        body: &str,
        url: Option<&str>,
        session_key: Option<&str>,
    ) -> error::Result<usize> {
        #[cfg(feature = "push-notifications")]
        {
            if let Some(push_service) = self.state.get_push_service().await {
                return crate::push::send_push_notification(
                    &push_service,
                    title,
                    body,
                    url,
                    session_key,
                )
                .await
                .map_err(|source| error::Error::message(source.to_string()));
            }
        }
        let _ = (title, body, url, session_key);
        Ok(0)
    }

    async fn send_ordered_push_notification(
        &self,
        title: &str,
        body: &str,
        url: Option<&str>,
        session_key: Option<&str>,
        order: u64,
    ) -> error::Result<usize> {
        #[cfg(feature = "push-notifications")]
        {
            if let Some(push_service) = self.state.get_push_service().await {
                return crate::push::send_ordered_push_notification(
                    &push_service,
                    title,
                    body,
                    url,
                    session_key,
                    order,
                )
                .await
                .map_err(|source| error::Error::message(source.to_string()));
            }
        }
        let _ = (title, body, url, session_key, order);
        Ok(0)
    }

    // ── Local LLM ───────────────────────────────────────────────────────────

    async fn ensure_local_model_cached(&self, model_id: &str) -> error::Result<bool> {
        #[cfg(feature = "local-llm")]
        {
            return crate::local_llm_setup::ensure_local_model_cached(model_id, &self.state)
                .await
                .map_err(error::Error::message);
        }
        #[cfg(not(feature = "local-llm"))]
        {
            let _ = model_id;
            Ok(false)
        }
    }

    async fn ensure_local_model_loaded(&self, model_id: &str) -> error::Result<()> {
        let params = serde_json::json!({ "modelId": model_id });
        // load_model is a no-op if already loaded; broadcasts lifecycle events otherwise.
        let _ = self.state.services.local_llm.load_model(params).await;
        Ok(())
    }

    // ── Remote nodes ────────────────────────────────────────────────────────

    async fn connected_nodes(&self) -> Vec<runtime::ConnectedNodeSummary> {
        let inner = self.state.inner.read().await;
        inner
            .nodes
            .list()
            .iter()
            .map(|n| runtime::ConnectedNodeSummary {
                node_id: n.node_id.clone(),
                display_name: n.display_name.clone(),
                platform: n.platform.clone(),
                capabilities: n.capabilities.clone(),
                cpu_count: n.cpu_count,
                cpu_usage: n.cpu_usage,
                mem_total: n.mem_total,
                mem_available: n.mem_available,
                telemetry_stale: n
                    .last_telemetry
                    .is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(120)),
                disk_total: n.disk_total,
                disk_available: n.disk_available,
                runtimes: n.runtimes.clone(),
                providers: n
                    .providers
                    .iter()
                    .map(|p| (p.provider.clone(), p.models.clone()))
                    .collect(),
            })
            .collect()
    }

    async fn take_steer_text(&self, session_key: &str) -> Option<Vec<String>> {
        self.state.take_steer_text(session_key).await
    }

    async fn is_fast_mode(&self, session_key: &str) -> bool {
        self.state.is_fast_mode(session_key).await
    }

    async fn trigger_auto_title(&self, session_key: &str) {
        let state = Arc::clone(&self.state);
        let key = session_key.to_string();
        tokio::spawn(async move {
            crate::session::title::generate_title_if_needed(&state, &key).await;
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn runtime() -> GatewayChatRuntime {
        GatewayChatRuntime {
            state: GatewayState::new(
                crate::auth::resolve_auth(None, None),
                crate::services::GatewayServices::noop(),
            ),
        }
    }

    #[tokio::test]
    async fn legacy_and_ordered_chat_runtime_push_apis_are_available() {
        let runtime = runtime();
        assert_eq!(
            runtime
                .send_push_notification("title", "body", None, Some("main"))
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            runtime
                .send_ordered_push_notification("title", "body", None, Some("main"), 9)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn check_channel_chat_access_fails_closed_without_registry() {
        let runtime = runtime();
        let target = ChannelReplyTarget {
            channel_type: moltis_channels::ChannelType::Whatsapp,
            account_id: "acct".into(),
            chat_id: "unlisted@g.us".into(),
            message_id: None,
            thread_id: None,
            ack_message_id: None,
            direct_chat: false,
        };
        assert_eq!(
            runtime.check_channel_chat_access(&target).await,
            Err(moltis_channels::ChannelChatAccessDenial::RegistryUnavailable)
        );
    }
}

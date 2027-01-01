//! Channel plugin system.
//!
//! Each channel (Telegram, Discord, Slack, WhatsApp, etc.) implements the
//! ChannelPlugin trait with sub-traits for config, auth, inbound/outbound
//! messaging, status, and gateway lifecycle.

pub mod activity;
pub mod channel_webhook_middleware;
pub mod chat_access;
mod chat_classification;
pub mod commands;
pub mod config_view;
pub mod contract;
pub mod error;
pub mod fair_queue;
pub mod feedback;
pub mod gating;
pub mod media_download;
pub mod message_log;
pub mod operators;
pub mod otp;
pub mod plugin;
pub mod registry;
pub mod slack_api_url;
pub mod store;
pub mod trace_link;
pub mod webhook_json;

pub use {
    activity::{ChannelAckOutcome, ChannelActivity},
    channel_webhook_middleware::{
        ChannelWebhookDedupeResult, ChannelWebhookRatePolicy, ChannelWebhookRejection,
        ChannelWebhookVerifier, TimestampGuard, VerifiedChannelWebhook,
    },
    chat_access::{ChannelChatAccessDenial, check_channel_chat_access},
    config_view::{ChannelConfigView, StreamMode},
    error::{Error, Result},
    feedback::{FeedbackOutcome, FeedbackService},
    media_download::{InboundMediaDownloader, InboundMediaSource},
    plugin::{
        ButtonRow, ButtonStyle, ChannelAttachment, ChannelCapabilities, ChannelDescriptor,
        ChannelDocumentFile, ChannelEvent, ChannelEventSink, ChannelHealthSnapshot,
        ChannelMessageKind, ChannelMessageMeta, ChannelOtpProvider, ChannelOutbound, ChannelPlugin,
        ChannelReplyTarget, ChannelStatus, ChannelStreamOutbound, ChannelThreadContext,
        ChannelType, InboundMode, InteractiveButton, InteractiveMessage, SavedChannelFile,
        StreamEvent, StreamReceiver, StreamSender, ThreadMessage, resolve_session_channel_binding,
        web_session_channel_binding,
    },
    registry::{ChannelRegistry, RegistryOutboundRouter},
    slack_api_url::{normalize_slack_api_base_url, validate_slack_api_base_url},
    trace_link::{TraceLink, TraceLinkStore, WEB_CHANNEL},
    webhook_json::{extract_top_level_json_string_field, webhook_body_digest_key},
};

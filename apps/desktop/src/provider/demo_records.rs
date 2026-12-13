//! Wire records held by the in-memory desktop demo.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Agent {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub theme: String,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Project {
    #[serde(default)]
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub directory: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub auto_worktree: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub teardown_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_prefix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_index_enabled: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Skill {
    pub name: String,
    pub description: String,
    pub source: String,
    pub category: String,
    pub enabled: bool,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SkillRepo {
    pub source: String,
    pub skills_count: u64,
    pub quarantined: bool,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SkillCategory {
    pub category: String,
    pub enabled: bool,
    pub count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct McpServer {
    pub name: String,
    pub transport: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    pub enabled: bool,
    pub state: String,
    pub tool_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Channel {
    #[serde(rename = "type")]
    pub channel_type: String,
    pub account_id: String,
    pub status: String,
    pub connected: bool,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ChannelSender {
    #[serde(rename = "type")]
    pub channel_type: String,
    pub account_id: String,
    pub peer_id: String,
    pub sender_name: String,
    pub allowed: bool,
    pub last_seen: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub otp_pending: Option<PendingCode>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Provider {
    pub name: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    pub configured: bool,
    #[serde(rename = "authType")]
    pub auth_type: String,
    #[serde(rename = "defaultBaseUrl")]
    pub default_base_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Model {
    pub id: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    pub provider: String,
    pub disabled: bool,
    #[serde(rename = "supportsTools")]
    pub supports_tools: bool,
    #[serde(rename = "supportsReasoning")]
    pub supports_reasoning: bool,
    #[serde(rename = "supportsVision")]
    pub supports_vision: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct LocalModel {
    pub id: String,
    pub name: String,
    pub size_gb: f64,
    pub downloaded: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Job {
    pub id: String,
    pub name: String,
    // The daemon owns the scheduling and tool-control options; retain the complete
    // documents so editing one demo field preserves options the UI does not display.
    pub schedule: serde_json::Value,
    pub enabled: bool,
    #[serde(rename = "lastRun", skip_serializing_if = "Option::is_none")]
    pub last_run: Option<String>,
    #[serde(rename = "lastStatus", skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    pub payload: serde_json::Value,
    #[serde(rename = "sessionTarget")]
    pub session_target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct JobRun {
    pub id: String,
    pub status: String,
    #[serde(rename = "startedAt")]
    pub started_at: String,
    #[serde(rename = "durationMs")]
    pub duration_ms: u64,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Heartbeat {
    pub enabled: bool,
    pub interval_mins: u64,
    pub active_hours: String,
    pub last_tick: String,
    pub deliver_to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct HeartbeatRun {
    pub id: String,
    pub at: String,
    pub status: String,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Account {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sync: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Dataset {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub records: u64,
    pub status: String,
    pub last_sync: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SyncRun {
    pub id: String,
    #[serde(rename = "datasetId")]
    pub dataset_id: String,
    pub dataset: String,
    pub status: String,
    pub items: u64,
    pub started_at: String,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Webhook {
    pub id: String,
    pub name: String,
    pub description: String,
    pub auth_mode: String,
    pub enabled: bool,
    pub endpoint: String,
    pub deliveries_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Delivery {
    pub id: String,
    pub status: String,
    #[serde(rename = "statusCode")]
    pub status_code: u64,
    #[serde(rename = "receivedAt")]
    pub received_at: String,
    pub event: String,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Hook {
    pub name: String,
    pub source: String,
    pub body: String,
    pub event: String,
    pub enabled: bool,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Log {
    pub ts: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct AuditEntry {
    pub ts: String,
    pub domain: String,
    pub method: String,
    pub decision: String,
    pub reason: String,
    pub agent: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Node {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub status: String,
    pub version: String,
    pub last_seen: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct PairRequest {
    pub id: String,
    pub device_name: String,
    pub platform: String,
    pub fingerprint: String,
    pub requested_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub status: String,
    pub memory_mb: u64,
    pub cpu_pct: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct CachedImage {
    pub tag: String,
    pub size_mb: u64,
    pub created: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct EnvVar {
    pub id: String,
    pub key: String,
    pub masked_value: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ApiKey {
    pub id: String,
    pub label: String,
    pub prefix: String,
    pub scopes: Vec<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct PendingCode {
    pub code: String,
}

/// Apply an RPC patch atomically: an invalid field leaves the stored record intact.
pub(super) fn apply_patch<T: Serialize + serde::de::DeserializeOwned>(
    record: &mut T,
    patch: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    let mut value = serde_json::to_value(&*record).map_err(|e| e.to_string())?;
    value
        .as_object_mut()
        .ok_or("Expected a record")?
        .extend(patch.clone());
    *record = T::deserialize(value).map_err(|e| e.to_string())?;
    Ok(())
}

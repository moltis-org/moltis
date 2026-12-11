//! Core data types for the cron scheduling system.

use serde::{Deserialize, Serialize};

/// Whether to wake the heartbeat after a cron job completes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum CronWakeMode {
    /// Trigger an immediate heartbeat after this job fires.
    Now,
    /// Wait for the next scheduled heartbeat tick (default).
    #[default]
    NextHeartbeat,
}

/// How a job is scheduled.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CronSchedule {
    /// One-shot: fire once at `at_ms` (epoch millis).
    At { at_ms: u64 },
    /// Fixed interval: fire every `every_ms` millis, optionally anchored.
    Every {
        every_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        anchor_ms: Option<u64>,
    },
    /// Cron expression with 5 fields, or 6/7 fields with leading seconds and an optional year.
    Cron {
        expr: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        tz: Option<String>,
    },
}

/// What happens when a job fires.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CronPayload {
    /// Inject a system event into the main session.
    SystemEvent { text: String },
    /// Run an isolated agent turn.
    AgentTurn {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        timeout_secs: Option<u64>,
        #[serde(default, flatten)]
        tool_controls: moltis_config::schema::AgentToolControls,
        #[serde(default)]
        deliver: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
}

/// Where the job executes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum SessionTarget {
    /// Inject into the main conversation session.
    Main,
    /// Run in an isolated, throwaway session.
    #[default]
    Isolated,
    /// Run in a named session that persists across runs (e.g. "heartbeat").
    Named(String),
}

/// Outcome of a single job run.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Ok,
    Error,
    Skipped,
}

/// Mutable runtime state of a job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CronJobState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_status: Option<RunStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_duration_ms: Option<u64>,
}

/// A scheduled cron job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CronJob {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub delete_after_run: bool,
    pub schedule: CronSchedule,
    pub payload: CronPayload,
    #[serde(default)]
    pub session_target: SessionTarget,
    #[serde(default)]
    pub state: CronJobState,
    /// Sandbox configuration for this job.
    #[serde(default)]
    pub sandbox: CronSandboxConfig,
    /// Whether to wake the heartbeat after this job completes.
    #[serde(default)]
    pub wake_mode: CronWakeMode,
    /// Whether this is a system-managed job (e.g. heartbeat). System jobs are
    /// hidden from the normal jobs table in the UI.
    #[serde(default)]
    pub system: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// Record of a completed run, stored in run history.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CronRunRecord {
    pub job_id: String,
    pub started_at_ms: u64,
    pub finished_at_ms: u64,
    pub status: RunStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// The session key used for this run (links to the session store).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_key: Option<String>,
}

/// Sandbox configuration for a cron job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CronSandboxConfig {
    /// Whether to run the job inside a sandbox. Defaults to true.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Override the sandbox image. If `None`, uses the default image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Whether to auto-prune the sandbox container after cron completion.
    /// When `None`, falls back to the global `auto_prune_cron_containers` config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_prune_container: Option<bool>,
}

impl Default for CronSandboxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            image: None,
            auto_prune_container: None,
        }
    }
}

/// Input for creating a new job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CronJobCreate {
    /// Optional ID for the job. If not provided, a UUID will be generated.
    /// Use a fixed ID for system jobs to preserve run history across restarts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub schedule: CronSchedule,
    pub payload: CronPayload,
    #[serde(default)]
    pub session_target: SessionTarget,
    #[serde(default)]
    pub delete_after_run: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub system: bool,
    #[serde(default)]
    pub sandbox: CronSandboxConfig,
    #[serde(default)]
    pub wake_mode: CronWakeMode,
}

fn default_true() -> bool {
    true
}

/// Patch for updating an existing job.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CronJobPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<CronSchedule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<CronPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_target: Option<SessionTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_after_run: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<CronSandboxConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake_mode: Option<CronWakeMode>,
}

/// Summary status of the cron system.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CronStatus {
    pub running: bool,
    pub job_count: usize,
    pub enabled_count: usize,
    pub next_run_at_ms: Option<u64>,
}

/// Notification emitted when cron jobs change.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CronNotification {
    /// A new job was created.
    Created { job: CronJob },
    /// An existing job was updated.
    Updated { job: CronJob },
    /// A job was removed.
    Removed { job_id: String },
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_schedule_roundtrip_at() {
        let s = CronSchedule::At { at_ms: 1234567890 };
        let json = serde_json::to_string(&s).unwrap();
        let back: CronSchedule = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn test_schedule_roundtrip_every() {
        let s = CronSchedule::Every {
            every_ms: 60_000,
            anchor_ms: Some(1000),
        };
        let json = serde_json::to_string(&s).unwrap();
        let back: CronSchedule = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn test_schedule_roundtrip_cron() {
        let s = CronSchedule::Cron {
            expr: "0 9 * * *".into(),
            tz: Some("Europe/Paris".into()),
        };
        let json = serde_json::to_string(&s).unwrap();
        let back: CronSchedule = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn test_payload_system_event() {
        let p = CronPayload::SystemEvent {
            text: "hello".into(),
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("systemEvent"));
        let back: CronPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn test_payload_agent_turn() {
        let p = CronPayload::AgentTurn {
            message: "check emails".into(),
            model: None,
            agent_id: None,
            timeout_secs: Some(120),
            tool_controls: moltis_config::schema::AgentToolControls {
                active_tools: Some(vec!["classify_destination".into()]),
                tool_choice: Some(moltis_config::schema::ToolChoice::Tool {
                    name: "classify_destination".into(),
                }),
                session_key: None,
            },
            deliver: true,
            channel: Some("slack".into()),
            to: None,
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("active_tools"));
        assert!(json.contains("tool_choice"));
        let back: CronPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn test_cronjob_roundtrip() {
        let job = CronJob {
            id: "abc".into(),
            name: "test".into(),
            enabled: true,
            delete_after_run: false,
            schedule: CronSchedule::Cron {
                expr: "*/5 * * * *".into(),
                tz: None,
            },
            payload: CronPayload::SystemEvent {
                text: "ping".into(),
            },
            session_target: SessionTarget::Main,
            state: CronJobState::default(),
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
            system: false,
            created_at_ms: 1000,
            updated_at_ms: 1000,
        };
        let json = serde_json::to_string(&job).unwrap();
        let back: CronJob = serde_json::from_str(&json).unwrap();
        assert_eq!(job, back);
    }

    #[test]
    fn test_session_target_default_is_isolated() {
        assert_eq!(SessionTarget::default(), SessionTarget::Isolated);
    }

    #[test]
    fn test_run_record_roundtrip() {
        let rec = CronRunRecord {
            job_id: "j1".into(),
            started_at_ms: 1000,
            finished_at_ms: 2000,
            status: RunStatus::Ok,
            error: None,
            duration_ms: 1000,
            output: Some("done".into()),
            input_tokens: None,
            output_tokens: None,
            session_key: None,
        };
        let json = serde_json::to_string(&rec).unwrap();
        let back: CronRunRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(rec, back);
        // Optional fields should be absent from JSON when None.
        assert!(!json.contains("inputTokens"));
        assert!(!json.contains("outputTokens"));
        assert!(!json.contains("sessionKey"));
    }

    #[test]
    fn test_run_record_with_tokens() {
        let rec = CronRunRecord {
            job_id: "j1".into(),
            started_at_ms: 1000,
            finished_at_ms: 2000,
            status: RunStatus::Ok,
            error: None,
            duration_ms: 1000,
            output: Some("done".into()),
            input_tokens: Some(150),
            output_tokens: Some(42),
            session_key: None,
        };
        let json = serde_json::to_string(&rec).unwrap();
        let back: CronRunRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(rec, back);
        assert_eq!(back.input_tokens, Some(150));
        assert_eq!(back.output_tokens, Some(42));
    }

    #[test]
    fn test_run_record_with_session_key() {
        let rec = CronRunRecord {
            job_id: "j1".into(),
            started_at_ms: 1000,
            finished_at_ms: 2000,
            status: RunStatus::Ok,
            error: None,
            duration_ms: 1000,
            output: None,
            input_tokens: None,
            output_tokens: None,
            session_key: Some("cron:abc-123".into()),
        };
        let json = serde_json::to_string(&rec).unwrap();
        assert!(json.contains("sessionKey"));
        let back: CronRunRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(rec, back);
        assert_eq!(back.session_key.as_deref(), Some("cron:abc-123"));
    }

    #[test]
    fn test_run_record_deserialize_without_tokens() {
        // Old records without token or session_key fields should deserialize with None.
        let json = r#"{"jobId":"j1","startedAtMs":1000,"finishedAtMs":2000,"status":"ok","durationMs":1000}"#;
        let rec: CronRunRecord = serde_json::from_str(json).unwrap();
        assert_eq!(rec.input_tokens, None);
        assert_eq!(rec.output_tokens, None);
        assert_eq!(rec.session_key, None);
    }

    #[test]
    fn test_job_create_defaults() {
        let json = r#"{
            "name": "test",
            "schedule": { "kind": "at", "at_ms": 1000 },
            "payload": { "kind": "systemEvent", "text": "hi" }
        }"#;
        let create: CronJobCreate = serde_json::from_str(json).unwrap();
        assert!(create.id.is_none());
        assert!(create.enabled);
        assert!(!create.delete_after_run);
        assert_eq!(create.session_target, SessionTarget::Isolated);
        assert!(create.sandbox.enabled);
        assert!(create.sandbox.image.is_none());
    }

    #[test]
    fn test_sandbox_config_default() {
        let cfg = CronSandboxConfig::default();
        assert!(cfg.enabled);
        assert!(cfg.image.is_none());
        assert!(cfg.auto_prune_container.is_none());
    }

    #[test]
    fn test_sandbox_config_roundtrip() {
        let cfg = CronSandboxConfig {
            enabled: false,
            image: Some("custom:latest".into()),
            auto_prune_container: Some(true),
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let back: CronSandboxConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn test_sandbox_config_deserialize_missing_defaults() {
        let cfg: CronSandboxConfig = serde_json::from_str("{}").unwrap();
        assert!(cfg.enabled);
        assert!(cfg.image.is_none());
        assert!(cfg.auto_prune_container.is_none());
    }

    #[test]
    fn test_sandbox_config_auto_prune_explicit() {
        let json = r#"{"enabled": true, "autoPruneContainer": false}"#;
        let cfg: CronSandboxConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.auto_prune_container, Some(false));
    }

    #[test]
    fn test_cronjob_with_sandbox_roundtrip() {
        let job = CronJob {
            id: "abc".into(),
            name: "test".into(),
            enabled: true,
            delete_after_run: false,
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "go".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            state: CronJobState::default(),
            sandbox: CronSandboxConfig {
                enabled: false,
                image: Some("my-image:v1".into()),
                auto_prune_container: None,
            },
            wake_mode: CronWakeMode::default(),
            system: false,
            created_at_ms: 1000,
            updated_at_ms: 1000,
        };
        let json = serde_json::to_string(&job).unwrap();
        let back: CronJob = serde_json::from_str(&json).unwrap();
        assert_eq!(job, back);
        assert!(!back.sandbox.enabled);
        assert_eq!(back.sandbox.image.as_deref(), Some("my-image:v1"));
    }

    #[test]
    fn test_cron_status_serialize() {
        let s = CronStatus {
            running: true,
            job_count: 5,
            enabled_count: 3,
            next_run_at_ms: Some(999),
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["running"], true);
        assert_eq!(v["jobCount"], 5);
    }

    #[test]
    fn test_wake_mode_serde_roundtrip() {
        let now = CronWakeMode::Now;
        let json = serde_json::to_string(&now).unwrap();
        assert_eq!(json, "\"now\"");
        let back: CronWakeMode = serde_json::from_str(&json).unwrap();
        assert_eq!(back, CronWakeMode::Now);

        let next = CronWakeMode::NextHeartbeat;
        let json = serde_json::to_string(&next).unwrap();
        assert_eq!(json, "\"nextHeartbeat\"");
        let back: CronWakeMode = serde_json::from_str(&json).unwrap();
        assert_eq!(back, CronWakeMode::NextHeartbeat);
    }

    #[test]
    fn test_wake_mode_default() {
        assert_eq!(CronWakeMode::default(), CronWakeMode::NextHeartbeat);
    }

    #[test]
    fn test_wake_mode_backward_compat_missing_field() {
        // Old jobs without wakeMode should deserialize with default.
        let json = r#"{
            "id": "abc",
            "name": "test",
            "enabled": true,
            "deleteAfterRun": false,
            "schedule": { "kind": "at", "at_ms": 1000 },
            "payload": { "kind": "systemEvent", "text": "hi" },
            "sessionTarget": "main",
            "state": {},
            "sandbox": {},
            "system": false,
            "createdAtMs": 1000,
            "updatedAtMs": 1000
        }"#;
        let job: CronJob = serde_json::from_str(json).unwrap();
        assert_eq!(job.wake_mode, CronWakeMode::NextHeartbeat);
    }

    #[test]
    fn test_cronjob_create_with_wake_mode() {
        let json = r#"{
            "name": "test",
            "schedule": { "kind": "at", "at_ms": 1000 },
            "payload": { "kind": "systemEvent", "text": "hi" },
            "wakeMode": "now"
        }"#;
        let create: CronJobCreate = serde_json::from_str(json).unwrap();
        assert_eq!(create.wake_mode, CronWakeMode::Now);
    }

    #[test]
    fn test_cronjob_patch_with_wake_mode() {
        let json = r#"{ "wakeMode": "now" }"#;
        let patch: CronJobPatch = serde_json::from_str(json).unwrap();
        assert_eq!(patch.wake_mode, Some(CronWakeMode::Now));
    }
}

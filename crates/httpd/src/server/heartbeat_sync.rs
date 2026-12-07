//! Startup synchronization of the built-in `__heartbeat__` cron job from config.

use {
    moltis_config::schema::HeartbeatConfig,
    moltis_cron::{
        heartbeat::{
            DEFAULT_INTERVAL_MS, HeartbeatPromptSource, build_heartbeat_payload, parse_interval_ms,
            resolve_heartbeat_prompt,
        },
        service::CronService,
        types::{
            CronJobCreate, CronJobPatch, CronSandboxConfig, CronSchedule, CronWakeMode,
            SessionTarget,
        },
    },
};

pub(crate) const HEARTBEAT_JOB_ID: &str = "__heartbeat__";

/// Upsert or remove the built-in `__heartbeat__` cron job to match `hb` and
/// `heartbeat_md`.
///
/// Uses a fixed job ID (`__heartbeat__`) so run history persists across
/// restarts.
#[tracing::instrument(skip(cron_service, hb, heartbeat_md), fields(enabled = hb.enabled, every = %hb.every))]
pub(crate) async fn sync_heartbeat_job(
    cron_service: &CronService,
    hb: &HeartbeatConfig,
    heartbeat_md: Option<&str>,
) {
    let interval_ms = parse_interval_ms(&hb.every).unwrap_or(DEFAULT_INTERVAL_MS);
    let (prompt, prompt_source) = resolve_heartbeat_prompt(hb.prompt.as_deref(), heartbeat_md);
    if prompt_source == HeartbeatPromptSource::HeartbeatMd {
        tracing::info!("loaded heartbeat prompt from HEARTBEAT.md");
    }
    if hb.prompt.as_deref().is_some_and(|p| !p.trim().is_empty())
        && heartbeat_md.is_some_and(|p| !p.trim().is_empty())
        && prompt_source == HeartbeatPromptSource::Config
    {
        tracing::warn!(
            "heartbeat prompt source conflict: config heartbeat.prompt overrides HEARTBEAT.md"
        );
    }

    // Check if heartbeat job already exists.
    let existing = cron_service.list().await;
    let existing_job = existing.iter().find(|j| j.id == HEARTBEAT_JOB_ID);

    // Skip heartbeat when there is no meaningful prompt (no config prompt,
    // no HEARTBEAT.md content). The built-in default prompt is generic and
    // wastes LLM calls when the user hasn't configured anything.
    let has_prompt = prompt_source != HeartbeatPromptSource::Default;

    if hb.enabled && has_prompt {
        let payload = build_heartbeat_payload(hb, prompt);
        let sandbox = CronSandboxConfig {
            enabled: hb.sandbox_enabled,
            image: hb.sandbox_image.clone(),
            auto_prune_container: None,
        };
        if existing_job.is_some() {
            let patch = CronJobPatch {
                schedule: Some(CronSchedule::Every {
                    every_ms: interval_ms,
                    anchor_ms: None,
                }),
                payload: Some(payload),
                enabled: Some(true),
                sandbox: Some(sandbox),
                ..Default::default()
            };
            match cron_service.update(HEARTBEAT_JOB_ID, patch).await {
                Ok(job) => tracing::info!(id = %job.id, "heartbeat job updated"),
                Err(e) => tracing::warn!("failed to update heartbeat job: {e}"),
            }
        } else {
            let create = CronJobCreate {
                id: Some(HEARTBEAT_JOB_ID.into()),
                name: HEARTBEAT_JOB_ID.into(),
                schedule: CronSchedule::Every {
                    every_ms: interval_ms,
                    anchor_ms: None,
                },
                payload,
                session_target: SessionTarget::Named("heartbeat".into()),
                delete_after_run: false,
                enabled: true,
                system: true,
                sandbox,
                wake_mode: CronWakeMode::default(),
            };
            match cron_service.add(create).await {
                Ok(job) => tracing::info!(id = %job.id, "heartbeat job created"),
                Err(e) => tracing::warn!("failed to create heartbeat job: {e}"),
            }
        }
    } else if existing_job.is_some() {
        // Heartbeat is disabled or has no prompt content — remove the job.
        let _ = cron_service.remove(HEARTBEAT_JOB_ID).await;
        if !hb.enabled {
            tracing::info!("heartbeat job removed (disabled)");
        } else {
            tracing::info!("heartbeat job removed (no prompt configured)");
        }
    } else if hb.enabled && !has_prompt {
        tracing::info!("heartbeat skipped: no prompt in config and HEARTBEAT.md is empty");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::Arc;

    use {
        moltis_config::schema::{AgentToolControls, HeartbeatConfig, ToolChoice},
        moltis_cron::{
            service::{AgentTurnFn, AgentTurnResult, CronService, SystemEventFn},
            store_memory::InMemoryStore,
            types::CronPayload,
        },
    };

    use super::*;

    fn test_cron_service() -> Arc<CronService> {
        let on_sys: SystemEventFn = Arc::new(|_| {});
        let on_turn: AgentTurnFn = Arc::new(|_| {
            Box::pin(async {
                Ok(AgentTurnResult {
                    output: String::new(),
                    input_tokens: None,
                    output_tokens: None,
                    session_key: None,
                    delivery_error: None,
                })
            })
        });
        CronService::new(Arc::new(InMemoryStore::new()), on_sys, on_turn)
    }

    #[tokio::test]
    async fn sync_heartbeat_job_propagates_tool_controls_on_create_and_update() {
        let svc = test_cron_service();
        let initial_controls = AgentToolControls {
            active_tools: Some(vec!["check_notifications".into(), "send_message".into()]),
            tool_choice: Some(ToolChoice::Tool {
                name: "check_notifications".into(),
            }),
            session_key: None,
        };
        let hb = HeartbeatConfig {
            enabled: true,
            every: "15m".into(),
            prompt: Some("Check notifications and report urgent items.".into()),
            tool_controls: initial_controls.clone(),
            ..Default::default()
        };

        // Create path.
        sync_heartbeat_job(&svc, &hb, None).await;
        let jobs = svc.list().await;
        assert_eq!(jobs.len(), 1);
        match &jobs[0].payload {
            CronPayload::AgentTurn { tool_controls, .. } => {
                assert_eq!(tool_controls, &initial_controls);
            },
            other => panic!("expected AgentTurn payload, got {other:?}"),
        }

        // Update path with changed tool_controls.
        let updated_controls = AgentToolControls {
            active_tools: Some(vec!["send_message".into()]),
            tool_choice: Some(ToolChoice::Auto),
            session_key: None,
        };
        let hb_updated = HeartbeatConfig {
            tool_controls: updated_controls.clone(),
            ..hb
        };
        sync_heartbeat_job(&svc, &hb_updated, None).await;
        let jobs = svc.list().await;
        assert_eq!(jobs.len(), 1);
        match &jobs[0].payload {
            CronPayload::AgentTurn { tool_controls, .. } => {
                assert_eq!(tool_controls, &updated_controls);
            },
            other => panic!("expected AgentTurn payload, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn sync_heartbeat_job_defaults_to_empty_tool_controls() {
        let svc = test_cron_service();
        let hb = HeartbeatConfig {
            enabled: true,
            prompt: Some("Check inbox".into()),
            ..Default::default()
        };

        sync_heartbeat_job(&svc, &hb, None).await;
        let jobs = svc.list().await;
        assert_eq!(jobs.len(), 1);
        match &jobs[0].payload {
            CronPayload::AgentTurn { tool_controls, .. } => {
                assert_eq!(tool_controls, &AgentToolControls::default());
            },
            other => panic!("expected AgentTurn payload, got {other:?}"),
        }
    }
}

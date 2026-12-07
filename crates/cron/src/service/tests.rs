#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};

use {super::*, crate::store_memory::InMemoryStore};

fn noop_system_event() -> SystemEventFn {
    Arc::new(|_text| {})
}

fn noop_agent_turn() -> AgentTurnFn {
    Arc::new(|_req| {
        Box::pin(async {
            Ok(AgentTurnResult {
                output: "ok".into(),
                input_tokens: None,
                output_tokens: None,
                session_key: None,
                delivery_error: None,
            })
        })
    })
}

fn counting_system_event(counter: Arc<AtomicUsize>) -> SystemEventFn {
    Arc::new(move |_text| {
        counter.fetch_add(1, Ordering::SeqCst);
    })
}

fn counting_agent_turn(counter: Arc<AtomicUsize>) -> AgentTurnFn {
    Arc::new(move |_req| {
        let c = Arc::clone(&counter);
        Box::pin(async move {
            c.fetch_add(1, Ordering::SeqCst);
            Ok(AgentTurnResult {
                output: "done".into(),
                input_tokens: None,
                output_tokens: None,
                session_key: None,
                delivery_error: None,
            })
        })
    })
}

fn make_svc(store: Arc<InMemoryStore>, sys: SystemEventFn, agent: AgentTurnFn) -> Arc<CronService> {
    CronService::new(store, sys, agent)
}

#[tokio::test]
async fn test_add_and_list() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store.clone(), noop_system_event(), noop_agent_turn());

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "test".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    let jobs = svc.list().await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, job.id);
    assert!(jobs[0].state.next_run_at_ms.is_some());
}

#[tokio::test]
async fn test_add_validates_session_target() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    // main + agentTurn should fail
    let result = svc
        .add(CronJobCreate {
            id: None,
            name: "bad".into(),
            schedule: CronSchedule::At {
                at_ms: 9999999999999,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Main,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_update_job() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "orig".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    let updated = svc
        .update(&job.id, CronJobPatch {
            name: Some("renamed".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    assert_eq!(updated.name, "renamed");
}

#[tokio::test]
async fn test_remove_job() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "del".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    svc.remove(&job.id).await.unwrap();
    assert!(svc.list().await.is_empty());
}

#[tokio::test]
async fn test_status() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let status = svc.status().await;
    assert!(!status.running);
    assert_eq!(status.job_count, 0);
}

#[tokio::test]
async fn test_force_run() {
    let counter = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(
        store,
        noop_system_event(),
        counting_agent_turn(counter.clone()),
    );

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "force".into(),
            schedule: CronSchedule::Every {
                every_ms: 999_999_999,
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
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    let run = svc.run(&job.id, false).await.unwrap();
    assert_eq!(run.status, RunStatus::Ok);
    assert_eq!(run.output.as_deref(), Some("done"));
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_run_returns_recorded_agent_failure() {
    let agent_turn: AgentTurnFn =
        Arc::new(|_| Box::pin(async { Err(Error::message("agent turn failed")) }));
    let svc = make_svc(
        Arc::new(InMemoryStore::new()),
        noop_system_event(),
        agent_turn,
    );
    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "failing".into(),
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
                deliver: true,
                channel: Some("main".into()),
                to: Some("recipient".into()),
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    let run = svc.run(&job.id, false).await.unwrap();

    assert_eq!(run.status, RunStatus::Error);
    assert_eq!(run.error.as_deref(), Some("agent turn failed"));
    assert!(run.output.is_none());
    assert!(run.input_tokens.is_none());
    assert!(run.output_tokens.is_none());
    assert!(run.session_key.is_none());
}

#[tokio::test]
async fn test_run_preserves_agent_result_when_delivery_fails() {
    let agent_turn: AgentTurnFn = Arc::new(|_| {
        Box::pin(async {
            Ok(AgentTurnResult {
                output: "completed report".into(),
                input_tokens: Some(42),
                output_tokens: Some(17),
                session_key: Some("cron:delivery-test".into()),
                delivery_error: Some("channel unavailable".into()),
            })
        })
    });
    let svc = make_svc(
        Arc::new(InMemoryStore::new()),
        noop_system_event(),
        agent_turn,
    );
    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "delivery failure".into(),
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
                deliver: true,
                channel: Some("main".into()),
                to: Some("recipient".into()),
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    let run = svc.run(&job.id, false).await.unwrap();

    assert_eq!(run.status, RunStatus::Error);
    assert_eq!(run.error.as_deref(), Some("channel unavailable"));
    assert_eq!(run.output.as_deref(), Some("completed report"));
    assert_eq!(run.input_tokens, Some(42));
    assert_eq!(run.output_tokens, Some(17));
    assert_eq!(run.session_key.as_deref(), Some("cron:delivery-test"));

    let stored_runs = svc.runs(&job.id, 1).await.unwrap();
    assert_eq!(stored_runs, vec![run]);
}

#[tokio::test]
async fn test_run_disabled_fails_without_force() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "disabled".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: false,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    assert!(svc.run(&job.id, false).await.is_err());
    assert!(svc.run(&job.id, true).await.is_ok());
}

#[tokio::test]
async fn test_system_event_execution() {
    let counter = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(
        store,
        counting_system_event(counter.clone()),
        noop_agent_turn(),
    );

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "sys".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::SystemEvent {
                text: "ping".into(),
            },
            session_target: SessionTarget::Main,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    svc.run(&job.id, true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_start_stop() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    svc.start().await.unwrap();
    let status = svc.status().await;
    assert!(status.running);

    svc.stop().await;
    let status = svc.status().await;
    assert!(!status.running);
}

#[tokio::test]
async fn test_one_shot_disabled_after_run() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    // Use a past at_ms so compute_next_run returns None after execution.
    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "oneshot".into(),
            schedule: CronSchedule::At { at_ms: 1000 }, // far past
            payload: CronPayload::AgentTurn {
                message: "once".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    // next_run_at_ms is None because at_ms is in the past, but job is still enabled.
    svc.run(&job.id, true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    let jobs = svc.list().await;
    let j = jobs.iter().find(|j| j.id == job.id).unwrap();
    assert!(!j.enabled, "one-shot job should be disabled after run");
}

#[tokio::test]
async fn test_rate_limiting() {
    let store = Arc::new(InMemoryStore::new());
    // Create service with strict rate limit: 3 jobs per 60 seconds.
    let svc = CronService::with_config(
        store,
        noop_system_event(),
        noop_agent_turn(),
        None,
        RateLimitConfig {
            max_per_window: 3,
            window_ms: 60_000,
        },
        DEFAULT_WAKE_COOLDOWN_MS,
    );

    let create_job = || CronJobCreate {
        id: None,
        name: "test".into(),
        schedule: CronSchedule::Every {
            every_ms: 60_000,
            anchor_ms: None,
        },
        payload: CronPayload::AgentTurn {
            message: "hi".into(),
            model: None,
            agent_id: None,
            timeout_secs: None,
            tool_controls: Default::default(),
            deliver: false,
            channel: None,
            to: None,
        },
        session_target: SessionTarget::Isolated,
        delete_after_run: false,
        enabled: true,
        system: false,
        sandbox: CronSandboxConfig::default(),
        wake_mode: CronWakeMode::default(),
    };

    // First 3 jobs should succeed.
    svc.add(create_job()).await.unwrap();
    svc.add(create_job()).await.unwrap();
    svc.add(create_job()).await.unwrap();

    // 4th job should fail due to rate limit.
    let result = svc.add(create_job()).await;
    assert!(result.is_err());
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("rate limit exceeded")
    );
}

#[tokio::test]
async fn test_rate_limiting_skips_system_jobs() {
    let store = Arc::new(InMemoryStore::new());
    // Create service with strict rate limit: 1 job per 60 seconds.
    let svc = CronService::with_config(
        store,
        noop_system_event(),
        noop_agent_turn(),
        None,
        RateLimitConfig {
            max_per_window: 1,
            window_ms: 60_000,
        },
        DEFAULT_WAKE_COOLDOWN_MS,
    );

    let create_system_job = || CronJobCreate {
        id: None,
        name: "system-job".into(),
        schedule: CronSchedule::Every {
            every_ms: 60_000,
            anchor_ms: None,
        },
        payload: CronPayload::SystemEvent {
            text: "heartbeat".into(),
        },
        session_target: SessionTarget::Main,
        delete_after_run: false,
        enabled: true,
        system: true, // This is a system job
        sandbox: CronSandboxConfig::default(),
        wake_mode: CronWakeMode::default(),
    };

    // System jobs should bypass rate limiting.
    svc.add(create_system_job()).await.unwrap();
    svc.add(create_system_job()).await.unwrap();
    svc.add(create_system_job()).await.unwrap();

    // All should succeed.
    assert_eq!(svc.list().await.len(), 3);
}

#[tokio::test]
async fn test_start_executes_due_jobs_and_records_runs() {
    let counter = Arc::new(AtomicUsize::new(0));
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(
        store,
        noop_system_event(),
        counting_agent_turn(Arc::clone(&counter)),
    );

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "live-timer".into(),
            schedule: CronSchedule::Every {
                every_ms: 25,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "tick".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    svc.start().await.unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        while counter.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("cron scheduler did not execute any due jobs in time");

    let runs = svc.runs(&job.id, 10).await.unwrap();
    assert!(
        !runs.is_empty(),
        "expected at least one persisted run record"
    );

    svc.stop().await;
}

#[tokio::test]
async fn test_clear_stuck_jobs_handles_future_running_at_without_overflow() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let job = svc
        .add(CronJobCreate {
            id: None,
            name: "future-running-at".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();

    let now = now_ms();
    svc.update_job_state(&job.id, |state| {
        state.running_at_ms = Some(now + 1_000);
    })
    .await;

    svc.clear_stuck_jobs(now).await;

    let jobs = svc.list().await;
    let job_state = jobs
        .iter()
        .find(|j| j.id == job.id)
        .expect("job should exist");
    assert_eq!(job_state.state.running_at_ms, Some(now + 1_000));
    assert!(job_state.state.last_error.is_none());
}

#[tokio::test]
async fn test_wake_sets_next_run_at_now() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    // Create a heartbeat job with future next_run_at_ms.
    svc.add(CronJobCreate {
        id: Some("__heartbeat__".into()),
        name: "__heartbeat__".into(),
        schedule: CronSchedule::Every {
            every_ms: 999_999_999,
            anchor_ms: None,
        },
        payload: CronPayload::AgentTurn {
            message: "heartbeat".into(),
            model: None,
            agent_id: None,
            timeout_secs: None,
            tool_controls: Default::default(),
            deliver: false,
            channel: None,
            to: None,
        },
        session_target: SessionTarget::Named("heartbeat".into()),
        delete_after_run: false,
        enabled: true,
        system: true,
        sandbox: CronSandboxConfig::default(),
        wake_mode: CronWakeMode::default(),
    })
    .await
    .unwrap();

    let before = svc.list().await;
    let hb = before.iter().find(|j| j.id == "__heartbeat__").unwrap();
    let original_next = hb.state.next_run_at_ms.unwrap();

    svc.wake("test").await;

    let after = svc.list().await;
    let hb = after.iter().find(|j| j.id == "__heartbeat__").unwrap();
    assert!(hb.state.next_run_at_ms.unwrap() <= original_next);
}

#[tokio::test]
async fn test_wake_noop_when_running() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    svc.add(CronJobCreate {
        id: Some("__heartbeat__".into()),
        name: "__heartbeat__".into(),
        schedule: CronSchedule::Every {
            every_ms: 999_999_999,
            anchor_ms: None,
        },
        payload: CronPayload::AgentTurn {
            message: "heartbeat".into(),
            model: None,
            agent_id: None,
            timeout_secs: None,
            tool_controls: Default::default(),
            deliver: false,
            channel: None,
            to: None,
        },
        session_target: SessionTarget::Named("heartbeat".into()),
        delete_after_run: false,
        enabled: true,
        system: true,
        sandbox: CronSandboxConfig::default(),
        wake_mode: CronWakeMode::default(),
    })
    .await
    .unwrap();

    // Simulate running state.
    svc.update_job_state("__heartbeat__", |state| {
        state.running_at_ms = Some(now_ms());
    })
    .await;

    let before = svc.list().await;
    let hb_before = before.iter().find(|j| j.id == "__heartbeat__").unwrap();
    let next_before = hb_before.state.next_run_at_ms;

    svc.wake("test").await;

    let after = svc.list().await;
    let hb_after = after.iter().find(|j| j.id == "__heartbeat__").unwrap();
    assert_eq!(hb_after.state.next_run_at_ms, next_before);
}

#[tokio::test]
async fn test_wake_noop_when_disabled() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    svc.add(CronJobCreate {
        id: Some("__heartbeat__".into()),
        name: "__heartbeat__".into(),
        schedule: CronSchedule::Every {
            every_ms: 999_999_999,
            anchor_ms: None,
        },
        payload: CronPayload::AgentTurn {
            message: "heartbeat".into(),
            model: None,
            agent_id: None,
            timeout_secs: None,
            tool_controls: Default::default(),
            deliver: false,
            channel: None,
            to: None,
        },
        session_target: SessionTarget::Named("heartbeat".into()),
        delete_after_run: false,
        enabled: false,
        system: true,
        sandbox: CronSandboxConfig::default(),
        wake_mode: CronWakeMode::default(),
    })
    .await
    .unwrap();

    let before = svc.list().await;
    let hb = before.iter().find(|j| j.id == "__heartbeat__").unwrap();
    let next_before = hb.state.next_run_at_ms;

    svc.wake("test").await;

    let after = svc.list().await;
    let hb = after.iter().find(|j| j.id == "__heartbeat__").unwrap();
    assert_eq!(hb.state.next_run_at_ms, next_before);
}

#[tokio::test]
async fn test_events_queue_accessible() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());
    assert!(svc.events_queue().is_empty().await);
    svc.events_queue()
        .enqueue("test".into(), "unit-test".into())
        .await;
    assert!(!svc.events_queue().is_empty().await);
}

#[tokio::test]
async fn test_deliver_requires_channel_and_to() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    // deliver=true but no channel/to → error
    let err = svc
        .add(CronJobCreate {
            id: None,
            name: "bad".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: true,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await;
    assert!(err.is_err());
    assert!(
        err.unwrap_err()
            .to_string()
            .contains("deliver=true requires")
    );
}

#[tokio::test]
async fn test_deliver_with_both_fields_succeeds() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let result = svc
        .add(CronJobCreate {
            id: None,
            name: "good".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: true,
                channel: Some("telegram_bot".into()),
                to: Some("123456".into()),
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_deliver_false_allows_missing_channel() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let result = svc
        .add(CronJobCreate {
            id: None,
            name: "ok".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: false,
                channel: None,
                to: None,
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_deliver_empty_string_channel_fails() {
    let store = Arc::new(InMemoryStore::new());
    let svc = make_svc(store, noop_system_event(), noop_agent_turn());

    let err = svc
        .add(CronJobCreate {
            id: None,
            name: "empty".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::AgentTurn {
                message: "hi".into(),
                model: None,
                agent_id: None,
                timeout_secs: None,
                tool_controls: Default::default(),
                deliver: true,
                channel: Some(String::new()),
                to: Some("123".into()),
            },
            session_target: SessionTarget::Isolated,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await;
    assert!(err.is_err());
    assert!(
        err.unwrap_err()
            .to_string()
            .contains("deliver=true requires")
    );
}

#[tokio::test]
async fn test_wake_noop_within_cooldown_after_last_run() {
    let svc = make_heartbeat_svc().await;

    // Set last_run_at_ms to 1 minute ago (within 5-min cooldown).
    svc.update_job_state("__heartbeat__", |state| {
        state.last_run_at_ms = Some(now_ms() - 60_000);
    })
    .await;

    let next_before = get_hb_next_run(&svc).await;

    svc.wake(WAKE_REASON_EXEC_EVENT).await;

    // next_run_at_ms should NOT have been updated — wake was skipped.
    assert_eq!(get_hb_next_run(&svc).await, next_before);
}

#[tokio::test]
async fn test_wake_allowed_after_cooldown_expires() {
    let svc = make_heartbeat_svc().await;

    // Set last_run_at_ms to 10 minutes ago (beyond 5-min cooldown).
    svc.update_job_state("__heartbeat__", |state| {
        state.last_run_at_ms = Some(now_ms() - 10 * 60 * 1000);
    })
    .await;

    let pre_wake = now_ms();
    svc.wake(WAKE_REASON_EXEC_EVENT).await;
    let post_wake = now_ms();

    let new_next = get_hb_next_run(&svc).await.unwrap();
    assert!(
        new_next >= pre_wake && new_next <= post_wake,
        "next_run_at_ms should be set to ~now, got {new_next}"
    );
}

#[tokio::test]
async fn test_wake_allowed_when_no_last_run() {
    let svc = make_heartbeat_svc().await;

    // No last_run_at_ms set — first-ever wake should proceed.
    svc.wake(WAKE_REASON_EXEC_EVENT).await;

    assert!(get_hb_next_run(&svc).await.is_some());
}

#[tokio::test]
async fn test_wake_cron_event_bypasses_cooldown() {
    let svc = make_heartbeat_svc().await;

    // Set last_run_at_ms to 1 minute ago (within cooldown).
    svc.update_job_state("__heartbeat__", |state| {
        state.last_run_at_ms = Some(now_ms() - 60_000);
    })
    .await;

    let pre_wake = now_ms();
    svc.wake(WAKE_REASON_CRON_EVENT).await;
    let post_wake = now_ms();

    // CronWakeMode::Now wakes must never be suppressed.
    let new_next = get_hb_next_run(&svc).await.unwrap();
    assert!(
        new_next >= pre_wake && new_next <= post_wake,
        "cron-event wake should not be suppressed by cooldown, got {new_next}"
    );
}

/// Helper: create a service with a single heartbeat job and a far-future schedule.
async fn make_heartbeat_svc() -> Arc<CronService> {
    make_heartbeat_svc_with_cooldown(DEFAULT_WAKE_COOLDOWN_MS).await
}

/// Helper: create a service with a single heartbeat job, custom wake cooldown.
async fn make_heartbeat_svc_with_cooldown(cooldown_ms: u64) -> Arc<CronService> {
    let store = Arc::new(InMemoryStore::new());
    let svc = CronService::with_config(
        store,
        noop_system_event(),
        noop_agent_turn(),
        None,
        RateLimitConfig::default(),
        cooldown_ms,
    );
    svc.add(CronJobCreate {
        id: Some("__heartbeat__".into()),
        name: "__heartbeat__".into(),
        schedule: CronSchedule::Every {
            every_ms: 999_999_999,
            anchor_ms: None,
        },
        payload: CronPayload::AgentTurn {
            message: "heartbeat".into(),
            model: None,
            agent_id: None,
            timeout_secs: None,
            tool_controls: Default::default(),
            deliver: false,
            channel: None,
            to: None,
        },
        session_target: SessionTarget::Named("heartbeat".into()),
        delete_after_run: false,
        enabled: true,
        system: true,
        sandbox: CronSandboxConfig::default(),
        wake_mode: CronWakeMode::default(),
    })
    .await
    .unwrap();
    svc
}

/// Helper: get the heartbeat job's next_run_at_ms.
async fn get_hb_next_run(svc: &Arc<CronService>) -> Option<u64> {
    svc.list()
        .await
        .iter()
        .find(|j| j.id == "__heartbeat__")
        .and_then(|j| j.state.next_run_at_ms)
}

#[tokio::test]
async fn test_custom_wake_cooldown_propagates_through_constructor() {
    let svc = make_heartbeat_svc_with_cooldown(30_000).await;

    // last_run 15 seconds ago — within 30s custom cooldown → wake suppressed.
    svc.update_job_state("__heartbeat__", |state| {
        state.last_run_at_ms = Some(now_ms() - 15_000);
    })
    .await;

    let next_before = get_hb_next_run(&svc).await;
    svc.wake(WAKE_REASON_EXEC_EVENT).await;
    assert_eq!(
        get_hb_next_run(&svc).await,
        next_before,
        "wake should be suppressed within custom 30s cooldown"
    );

    // last_run 45 seconds ago — beyond 30s custom cooldown → wake proceeds.
    svc.update_job_state("__heartbeat__", |state| {
        state.last_run_at_ms = Some(now_ms() - 45_000);
    })
    .await;

    let pre_wake = now_ms();
    svc.wake(WAKE_REASON_EXEC_EVENT).await;
    let post_wake = now_ms();
    let new_next = get_hb_next_run(&svc).await.unwrap();
    assert!(
        new_next >= pre_wake && new_next <= post_wake,
        "wake should proceed after custom 30s cooldown expires"
    );
}

#[tokio::test]
async fn test_zero_wake_cooldown_disables_guard() {
    let svc = make_heartbeat_svc_with_cooldown(0).await;

    // last_run just 1 second ago — would be suppressed with any nonzero cooldown.
    svc.update_job_state("__heartbeat__", |state| {
        state.last_run_at_ms = Some(now_ms() - 1_000);
    })
    .await;

    let pre_wake = now_ms();
    svc.wake(WAKE_REASON_EXEC_EVENT).await;
    let post_wake = now_ms();

    let new_next = get_hb_next_run(&svc).await.unwrap();
    assert!(
        new_next >= pre_wake && new_next <= post_wake,
        "wake should proceed when cooldown is zero (disabled)"
    );
}

// ── heartbeat active hours ───────────────────────────────────────────────

fn utc_ms(year: i32, month: u32, day: u32, hour: u32, min: u32) -> u64 {
    use chrono::TimeZone;
    Utc.with_ymd_and_hms(year, month, day, hour, min, 0)
        .unwrap()
        .timestamp_millis() as u64
}

fn make_svc_with_active_hours(start: &str, end: &str, timezone: &str) -> Arc<CronService> {
    CronService::with_events_queue(
        Arc::new(InMemoryStore::new()),
        noop_system_event(),
        noop_agent_turn(),
        None,
        RateLimitConfig::default(),
        DEFAULT_WAKE_COOLDOWN_MS,
        SystemEventsQueue::new(),
        Some(ActiveHoursConfig {
            start: start.into(),
            end: end.into(),
            timezone: timezone.into(),
        }),
    )
}

async fn add_heartbeat_due_at(svc: &Arc<CronService>, every_ms: u64, due_at_ms: u64) {
    svc.add(CronJobCreate {
        id: Some("__heartbeat__".into()),
        name: "__heartbeat__".into(),
        schedule: CronSchedule::Every {
            every_ms,
            anchor_ms: None,
        },
        payload: CronPayload::AgentTurn {
            message: "tick".into(),
            model: None,
            agent_id: None,
            timeout_secs: None,
            tool_controls: Default::default(),
            deliver: false,
            channel: None,
            to: None,
        },
        session_target: SessionTarget::Named("heartbeat".into()),
        delete_after_run: false,
        enabled: true,
        system: true,
        sandbox: CronSandboxConfig::default(),
        wake_mode: CronWakeMode::default(),
    })
    .await
    .unwrap();

    svc.update_job_state("__heartbeat__", |state| {
        state.next_run_at_ms = Some(due_at_ms);
    })
    .await;
}

#[tokio::test]
async fn heartbeat_default_window_skips_before_0800_and_runs_inside() {
    let svc = make_svc_with_active_hours("08:00", "24:00", "UTC");
    let at_0300 = utc_ms(2026, 1, 15, 3, 0);
    let at_0800 = utc_ms(2026, 1, 15, 8, 0);
    add_heartbeat_due_at(&svc, 30 * 60_000, at_0300).await;

    // 03:00 UTC is outside [08:00, 24:00) → skipped and deferred to 08:00 UTC.
    svc.process_due_jobs_at(at_0300).await;
    {
        let jobs = svc.jobs.read().await;
        assert!(jobs[0].state.running_at_ms.is_none());
        assert_eq!(jobs[0].state.next_run_at_ms, Some(at_0800));
    }

    // At 08:00 UTC the window is open → heartbeat runs.
    svc.process_due_jobs_at(at_0800).await;
    {
        let jobs = svc.jobs.read().await;
        assert_eq!(jobs[0].state.running_at_ms, Some(at_0800));
    }
}

#[tokio::test]
async fn heartbeat_enforces_configured_timezone_window() {
    // Issue #1205 repro: 07:00–23:00 Europe/Berlin (CET = UTC+1 in Jan).
    let svc = make_svc_with_active_hours("07:00", "23:00", "Europe/Berlin");
    let berlin_2330 = utc_ms(2026, 1, 15, 22, 30);
    let berlin_0700_next = utc_ms(2026, 1, 16, 6, 0);
    add_heartbeat_due_at(&svc, 30 * 60_000, berlin_2330).await;

    svc.process_due_jobs_at(berlin_2330).await;
    {
        let jobs = svc.jobs.read().await;
        assert!(jobs[0].state.running_at_ms.is_none());
        assert_eq!(jobs[0].state.next_run_at_ms, Some(berlin_0700_next));
    }

    svc.process_due_jobs_at(berlin_0700_next).await;
    {
        let jobs = svc.jobs.read().await;
        assert_eq!(jobs[0].state.running_at_ms, Some(berlin_0700_next));
    }
}

#[tokio::test]
async fn heartbeat_overnight_window_allows_night_and_skips_day() {
    let svc = make_svc_with_active_hours("22:00", "06:00", "UTC");
    let at_1200 = utc_ms(2026, 1, 15, 12, 0);
    let at_2200 = utc_ms(2026, 1, 15, 22, 0);
    let at_0200 = utc_ms(2026, 1, 16, 2, 0);
    add_heartbeat_due_at(&svc, 30 * 60_000, at_1200).await;

    // Midday is outside 22:00–06:00 → deferred to 22:00.
    svc.process_due_jobs_at(at_1200).await;
    {
        let jobs = svc.jobs.read().await;
        assert!(jobs[0].state.running_at_ms.is_none());
        assert_eq!(jobs[0].state.next_run_at_ms, Some(at_2200));
    }

    // 22:00 is inside → runs.
    svc.process_due_jobs_at(at_2200).await;
    {
        let jobs = svc.jobs.read().await;
        assert_eq!(jobs[0].state.running_at_ms, Some(at_2200));
    }

    // 02:00 is inside → runs.
    svc.update_job_state("__heartbeat__", |s| {
        s.running_at_ms = None;
        s.next_run_at_ms = Some(at_0200);
    })
    .await;
    svc.process_due_jobs_at(at_0200).await;
    {
        let jobs = svc.jobs.read().await;
        assert_eq!(jobs[0].state.running_at_ms, Some(at_0200));
    }
}

#[tokio::test]
async fn heartbeat_daily_interval_with_end_2400_defers_to_opening_not_full_day() {
    const DAY_MS: u64 = 24 * 60 * 60 * 1_000;
    let svc = make_svc_with_active_hours("08:00", "24:00", "UTC");
    let at_0200 = utc_ms(2026, 1, 15, 2, 0);
    let at_0800 = utc_ms(2026, 1, 15, 8, 0);
    add_heartbeat_due_at(&svc, DAY_MS, at_0200).await;

    svc.process_due_jobs_at(at_0200).await;
    let jobs = svc.jobs.read().await;
    assert!(jobs[0].state.running_at_ms.is_none());
    assert_eq!(jobs[0].state.next_run_at_ms, Some(at_0800));
}

#[tokio::test]
async fn heartbeat_empty_window_skips_and_rolls_forward() {
    let svc = make_svc_with_active_hours("12:00", "12:00", "UTC");
    let at_1200 = utc_ms(2026, 1, 15, 12, 0);
    add_heartbeat_due_at(&svc, 30_000, at_1200).await;

    svc.process_due_jobs_at(at_1200).await;
    let jobs = svc.jobs.read().await;
    assert!(jobs[0].state.running_at_ms.is_none());
    assert!(jobs[0].state.next_run_at_ms.is_some_and(|t| t > at_1200));
}

#[tokio::test]
async fn heartbeat_explicit_wake_bypasses_active_hours_once() {
    let svc = make_svc_with_active_hours("12:00", "12:00", "UTC");
    add_heartbeat_due_at(&svc, 30_000, now_ms()).await;

    svc.wake(WAKE_REASON_CRON_EVENT).await;
    svc.process_due_jobs().await;
    {
        let jobs = svc.jobs.read().await;
        assert!(
            jobs[0].state.running_at_ms.is_some(),
            "explicit wake must not be suppressed by active_hours"
        );
    }

    // Next scheduled firing is gated again once the wake is spent.
    let at_0300 = utc_ms(2026, 1, 15, 3, 0);
    svc.update_job_state("__heartbeat__", |s| {
        s.running_at_ms = None;
        s.next_run_at_ms = Some(at_0300);
    })
    .await;
    svc.process_due_jobs_at(at_0300).await;
    {
        let jobs = svc.jobs.read().await;
        assert!(
            jobs[0].state.running_at_ms.is_none(),
            "spent wake must not let subsequent scheduled runs bypass active_hours"
        );
    }
}

#[tokio::test]
async fn heartbeat_active_hours_live_update_and_non_heartbeat_unaffected() {
    let svc = make_svc_with_active_hours("08:00", "24:00", "UTC");
    let at_0300 = utc_ms(2026, 1, 15, 3, 0);
    add_heartbeat_due_at(&svc, 30 * 60_000, at_0300).await;

    // Add a regular user cron job due at the same excluded time.
    let user_job = svc
        .add(CronJobCreate {
            id: None,
            name: "nightly-report".into(),
            schedule: CronSchedule::Every {
                every_ms: 60_000,
                anchor_ms: None,
            },
            payload: CronPayload::SystemEvent {
                text: "nightly".into(),
            },
            session_target: SessionTarget::Main,
            delete_after_run: false,
            enabled: true,
            system: false,
            sandbox: CronSandboxConfig::default(),
            wake_mode: CronWakeMode::default(),
        })
        .await
        .unwrap();
    svc.update_job_state(&user_job.id, |s| s.next_run_at_ms = Some(at_0300))
        .await;

    // At 03:00 UTC, user job runs while heartbeat is deferred.
    svc.process_due_jobs_at(at_0300).await;
    {
        let jobs = svc.jobs.read().await;
        let hb = jobs.iter().find(|j| j.id == "__heartbeat__").unwrap();
        let u = jobs.iter().find(|j| j.id == user_job.id).unwrap();
        assert!(hb.state.running_at_ms.is_none());
        assert_eq!(u.state.running_at_ms, Some(at_0300));
    }

    // Live-update active_hours to 00:00–24:00; heartbeat now runs at 03:00 UTC.
    svc.set_heartbeat_active_hours(Some(ActiveHoursConfig {
        start: "00:00".into(),
        end: "24:00".into(),
        timezone: "UTC".into(),
    }))
    .await;
    svc.update_job_state("__heartbeat__", |s| s.next_run_at_ms = Some(at_0300))
        .await;
    svc.process_due_jobs_at(at_0300).await;
    {
        let jobs = svc.jobs.read().await;
        let hb = jobs.iter().find(|j| j.id == "__heartbeat__").unwrap();
        assert_eq!(hb.state.running_at_ms, Some(at_0300));
    }
}

#[tokio::test]
async fn heartbeat_update_clears_stale_pending_wake() {
    let svc = make_svc_with_active_hours("08:00", "24:00", "UTC");
    let at_0300 = utc_ms(2026, 1, 15, 3, 0);
    add_heartbeat_due_at(&svc, 30 * 60_000, at_0300).await;

    // Wake raises heartbeat_wake_pending, then update() replaces next_run_at_ms
    // before the timer claims the wake.
    svc.wake(WAKE_REASON_CRON_EVENT).await;
    svc.update("__heartbeat__", CronJobPatch {
        enabled: Some(true),
        ..Default::default()
    })
    .await
    .unwrap();

    // The next scheduled tick outside active_hours must still be gated.
    svc.update_job_state("__heartbeat__", |s| s.next_run_at_ms = Some(at_0300))
        .await;
    svc.process_due_jobs_at(at_0300).await;
    let jobs = svc.jobs.read().await;
    assert!(
        jobs[0].state.running_at_ms.is_none(),
        "stale wake flag survived update() and bypassed active_hours"
    );
}

#[tokio::test]
async fn heartbeat_invalid_active_hours_falls_back_to_default_window() {
    // Bad config-file values like end = "24:00:00" must fall back to the
    // default 08:00-24:00 window instead of silently disabling the gate 24/7.
    let svc = make_svc_with_active_hours("08:00", "24:00:00", "UTC");
    let effective = svc.heartbeat_active_hours.read().await.clone().unwrap();
    assert_eq!(effective.start, "08:00");
    assert_eq!(effective.end, "24:00");
    assert_eq!(effective.timezone, "local");
}

#[tokio::test]
async fn heartbeat_without_configured_active_hours_runs_unrestricted() {
    let svc = CronService::new(
        Arc::new(InMemoryStore::new()),
        noop_system_event(),
        noop_agent_turn(),
    );
    let at_0300 = utc_ms(2026, 1, 15, 3, 0);
    add_heartbeat_due_at(&svc, 30 * 60_000, at_0300).await;

    svc.process_due_jobs_at(at_0300).await;
    let jobs = svc.jobs.read().await;
    assert_eq!(jobs[0].state.running_at_ms, Some(at_0300));
}

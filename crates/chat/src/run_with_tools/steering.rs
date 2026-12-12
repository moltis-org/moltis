use std::{sync::Arc, time::Duration};

use {
    moltis_agents::runner::SteerInbox,
    tokio::{sync::Mutex, task::JoinHandle},
};

use crate::runtime::ChatRuntime;

pub(super) struct AbortTask(pub(super) JoinHandle<()>);

impl Drop for AbortTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) fn start(state: &Arc<dyn ChatRuntime>, session: &str) -> (SteerInbox, AbortTask) {
    let inbox: SteerInbox = Arc::new(Mutex::new(Vec::new()));
    let writer = inbox.clone();
    let state = state.clone();
    let session = session.to_owned();
    let task = tokio::spawn(async move {
        // Drain stale steering before accepting instructions for this run.
        let _ = state.take_steer_text(&session).await;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Some(texts) = state.take_steer_text(&session).await {
                writer.lock().await.extend(texts);
            }
        }
    });
    (inbox, AbortTask(task))
}

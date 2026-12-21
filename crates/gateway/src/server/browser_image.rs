//! Browser container image preparation that keeps the async runtime responsive.

/// Pull the browser container image without occupying an async worker.
///
/// The container CLI call is synchronous and can take minutes on a cold host.
/// Running it on a runtime worker starves everything else on a 1-vCPU machine,
/// including the health endpoint.
pub(super) async fn pull_browser_image(image: String) -> anyhow::Result<()> {
    run_image_pull(move || moltis_browser::container::ensure_image(&image)).await
}

async fn run_image_pull<F, E>(pull: F) -> anyhow::Result<()>
where
    F: FnOnce() -> Result<(), E> + Send + 'static,
    E: Into<anyhow::Error> + Send + 'static,
{
    tokio::task::spawn_blocking(pull).await?.map_err(Into::into)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::run_image_pull;

    const DEADLOCK_GUARD: Duration = Duration::from_secs(10);

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn slow_pull_does_not_block_the_only_worker() {
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();

        let pull = tokio::spawn(run_image_pull(move || {
            let _ = started_tx.send(());
            // The timeout only stops a regression from hanging the test run.
            release_rx
                .recv_timeout(DEADLOCK_GUARD)
                .map_err(|_| std::io::Error::other("pull was never released"))
        }));

        // Both awaits run on the test thread; the spawned task needs the sole
        // worker, which a pull running inline would be occupying.
        started_rx.await.expect("pull should start");
        let other_work = tokio::time::timeout(Duration::from_secs(5), tokio::spawn(async { 42 }))
            .await
            .expect("other async work must progress while the pull is held open")
            .expect("other work should not panic");
        assert_eq!(other_work, 42);
        assert!(!pull.is_finished());

        release_tx.send(()).expect("pull should still be waiting");
        pull.await
            .expect("pull task should not panic")
            .expect("pull should succeed");
    }

    #[tokio::test]
    async fn pull_failure_is_reported() {
        let error = run_image_pull(|| Err(std::io::Error::other("registry unavailable")))
            .await
            .expect_err("pull error should propagate");
        assert_eq!(error.to_string(), "registry unavailable");
    }

    #[tokio::test]
    async fn pull_panic_is_reported_as_an_error() {
        let result = run_image_pull(|| -> Result<(), std::io::Error> { panic!("boom") }).await;
        assert!(result.is_err());
    }
}

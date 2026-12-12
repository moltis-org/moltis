#[cfg(feature = "metrics")]
pub(crate) fn record(operation: &'static str, started: std::time::Instant, success: bool) {
    let outcome = if success {
        "success"
    } else {
        "error"
    };
    moltis_metrics::counter!("moltis_desktop_cloud_operations_total",
        "operation" => operation, "outcome" => outcome)
    .increment(1);
    moltis_metrics::histogram!("moltis_desktop_cloud_operation_seconds",
        "operation" => operation)
    .record(started.elapsed().as_secs_f64());
}

/// Keep credentials, provider IDs, and user data out of diagnostic labels.
macro_rules! measured {
    ($operation:literal, $work:expr) => {{
        #[cfg(feature = "metrics")]
        let started = std::time::Instant::now();
        let result = $work;
        #[cfg(feature = "metrics")]
        crate::observe::record($operation, started, result.is_ok());
        result
    }};
}
pub(crate) use measured;

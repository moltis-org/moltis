//! Next-run computation for all schedule kinds, by `moonkit-schedule`.

use {
    moonkit_schedule::{Trigger, UnixMillis, Zone},
    std::num::NonZeroU64,
};

use crate::{Error, Result, types::CronSchedule};

/// Compute the next run time (epoch millis) for a given schedule.
///
/// Returns `None` if the schedule has no future runs (e.g. a past one-shot).
pub fn compute_next_run(schedule: &CronSchedule, now_ms: u64) -> Result<Option<u64>> {
    let next = Trigger::try_from(schedule)?.next_after(instant(now_ms), None);
    Ok(next.and_then(|at| u64::try_from(at.0).ok()))
}

/// Instants past what `i64` holds, 292 million years away, read as its last.
fn instant(ms: u64) -> UnixMillis {
    UnixMillis(i64::try_from(ms).unwrap_or(i64::MAX))
}

impl TryFrom<&CronSchedule> for Trigger {
    type Error = Error;

    fn try_from(schedule: &CronSchedule) -> Result<Self> {
        Ok(match schedule {
            CronSchedule::At { at_ms } => Self::At {
                at: instant(*at_ms),
            },
            CronSchedule::Every {
                every_ms,
                anchor_ms,
            } => Self::Every {
                every_ms: NonZeroU64::new(*every_ms)
                    .ok_or_else(|| Error::message("every_ms must be > 0"))?,
                anchor: anchor_ms.map(instant),
            },
            CronSchedule::Cron { expr, tz } => Self::Cron {
                expr: expr.parse()?,
                zone: tz.as_deref().map_or(Ok(Zone::UTC), str::parse)?,
            },
        })
    }
}

impl From<moonkit_schedule::Error> for Error {
    fn from(error: moonkit_schedule::Error) -> Self {
        match error {
            moonkit_schedule::Error::Zone(timezone) => Self::unknown_timezone(timezone),
            // Shown to the user or agent who wrote it, with what is wrong in it.
            moonkit_schedule::Error::Cron { expr, source } => Self::External {
                context: format!("invalid cron expression '{expr}'"),
                source,
            },
            error => Self::external("invalid schedule", error),
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        chrono::{DateTime, TimeZone, Utc},
    };

    #[test]
    fn test_at_future() {
        let s = CronSchedule::At { at_ms: 2000 };
        assert_eq!(compute_next_run(&s, 1000).unwrap(), Some(2000));
    }

    #[test]
    fn test_at_past() {
        let s = CronSchedule::At { at_ms: 500 };
        assert_eq!(compute_next_run(&s, 1000).unwrap(), None);
    }

    #[test]
    fn test_every_no_anchor() {
        let s = CronSchedule::Every {
            every_ms: 60_000,
            anchor_ms: None,
        };
        let now = 100_000;
        let next = compute_next_run(&s, now).unwrap().unwrap();
        // Anchor defaults to now, so next = now + 60_000
        assert_eq!(next, now + 60_000);
    }

    #[test]
    fn test_every_with_anchor_past() {
        let s = CronSchedule::Every {
            every_ms: 60_000,
            anchor_ms: Some(10_000),
        };
        let now = 130_000;
        // elapsed = 120_000, intervals = 2, next = 10_000 + 3*60_000 = 190_000
        let next = compute_next_run(&s, now).unwrap().unwrap();
        assert_eq!(next, 190_000);
    }

    #[test]
    fn test_every_with_anchor_future() {
        let s = CronSchedule::Every {
            every_ms: 60_000,
            anchor_ms: Some(200_000),
        };
        let next = compute_next_run(&s, 100_000).unwrap().unwrap();
        assert_eq!(next, 200_000);
    }

    #[test]
    fn test_every_zero_interval() {
        let s = CronSchedule::Every {
            every_ms: 0,
            anchor_ms: None,
        };
        assert!(compute_next_run(&s, 1000).is_err());
    }

    #[test]
    fn test_cron_five_field() {
        let s = CronSchedule::Cron {
            expr: "0 9 * * *".into(),
            tz: None,
        };
        let now_ms = 1_706_745_600_000; // 2024-02-01T00:00:00Z
        let next = compute_next_run(&s, now_ms).unwrap().unwrap();
        assert!(next > now_ms);
        // Should be 9:00 UTC on 2024-02-01
        let dt = DateTime::from_timestamp_millis(next as i64).unwrap();
        assert_eq!(dt.format("%H:%M").to_string(), "09:00");
    }

    #[test]
    fn test_cron_six_field_with_seconds() {
        let schedule = CronSchedule::Cron {
            expr: "30 0 9 * * *".into(),
            tz: None,
        };
        let now_ms = 1_706_745_600_000; // 2024-02-01T00:00:00Z

        let next = compute_next_run(&schedule, now_ms).unwrap().unwrap();
        let dt = DateTime::from_timestamp_millis(next as i64).unwrap();

        assert_eq!(dt.format("%H:%M:%S").to_string(), "09:00:30");
    }

    #[test]
    fn test_cron_seven_field_with_year() {
        let schedule = CronSchedule::Cron {
            expr: "0 0 9 1 2 * 2025".into(),
            tz: None,
        };
        let now_ms = 1_706_745_600_000; // 2024-02-01T00:00:00Z

        let next = compute_next_run(&schedule, now_ms).unwrap().unwrap();
        let dt = DateTime::from_timestamp_millis(next as i64).unwrap();

        assert_eq!(
            dt.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2025-02-01 09:00:00"
        );
    }

    #[test]
    fn test_cron_with_timezone() {
        let s = CronSchedule::Cron {
            expr: "0 9 * * *".into(),
            tz: Some("Europe/Paris".into()),
        };
        let now_ms = 1_706_745_600_000; // 2024-02-01T00:00:00Z
        let next = compute_next_run(&s, now_ms).unwrap().unwrap();
        assert!(next > now_ms);
        // 9:00 Paris = 08:00 UTC in winter (CET = UTC+1)
        let dt = DateTime::from_timestamp_millis(next as i64).unwrap();
        assert_eq!(dt.format("%H:%M").to_string(), "08:00");
    }

    #[test]
    fn test_cron_named_weekdays_with_timezone() {
        let schedule = CronSchedule::Cron {
            expr: "0 17 * * MON-FRI".into(),
            tz: Some("America/Sao_Paulo".into()),
        };
        // Friday 2024-02-02 at 18:00 in São Paulo.
        let now_ms = Utc
            .with_ymd_and_hms(2024, 2, 2, 21, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;

        let next = compute_next_run(&schedule, now_ms).unwrap().unwrap();
        let expected = Utc
            .with_ymd_and_hms(2024, 2, 5, 20, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;
        assert_eq!(next, expected, "next run should be Monday at 17:00 BRT");
    }

    /// Weekday numbers count from 1 for Sunday, unlike Unix cron. Saved jobs
    /// rely on it: changing it would move them to another day.
    #[test]
    fn test_cron_numeric_weekday_counts_from_sunday() {
        let schedule = |expr: &str| CronSchedule::Cron {
            expr: expr.into(),
            tz: None,
        };
        let now_ms = 1_706_745_600_000; // Thursday 2024-02-01T00:00:00Z

        let next = compute_next_run(&schedule("0 9 * * 1"), now_ms);
        let sunday = compute_next_run(&schedule("0 9 * * SUN"), now_ms);
        assert_eq!(next.unwrap(), sunday.unwrap());
        assert!(compute_next_run(&schedule("0 9 * * 0"), now_ms).is_err());
    }

    #[test]
    fn test_errors_say_what_is_wrong() {
        let error = |expr: &str, tz: Option<&str>| {
            let schedule = CronSchedule::Cron {
                expr: expr.into(),
                tz: tz.map(Into::into),
            };
            compute_next_run(&schedule, 1000).unwrap_err().to_string()
        };
        let message = error("not valid", None);
        assert!(
            message.starts_with("invalid cron expression 'not valid': Invalid expression"),
            "{message}"
        );
        assert_eq!(
            error("0 9 * * *", Some("Mars/Olympus")),
            "unknown timezone: Mars/Olympus"
        );
    }

    #[test]
    fn test_cron_invalid_expr() {
        let s = CronSchedule::Cron {
            expr: "not valid".into(),
            tz: None,
        };
        assert!(compute_next_run(&s, 1000).is_err());
    }

    #[test]
    fn test_cron_invalid_tz() {
        let s = CronSchedule::Cron {
            expr: "0 9 * * *".into(),
            tz: Some("Mars/Olympus".into()),
        };
        assert!(compute_next_run(&s, 1000).is_err());
    }
}

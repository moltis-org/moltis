//! Heartbeat logic: token stripping, empty-content detection, active-hours check.

use chrono::{
    DateTime, Days, Local, LocalResult, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Timelike,
    Utc,
};

/// The sentinel token an LLM returns when nothing noteworthy is happening.
pub const HEARTBEAT_OK: &str = "HEARTBEAT_OK";

/// Default heartbeat interval in milliseconds (30 minutes).
pub const DEFAULT_INTERVAL_MS: u64 = 30 * 60 * 1000;

/// Default maximum characters for an acknowledgment reply.
pub const DEFAULT_ACK_MAX_CHARS: usize = 300;

/// Default heartbeat prompt sent to the LLM.
pub const DEFAULT_PROMPT: &str = "\
You are performing a periodic heartbeat check. Review any pending items \
(inbox, calendar, reminders, scheduled tasks) and determine if anything \
needs the user's attention right now.\n\n\
- If nothing requires attention, reply with exactly: HEARTBEAT_OK\n\
- If something needs attention, describe it concisely (under 300 characters).\n\
Do NOT wrap HEARTBEAT_OK in markdown formatting.";

/// Result of stripping the `HEARTBEAT_OK` token from an LLM reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripResult {
    /// Whether the reply should be suppressed (not delivered to the user).
    pub should_skip: bool,
    /// The remaining text after stripping.
    pub text: String,
    /// Whether the token was found and removed.
    pub did_strip: bool,
}

/// How aggressively to strip the heartbeat token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripMode {
    /// Only strip if the entire reply is the token (possibly wrapped in bold).
    Exact,
    /// Strip the token from edges and check what remains.
    Trim,
}

/// Source of the effective heartbeat prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatPromptSource {
    Config,
    HeartbeatMd,
    Default,
}

impl HeartbeatPromptSource {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::HeartbeatMd => "heartbeat_md",
            Self::Default => "default",
        }
    }
}

/// Strip `HEARTBEAT_OK` from `text`, handling common LLM formatting wrappers
/// like `**HEARTBEAT_OK**` and `<b>HEARTBEAT_OK</b>`.
///
/// Returns a [`StripResult`] indicating whether the reply should be suppressed.
pub fn strip_heartbeat_token(text: &str, mode: StripMode, max_ack_chars: usize) -> StripResult {
    let trimmed = text.trim();

    // Unwrap common bold wrappers.
    let unwrapped = unwrap_bold(trimmed);

    if unwrapped == HEARTBEAT_OK {
        return StripResult {
            should_skip: true,
            text: String::new(),
            did_strip: true,
        };
    }

    if mode == StripMode::Exact {
        return StripResult {
            should_skip: false,
            text: trimmed.to_string(),
            did_strip: false,
        };
    }

    // Trim mode: remove the token from edges.
    let mut result = trimmed.to_string();
    let mut did_strip = false;

    let patterns = [
        HEARTBEAT_OK.to_string(),
        format!("**{HEARTBEAT_OK}**"),
        format!("<b>{HEARTBEAT_OK}</b>"),
    ];
    for pattern in &patterns {
        if result.contains(pattern.as_str()) {
            result = result.replace(pattern.as_str(), "");
            did_strip = true;
        }
    }

    let result = result.trim().to_string();
    let should_skip = result.is_empty() || result.len() <= max_ack_chars && result.is_empty();

    StripResult {
        should_skip,
        text: result,
        did_strip,
    }
}

/// Returns `true` if a HEARTBEAT.md file's content is effectively empty
/// (only headers, blank lines, and empty list items).
pub fn is_heartbeat_content_empty(content: &str) -> bool {
    content.lines().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed == "-"
            || trimmed == "*"
            || trimmed == "- "
            || trimmed == "* "
    })
}

/// Check whether the current time falls within the active hours window.
///
/// Handles overnight windows (e.g. `start = "22:00"`, `end = "06:00"`) and
/// `"24:00"` as an end-of-day sentinel (`[start, 24:00)`).
/// If `timezone` is `"local"` or empty, uses the system local time.
#[must_use]
pub fn is_within_active_hours(start: &str, end: &str, timezone: &str) -> bool {
    is_within_active_hours_at(start, end, timezone, &Utc::now())
}

/// Check whether `now` falls within the active hours window in `timezone`.
///
/// Handles overnight windows (e.g. `start = "22:00"`, `end = "06:00"`) and
/// `"24:00"` as an end-of-day sentinel (`[start, 24:00)`). Invalid bounds
/// fail open and return `true`.
#[must_use]
pub fn is_within_active_hours_at(
    start: &str,
    end: &str,
    timezone: &str,
    now: &DateTime<Utc>,
) -> bool {
    let Some(start_minutes) = parse_start_minutes(start) else {
        return true; // invalid config → always active
    };
    let Some(end_minutes) = parse_end_minutes(end) else {
        return true;
    };

    let now_minutes = current_minutes_at(timezone, now);
    is_minute_in_window(now_minutes, start_minutes, end_minutes)
}

/// Milliseconds until the active-hours window next opens.
///
/// Only meaningful when [`is_within_active_hours`] has just returned `false`;
/// it answers "how long until the window next opens". `None` means the window
/// never opens, either because a bound does not parse or because an equal
/// `start` and `end` leaves no minute in the window.
///
/// The result is never zero, so a caller using it as a next-run offset always
/// moves the schedule forward.
#[must_use]
pub fn ms_until_active_hours(start: &str, end: &str, timezone: &str) -> Option<u64> {
    ms_until_active_hours_at(start, end, timezone, &Utc::now())
}

/// Milliseconds from `now` until the active-hours window next opens in `timezone`.
///
/// Returns `None` when a bound does not parse or `start == end` (empty window).
/// The returned duration is always strictly positive (`>= 1`).
#[must_use]
pub fn ms_until_active_hours_at(
    start: &str,
    end: &str,
    timezone: &str,
    now: &DateTime<Utc>,
) -> Option<u64> {
    let start_time = parse_hhmm(start.trim())?;
    let start_minutes = start_time.hour() * 60 + start_time.minute();
    let end_minutes = parse_end_minutes(end)?;
    if start_minutes == end_minutes {
        return None;
    }

    if timezone.is_empty() || timezone == "local" {
        next_occurrence_ms(&Local, start_time, start_minutes, end_minutes, now)
    } else if let Ok(tz) = timezone.parse::<chrono_tz::Tz>() {
        next_occurrence_ms(&tz, start_time, start_minutes, end_minutes, now)
    } else {
        next_occurrence_ms(&Local, start_time, start_minutes, end_minutes, now)
    }
}

/// Build the [`crate::types::CronPayload::AgentTurn`] for the built-in
/// heartbeat job from [`moltis_config::schema::HeartbeatConfig`].
#[must_use]
pub fn build_heartbeat_payload(
    hb: &moltis_config::schema::HeartbeatConfig,
    prompt: String,
) -> crate::types::CronPayload {
    crate::types::CronPayload::AgentTurn {
        message: prompt,
        model: hb.model.clone(),
        agent_id: hb.agent_id.clone(),
        timeout_secs: None,
        tool_controls: hb.tool_controls.clone(),
        deliver: hb.deliver,
        channel: hb.channel.clone(),
        to: hb.to.clone(),
    }
}

/// Resolve the heartbeat prompt with precedence:
///
/// 1. Explicit config prompt (`custom`)
/// 2. `HEARTBEAT.md` content (`heartbeat_md`)
/// 3. Built-in default prompt
pub fn resolve_heartbeat_prompt(
    custom: Option<&str>,
    heartbeat_md: Option<&str>,
) -> (String, HeartbeatPromptSource) {
    if let Some(p) = custom.map(str::trim)
        && !p.is_empty()
    {
        return (p.to_string(), HeartbeatPromptSource::Config);
    }
    if let Some(md) = heartbeat_md.map(str::trim)
        && !md.is_empty()
        && !is_heartbeat_content_empty(md)
    {
        return (md.to_string(), HeartbeatPromptSource::HeartbeatMd);
    }
    (DEFAULT_PROMPT.to_string(), HeartbeatPromptSource::Default)
}

/// Parse a human-friendly interval string like "30m", "1h", "90s" into milliseconds.
/// Returns `None` for unparseable input.
pub fn parse_interval_ms(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }

    let (num_str, multiplier) = if let Some(n) = s.strip_suffix('h') {
        (n, 3_600_000u64)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 60_000u64)
    } else if let Some(n) = s.strip_suffix('s') {
        (n, 1_000u64)
    } else {
        // Assume milliseconds if no suffix.
        (s, 1u64)
    };

    num_str.trim().parse::<u64>().ok().map(|n| n * multiplier)
}

// ── Event enrichment ─────────────────────────────────────────────────────────

/// Prefix prepended to the heartbeat prompt when system events are pending.
pub const EVENTS_PROMPT_PREFIX: &str = "Events occurred since your last check. \
    Review them and relay anything noteworthy to the user.\n\n";

/// Build a heartbeat prompt that incorporates pending system events.
///
/// If `events` is empty, returns `base_prompt` unchanged.
#[must_use]
pub fn build_event_enriched_prompt(
    events: &[crate::system_events::SystemEvent],
    base_prompt: &str,
) -> String {
    if events.is_empty() {
        return base_prompt.to_string();
    }

    let mut buf = String::with_capacity(
        EVENTS_PROMPT_PREFIX.len() + events.len() * 80 + base_prompt.len() + 4,
    );
    buf.push_str(EVENTS_PROMPT_PREFIX);
    for event in events {
        buf.push_str("- ");
        buf.push_str(&event.text);
        buf.push_str(" [");
        buf.push_str(&event.reason);
        buf.push_str("]\n");
    }
    buf.push('\n');
    buf.push_str(base_prompt);
    buf
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn unwrap_bold(s: &str) -> &str {
    // **HEARTBEAT_OK**
    if let Some(inner) = s.strip_prefix("**").and_then(|s| s.strip_suffix("**")) {
        return inner;
    }
    // <b>HEARTBEAT_OK</b>
    if let Some(inner) = s.strip_prefix("<b>").and_then(|s| s.strip_suffix("</b>")) {
        return inner;
    }
    s
}

fn parse_hhmm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s, "%H:%M").ok()
}

fn parse_start_minutes(start: &str) -> Option<u32> {
    parse_hhmm(start.trim()).map(|t| t.hour() * 60 + t.minute())
}

fn parse_end_minutes(end: &str) -> Option<u32> {
    let trimmed = end.trim();
    // "24:00" means end-of-day. chrono's `%H` rejects hour 24, so check the
    // sentinel before calling `parse_hhmm`.
    if trimmed == "24:00" {
        Some(24 * 60)
    } else {
        parse_hhmm(trimmed).map(|t| t.hour() * 60 + t.minute())
    }
}

fn current_minutes_at(timezone: &str, now: &DateTime<Utc>) -> u32 {
    if timezone.is_empty() || timezone == "local" {
        let local = now.with_timezone(&Local);
        local.hour() * 60 + local.minute()
    } else if let Ok(tz) = timezone.parse::<chrono_tz::Tz>() {
        let dt = now.with_timezone(&tz);
        dt.hour() * 60 + dt.minute()
    } else {
        // Fallback to local on invalid tz.
        let local = now.with_timezone(&Local);
        local.hour() * 60 + local.minute()
    }
}

fn is_minute_in_window(now_minutes: u32, start_minutes: u32, end_minutes: u32) -> bool {
    if start_minutes <= end_minutes {
        // Normal window (e.g. 08:00–24:00, 09:00–17:00) or empty window (12:00–12:00).
        now_minutes >= start_minutes && now_minutes < end_minutes
    } else {
        // Overnight window (e.g. 22:00–06:00).
        now_minutes >= start_minutes || now_minutes < end_minutes
    }
}

/// Find the earliest real UTC instant after `now` at which `tz`'s local wall
/// clock reaches or passes `target_naive` across a DST spring-forward gap.
fn find_dst_gap_end<Tz: TimeZone>(
    tz: &Tz,
    target_naive: NaiveDateTime,
    now: &DateTime<Utc>,
    max_days: i64,
) -> Option<DateTime<Utc>> {
    // DST transitions occur on whole-second boundaries, so binary search whole
    // seconds using `TimeDelta` to land on the exact transition instant.
    let base = now.with_nanosecond(0)?;
    let mut lo = 0i64;
    let mut hi = TimeDelta::days(max_days).num_seconds();
    if (base + TimeDelta::seconds(hi))
        .with_timezone(tz)
        .naive_local()
        < target_naive
    {
        return None;
    }
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if (base + TimeDelta::seconds(mid))
            .with_timezone(tz)
            .naive_local()
            >= target_naive
        {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(base + TimeDelta::seconds(hi))
}

/// Exact milliseconds from `now` to the next real instant when the active-hours
/// window opens in `tz`, handling DST fall-back ambiguities and spring-forward
/// gaps without manual epoch math.
fn next_occurrence_ms<Tz: TimeZone>(
    tz: &Tz,
    start_time: NaiveTime,
    start_minutes: u32,
    end_minutes: u32,
    now: &DateTime<Utc>,
) -> Option<u64> {
    let local_now = now.with_timezone(tz);
    let local_now_naive = local_now.naive_local();
    let today = local_now.date_naive();

    for offset_days in 0..=2u64 {
        let date = today.checked_add_days(Days::new(offset_days))?;
        let naive = date.and_time(start_time);
        let candidate = match tz.from_local_datetime(&naive) {
            LocalResult::Single(dt) => {
                let utc = dt.with_timezone(&Utc);
                (utc > *now).then_some(utc)
            },
            LocalResult::Ambiguous(earliest, latest) => {
                let earliest_utc = earliest.with_timezone(&Utc);
                let latest_utc = latest.with_timezone(&Utc);
                if earliest_utc > *now {
                    Some(earliest_utc)
                } else if latest_utc > *now {
                    Some(latest_utc)
                } else {
                    None
                }
            },
            LocalResult::None => {
                // `start_time` fell inside a spring-forward gap on `date`.
                // Whenever that gap is still ahead of `now` (today or tomorrow),
                // locate the exact first real instant after the gap; use it if
                // it still lands inside `[start, end)`, otherwise the entire
                // window was skipped on `date` and we advance to the next day.
                if naive > local_now_naive {
                    find_dst_gap_end(tz, naive, now, offset_days as i64 + 2).filter(|utc| {
                        let local = utc.with_timezone(tz);
                        let minute = local.hour() * 60 + local.minute();
                        is_minute_in_window(minute, start_minutes, end_minutes)
                    })
                } else {
                    None
                }
            },
        };
        if let Some(target_utc) = candidate {
            let diff = target_utc - *now;
            if let Some(nanos) = diff.num_nanoseconds()
                && nanos > 0
            {
                return Some((nanos as u64).div_ceil(1_000_000));
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── strip_heartbeat_token ────────────────────────────────────────────

    #[test]
    fn strip_exact_heartbeat_ok() {
        let r = strip_heartbeat_token("HEARTBEAT_OK", StripMode::Exact, 300);
        assert!(r.should_skip);
        assert!(r.did_strip);
        assert!(r.text.is_empty());
    }

    #[test]
    fn strip_bold_wrapped() {
        let r = strip_heartbeat_token("**HEARTBEAT_OK**", StripMode::Exact, 300);
        assert!(r.should_skip);
        assert!(r.did_strip);
    }

    #[test]
    fn strip_html_bold_wrapped() {
        let r = strip_heartbeat_token("<b>HEARTBEAT_OK</b>", StripMode::Exact, 300);
        assert!(r.should_skip);
        assert!(r.did_strip);
    }

    #[test]
    fn strip_with_whitespace() {
        let r = strip_heartbeat_token("  HEARTBEAT_OK  \n", StripMode::Exact, 300);
        assert!(r.should_skip);
        assert!(r.did_strip);
    }

    #[test]
    fn strip_exact_with_extra_text() {
        let r = strip_heartbeat_token("HEARTBEAT_OK but also check email", StripMode::Exact, 300);
        assert!(!r.should_skip);
        assert!(!r.did_strip);
    }

    #[test]
    fn strip_trim_removes_token() {
        let r = strip_heartbeat_token(
            "HEARTBEAT_OK\nYou have a meeting at 3pm",
            StripMode::Trim,
            300,
        );
        assert!(!r.should_skip);
        assert!(r.did_strip);
        assert!(r.text.contains("meeting"));
        assert!(!r.text.contains("HEARTBEAT_OK"));
    }

    #[test]
    fn strip_trim_only_token() {
        let r = strip_heartbeat_token("**HEARTBEAT_OK**\n", StripMode::Trim, 300);
        assert!(r.should_skip);
        assert!(r.did_strip);
    }

    // ── is_heartbeat_content_empty ───────────────────────────────────────

    #[test]
    fn empty_content() {
        assert!(is_heartbeat_content_empty(""));
        assert!(is_heartbeat_content_empty("  \n\n  "));
    }

    #[test]
    fn headers_only() {
        assert!(is_heartbeat_content_empty("# Heartbeat\n## Inbox\n- \n"));
    }

    #[test]
    fn has_content() {
        assert!(!is_heartbeat_content_empty(
            "# Heartbeat\n- Check email from Bob"
        ));
    }

    // ── is_within_active_hours ───────────────────────────────────────────

    #[test]
    fn invalid_time_always_active() {
        assert!(is_within_active_hours("invalid", "24:00", "local"));
        assert!(is_within_active_hours("08:00", "not-a-time", "UTC"));
        assert!(is_within_active_hours("24:00", "17:00", "UTC"));
    }

    #[test]
    fn default_window_end_2400_enforces_start_bound() {
        let at = |h, m| Utc.with_ymd_and_hms(2026, 1, 15, h, m, 0).unwrap();

        // Outside [08:00, 24:00)
        assert!(!is_within_active_hours_at(
            "08:00",
            "24:00",
            "UTC",
            &at(0, 0)
        ));
        assert!(!is_within_active_hours_at(
            "08:00",
            "24:00",
            "UTC",
            &at(3, 30)
        ));
        assert!(!is_within_active_hours_at(
            "08:00",
            "24:00",
            "UTC",
            &at(7, 59)
        ));

        // Inside [08:00, 24:00)
        assert!(is_within_active_hours_at(
            "08:00",
            "24:00",
            "UTC",
            &at(8, 0)
        ));
        assert!(is_within_active_hours_at(
            "08:00",
            "24:00",
            "UTC",
            &at(12, 0)
        ));
        assert!(is_within_active_hours_at(
            "08:00",
            "24:00",
            "UTC",
            &at(23, 59)
        ));
    }

    #[test]
    fn default_window_end_2400_across_timezones() {
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let zones = [
            "Etc/GMT+12", // 00:00 (outside)
            "Etc/GMT+8",  // 04:00 (outside)
            "Etc/GMT+4",  // 08:00 (inside)
            "UTC",        // 12:00 (inside)
            "Etc/GMT-4",  // 16:00 (inside)
            "Etc/GMT-8",  // 20:00 (inside)
        ];
        let outside: Vec<&str> = zones
            .iter()
            .copied()
            .filter(|tz| !is_within_active_hours_at("08:00", "24:00", tz, &now))
            .collect();
        assert_eq!(outside, vec!["Etc/GMT+12", "Etc/GMT+8"]);
    }

    #[test]
    fn full_day_window_0000_to_2400_is_always_active() {
        for (h, m) in [(0, 0), (7, 59), (12, 0), (23, 59)] {
            let now = Utc.with_ymd_and_hms(2026, 6, 1, h, m, 0).unwrap();
            assert!(is_within_active_hours_at("00:00", "24:00", "UTC", &now));
            assert!(is_within_active_hours_at(
                "00:00",
                "24:00",
                "Europe/Berlin",
                &now
            ));
        }
    }

    #[test]
    fn empty_window_is_never_active() {
        for (h, m) in [(0, 0), (11, 59), (12, 0), (12, 1), (23, 59)] {
            let now = Utc.with_ymd_and_hms(2026, 1, 15, h, m, 0).unwrap();
            assert!(!is_within_active_hours_at("12:00", "12:00", "UTC", &now));
            assert!(!is_within_active_hours_at("00:00", "00:00", "UTC", &now));
        }
    }

    #[test]
    fn active_hours_normal_window_and_iana_timezone() {
        // Europe/Berlin in January is CET (UTC+1).
        let berlin_0659 = Utc.with_ymd_and_hms(2026, 1, 15, 5, 59, 0).unwrap();
        let berlin_0700 = Utc.with_ymd_and_hms(2026, 1, 15, 6, 0, 0).unwrap();
        let berlin_2259 = Utc.with_ymd_and_hms(2026, 1, 15, 21, 59, 0).unwrap();
        let berlin_2300 = Utc.with_ymd_and_hms(2026, 1, 15, 22, 0, 0).unwrap();

        assert!(!is_within_active_hours_at(
            "07:00",
            "23:00",
            "Europe/Berlin",
            &berlin_0659
        ));
        assert!(is_within_active_hours_at(
            "07:00",
            "23:00",
            "Europe/Berlin",
            &berlin_0700
        ));
        assert!(is_within_active_hours_at(
            "07:00",
            "23:00",
            "Europe/Berlin",
            &berlin_2259
        ));
        assert!(!is_within_active_hours_at(
            "07:00",
            "23:00",
            "Europe/Berlin",
            &berlin_2300
        ));

        // Europe/Berlin in July is CEST (UTC+2).
        let berlin_summer_2300 = Utc.with_ymd_and_hms(2026, 7, 15, 21, 0, 0).unwrap();
        let berlin_summer_2259 = Utc.with_ymd_and_hms(2026, 7, 15, 20, 59, 0).unwrap();
        assert!(is_within_active_hours_at(
            "07:00",
            "23:00",
            "Europe/Berlin",
            &berlin_summer_2259
        ));
        assert!(!is_within_active_hours_at(
            "07:00",
            "23:00",
            "Europe/Berlin",
            &berlin_summer_2300
        ));
    }

    #[test]
    fn active_hours_overnight_window() {
        let at = |h, m| Utc.with_ymd_and_hms(2026, 1, 15, h, m, 0).unwrap();

        // Overnight window: 22:00–06:00
        assert!(!is_within_active_hours_at(
            "22:00",
            "06:00",
            "UTC",
            &at(21, 59)
        ));
        assert!(is_within_active_hours_at(
            "22:00",
            "06:00",
            "UTC",
            &at(22, 0)
        ));
        assert!(is_within_active_hours_at(
            "22:00",
            "06:00",
            "UTC",
            &at(23, 59)
        ));
        assert!(is_within_active_hours_at(
            "22:00",
            "06:00",
            "UTC",
            &at(0, 0)
        ));
        assert!(is_within_active_hours_at(
            "22:00",
            "06:00",
            "UTC",
            &at(5, 59)
        ));
        assert!(!is_within_active_hours_at(
            "22:00",
            "06:00",
            "UTC",
            &at(6, 0)
        ));
        assert!(!is_within_active_hours_at(
            "22:00",
            "06:00",
            "UTC",
            &at(12, 0)
        ));

        // Overnight ending at 00:00 (equivalent to 22:00–24:00)
        assert!(!is_within_active_hours_at(
            "22:00",
            "00:00",
            "UTC",
            &at(21, 59)
        ));
        assert!(is_within_active_hours_at(
            "22:00",
            "00:00",
            "UTC",
            &at(22, 0)
        ));
        assert!(!is_within_active_hours_at(
            "22:00",
            "00:00",
            "UTC",
            &at(0, 0)
        ));
    }

    // ── ms_until_active_hours ────────────────────────────────────────────

    #[test]
    fn ms_until_active_hours_handles_end_2400_and_wraps_midnight() {
        // 02:00 → 08:00 with end = "24:00" is 6 hours.
        let now = Utc.with_ymd_and_hms(2026, 1, 15, 2, 0, 0).unwrap();
        assert_eq!(
            ms_until_active_hours_at("08:00", "24:00", "UTC", &now),
            Some(6 * 3_600_000)
        );

        // 23:30 → 07:00 wraps past midnight (7.5 hours).
        let late = Utc.with_ymd_and_hms(2026, 1, 15, 23, 30, 0).unwrap();
        assert_eq!(
            ms_until_active_hours_at("07:00", "23:00", "UTC", &late),
            Some(7 * 3_600_000 + 30 * 60_000)
        );

        // Overnight window 22:00–06:00 at 14:00 → 8 hours until 22:00.
        let midday = Utc.with_ymd_and_hms(2026, 1, 15, 14, 0, 0).unwrap();
        assert_eq!(
            ms_until_active_hours_at("22:00", "06:00", "UTC", &midday),
            Some(8 * 3_600_000)
        );
    }

    #[test]
    fn ms_until_active_hours_handles_sub_ms_and_never_returns_zero() {
        // 0.5ms before 08:00 rounds up to 1ms rather than truncating to 0.
        let almost_open = Utc.with_ymd_and_hms(2026, 1, 15, 7, 59, 59).unwrap()
            + chrono::Duration::nanoseconds(999_500_000);
        assert_eq!(
            ms_until_active_hours_at("08:00", "24:00", "UTC", &almost_open),
            Some(1)
        );

        // Exactly at 08:00 never returns 0 (advances to next day).
        let exact = Utc.with_ymd_and_hms(2026, 1, 15, 8, 0, 0).unwrap();
        assert_eq!(
            ms_until_active_hours_at("08:00", "24:00", "UTC", &exact),
            Some(24 * 3_600_000)
        );
    }

    #[test]
    fn ms_until_active_hours_handles_dst_transitions() {
        // Europe/Berlin spring forward on 2026-03-29 (02:00 CET -> 03:00 CEST).
        // At 01:30 CET (00:30 UTC), 08:00 CEST (06:00 UTC) is 5.5 hours away, not 6.5.
        let before_spring = Utc.with_ymd_and_hms(2026, 3, 29, 0, 30, 0).unwrap();
        assert_eq!(
            ms_until_active_hours_at("08:00", "24:00", "Europe/Berlin", &before_spring),
            Some(5 * 3_600_000 + 30 * 60_000)
        );

        // If start = 02:30 falls inside the nonexistent spring-forward gap on 2026-03-29
        // for window 02:30–03:15, the first real instant inside the window is 03:00 CEST
        // (01:00 UTC), 30 minutes after 01:30 CET (00:30 UTC).
        let Some(gap_ms) =
            ms_until_active_hours_at("02:30", "03:15", "Europe/Berlin", &before_spring)
        else {
            panic!("expected opening at 03:00 CEST across spring-forward gap");
        };
        assert_eq!(gap_ms, 30 * 60_000);
        let after_gap = before_spring + TimeDelta::milliseconds(gap_ms as i64);
        assert!(is_within_active_hours_at(
            "02:30",
            "03:15",
            "Europe/Berlin",
            &after_gap
        ));

        // The night before spring-forward (2026-03-28 23:30 CET = 22:30 UTC),
        // tomorrow's 02:30–03:15 window still opens at 2026-03-29 03:00 CEST
        // (01:00 UTC = 2.5h away) rather than skipping to 2026-03-30.
        let night_before_spring = Utc.with_ymd_and_hms(2026, 3, 28, 22, 30, 0).unwrap();
        assert_eq!(
            ms_until_active_hours_at("02:30", "03:15", "Europe/Berlin", &night_before_spring),
            Some(2 * 3_600_000 + 30 * 60_000)
        );

        // If the entire window (02:30–02:50) is swallowed by the spring-forward gap,
        // defer to tomorrow's opening at 2026-03-30 02:30 CEST (00:30 UTC = 24h away).
        assert_eq!(
            ms_until_active_hours_at("02:30", "02:50", "Europe/Berlin", &before_spring),
            Some(24 * 3_600_000)
        );

        // Europe/Berlin fall back on 2026-10-25 (03:00 CEST -> 02:00 CET).
        // At 01:30 CEST (23:30 UTC on Oct 24), 08:00 CET (07:00 UTC) is 7.5 hours away.
        let before_fall = Utc.with_ymd_and_hms(2026, 10, 24, 23, 30, 0).unwrap();
        assert_eq!(
            ms_until_active_hours_at("08:00", "24:00", "Europe/Berlin", &before_fall),
            Some(7 * 3_600_000 + 30 * 60_000)
        );
    }

    #[test]
    fn ms_until_active_hours_returns_none_for_empty_or_invalid_windows() {
        let now = Utc.with_ymd_and_hms(2026, 1, 15, 10, 0, 0).unwrap();
        assert!(ms_until_active_hours_at("12:00", "12:00", "UTC", &now).is_none());
        assert!(ms_until_active_hours_at("08:00", "not-a-time", "UTC", &now).is_none());
        assert!(ms_until_active_hours_at("24:00", "17:00", "UTC", &now).is_none());
    }

    // ── build_heartbeat_payload ──────────────────────────────────────────

    #[test]
    fn build_heartbeat_payload_propagates_tool_controls_and_fields() {
        let controls = moltis_config::schema::AgentToolControls {
            active_tools: Some(vec!["check_notifications".into(), "send_message".into()]),
            tool_choice: Some(moltis_config::schema::ToolChoice::Tool {
                name: "check_notifications".into(),
            }),
            session_key: None,
        };
        let hb = moltis_config::schema::HeartbeatConfig {
            model: Some("openai/gpt-5".into()),
            agent_id: Some("ops".into()),
            deliver: true,
            channel: Some("telegram-main".into()),
            to: Some("12345".into()),
            tool_controls: controls.clone(),
            ..Default::default()
        };

        let payload = build_heartbeat_payload(&hb, "Check alerts".into());
        match payload {
            crate::types::CronPayload::AgentTurn {
                message,
                model,
                agent_id,
                timeout_secs,
                tool_controls,
                deliver,
                channel,
                to,
            } => {
                assert_eq!(message, "Check alerts");
                assert_eq!(model.as_deref(), Some("openai/gpt-5"));
                assert_eq!(agent_id.as_deref(), Some("ops"));
                assert_eq!(timeout_secs, None);
                assert_eq!(tool_controls, controls);
                assert!(deliver);
                assert_eq!(channel.as_deref(), Some("telegram-main"));
                assert_eq!(to.as_deref(), Some("12345"));
            },
            other => panic!("expected AgentTurn, got {other:?}"),
        }
    }

    // ── resolve_heartbeat_prompt ─────────────────────────────────────────

    #[test]
    fn default_prompt_when_none() {
        let (p, source) = resolve_heartbeat_prompt(None, None);
        assert_eq!(p, DEFAULT_PROMPT);
        assert_eq!(source, HeartbeatPromptSource::Default);
    }

    #[test]
    fn default_prompt_when_empty() {
        let (p, source) = resolve_heartbeat_prompt(Some("  "), None);
        assert_eq!(p, DEFAULT_PROMPT);
        assert_eq!(source, HeartbeatPromptSource::Default);
    }

    #[test]
    fn custom_prompt() {
        let (p, source) = resolve_heartbeat_prompt(Some("Check my inbox"), None);
        assert_eq!(p, "Check my inbox");
        assert_eq!(source, HeartbeatPromptSource::Config);
    }

    #[test]
    fn heartbeat_md_used_when_config_missing() {
        let (p, source) = resolve_heartbeat_prompt(None, Some("# Heartbeat\n- Check inbox"));
        assert_eq!(p, "# Heartbeat\n- Check inbox");
        assert_eq!(source, HeartbeatPromptSource::HeartbeatMd);
    }

    #[test]
    fn config_overrides_heartbeat_md() {
        let (p, source) =
            resolve_heartbeat_prompt(Some("Use config prompt"), Some("# Heartbeat\n- Check"));
        assert_eq!(p, "Use config prompt");
        assert_eq!(source, HeartbeatPromptSource::Config);
    }

    #[test]
    fn prompt_source_as_str_values() {
        assert_eq!(HeartbeatPromptSource::Config.as_str(), "config");
        assert_eq!(HeartbeatPromptSource::HeartbeatMd.as_str(), "heartbeat_md");
        assert_eq!(HeartbeatPromptSource::Default.as_str(), "default");
    }

    // ── parse_interval_ms ────────────────────────────────────────────────

    #[test]
    fn parse_minutes() {
        assert_eq!(parse_interval_ms("30m"), Some(1_800_000));
    }

    #[test]
    fn parse_hours() {
        assert_eq!(parse_interval_ms("1h"), Some(3_600_000));
    }

    #[test]
    fn parse_seconds() {
        assert_eq!(parse_interval_ms("90s"), Some(90_000));
    }

    #[test]
    fn parse_raw_ms() {
        assert_eq!(parse_interval_ms("5000"), Some(5000));
    }

    #[test]
    fn parse_empty() {
        assert_eq!(parse_interval_ms(""), None);
    }

    #[test]
    fn parse_invalid() {
        assert_eq!(parse_interval_ms("abc"), None);
    }

    // ── build_event_enriched_prompt ──────────────────────────────────────

    #[test]
    fn enriched_prompt_with_no_events() {
        let prompt = build_event_enriched_prompt(&[], "base prompt");
        assert_eq!(prompt, "base prompt");
    }

    #[test]
    fn enriched_prompt_with_events() {
        let events = vec![
            crate::system_events::SystemEvent {
                text: "Command `ls` exited 0".into(),
                reason: crate::service::WAKE_REASON_EXEC_EVENT.into(),
                enqueued_at_ms: 1000,
            },
            crate::system_events::SystemEvent {
                text: "Cron job fired".into(),
                reason: "cron:abc".into(),
                enqueued_at_ms: 2000,
            },
        ];
        let prompt = build_event_enriched_prompt(&events, "check inbox");
        assert!(prompt.starts_with(EVENTS_PROMPT_PREFIX));
        assert!(prompt.contains(&format!(
            "Command `ls` exited 0 [{}]",
            crate::service::WAKE_REASON_EXEC_EVENT
        )));
        assert!(prompt.contains("Cron job fired [cron:abc]"));
        assert!(prompt.ends_with("check inbox"));
    }
}

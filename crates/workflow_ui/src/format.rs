//! Times, durations and prices as text.

use bridge::workflow::{MergeRequestState, PreparationState, RunState};
use chrono::{DateTime, Local, Utc};

/// The time in `text`, which the protocol has in ISO 8601.
pub(crate) fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    match DateTime::parse_from_rfc3339(text) {
        Ok(time) => Some(time.with_timezone(&Utc)),
        Err(err) => {
            tracing::warn!("workflows: `{text}` is not a time: {err}");
            None
        }
    }
}

/// When it was, in the time zone of the computer: `1 Jul 09:00`.
pub(crate) fn moment(text: &str) -> String {
    match parse_time(text) {
        Some(time) => time
            .with_timezone(&Local)
            .format("%-d %b %H:%M")
            .to_string(),
        None => text.to_string(),
    }
}

/// How long it took from `start` to `end`, or takes until `now`.
pub(crate) fn duration(
    start: &str,
    end: Option<&str>,
    now: DateTime<Utc>,
) -> String {
    let Some(start) = parse_time(start) else {
        return String::new();
    };
    let end = end.and_then(parse_time).unwrap_or(now);
    // The clocks of the bridge and of Aigent can differ.
    let seconds = (end - start).num_seconds().max(0);
    let (hours, minutes, seconds) =
        (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

pub(crate) fn cost(usd: f64) -> String {
    format!("${usd:.2}")
}

pub(crate) fn run_state(state: RunState) -> &'static str {
    match state {
        RunState::Waiting => "waiting",
        RunState::Running => "running",
        RunState::Done => "done",
        RunState::Failed => "failed",
        RunState::Cancelled => "cancelled",
        RunState::Interrupted => "interrupted",
    }
}

pub(crate) fn merge_request(state: MergeRequestState) -> &'static str {
    match state {
        MergeRequestState::Open => "MR open",
        MergeRequestState::Draft => "MR draft",
        MergeRequestState::Merged => "MR merged",
        MergeRequestState::Closed => "MR closed",
    }
}

pub(crate) fn preparation(state: PreparationState) -> &'static str {
    match state {
        PreparationState::None => "not prepared",
        PreparationState::Running => "preparing",
        PreparationState::Ready => "prepared",
        PreparationState::Failed => "preparation failed",
    }
}

/// `count` with its noun: `1 draft`, `2 drafts`.
pub(crate) fn drafts(count: u32) -> String {
    format!("{count} {}", if count == 1 { "draft" } else { "drafts" })
}

#[cfg(test)]
mod tests {
    use super::{drafts, duration, parse_time};

    #[test]
    fn a_duration_has_the_two_largest_units() {
        let start = "2026-07-01T09:00:00.000Z";
        let now = parse_time("2026-07-01T11:03:09.000Z").unwrap();
        assert_eq!(duration(start, None, now), "2h 03m");
        let until = |end| duration(start, Some(end), now);
        assert_eq!(until("2026-07-01T09:01:05.900Z"), "1m 05s");
        assert_eq!(until("2026-07-01T09:00:07.000Z"), "7s");
        assert_eq!(until("2026-07-01T08:59:00.000Z"), "0s", "a clock ahead");
    }

    #[test]
    fn one_draft_is_not_many() {
        assert_eq!(drafts(1), "1 draft");
        assert_eq!(drafts(0), "0 drafts");
    }
}

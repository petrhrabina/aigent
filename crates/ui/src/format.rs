//! Numbers and times common to all pages.

use std::time::{Duration, SystemTime};

/// How long it took, such as `1.7s` or `2m 6s`.
#[must_use]
pub fn seconds(duration: Duration) -> String {
    let seconds = duration.as_secs_f64();
    if seconds < 60.0 {
        format!("{seconds:.1}s")
    } else {
        format!("{}m {}s", duration.as_secs() / 60, duration.as_secs() % 60)
    }
}

/// How long ago it was, such as `5 min ago`. A time in the future is "just now".
#[must_use]
pub fn ago(time: SystemTime) -> String {
    let minutes = time.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "just now".to_string(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    }
}

/// A price, such as `$0.25`.
#[must_use]
pub fn dollars(cost: f64) -> String {
    // The sum of nothing is -0.0 in Rust, adding zero removes the sign.
    format!("${:.2}", cost + 0.0)
}

/// A count in at most a few characters, such as `999`, `7.1k`, `103k` or `1.3M`.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "it is shown with two digits")]
pub fn short_number(number: u64) -> String {
    match number {
        0..1_000 => number.to_string(),
        1_000..10_000 => format!("{:.1}k", number as f64 / 1_024.0),
        10_000..1_000_000 => format!("{}k", number / 1_000),
        _ => format!("{:.1}M", number as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn numbers_stay_short() {
        assert_eq!(super::short_number(999), "999");
        assert_eq!(super::short_number(7_100), "7.1k");
        assert_eq!(super::short_number(103_400), "103k");
        assert_eq!(super::short_number(1_300_000), "1.3M");
        assert_eq!(super::dollars(-0.0), "$0.00");
        assert_eq!(super::seconds(Duration::from_millis(1_700)), "1.7s");
        assert_eq!(super::seconds(Duration::from_secs(126)), "2m 6s");
    }
}

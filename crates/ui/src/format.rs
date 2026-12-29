//! Numbers, times and colours common to all pages.

use std::time::{Duration, SystemTime};

use domain::{Agent, GitStatus, Role, Tokens, Tool, Verdict};
use gpui_kit::component::ActiveTheme;
use gpui_kit::{App, Hsla};

pub fn seconds(duration: Duration) -> String {
    let seconds = duration.as_secs_f64();
    if seconds < 60.0 {
        format!("{seconds:.1}s")
    } else {
        format!("{}m {}s", duration.as_secs() / 60, duration.as_secs() % 60)
    }
}

/// How long ago it was, such as `5 min ago`. A time in the future is "just now".
pub fn ago(time: SystemTime) -> String {
    let minutes = time.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "just now".to_string(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    }
}

pub fn dollars(cost: f64) -> String {
    // The sum of nothing is -0.0 in Rust, adding zero removes the sign.
    format!("${:.2}", cost + 0.0)
}

/// The input, the output and the tokens of the cache, such as `31k / 12k / 103k`.
pub fn tokens(tokens: Tokens) -> String {
    [tokens.input, tokens.output, tokens.cached]
        .map(short_number)
        .join(" / ")
}

pub fn short_number(number: u64) -> String {
    match number {
        0..1_000 => number.to_string(),
        1_000..10_000 => format!("{:.1}k", number as f64 / 1e3),
        10_000..1_000_000 => format!("{}k", number / 1_000),
        _ => format!("{:.1}M", number as f64 / 1e6),
    }
}

/// The verdict of a duel in short, such as `✓3 ✗1`.
pub fn verdict(verdict: Verdict) -> String {
    [
        ("+", verdict.proposed),
        ("✓", verdict.agreed),
        ("✗", verdict.objected),
        ("↺", verdict.accepted),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(sign, count)| format!("{sign}{count}"))
    .collect::<Vec<_>>()
    .join(" ")
}

pub fn agent_color(agents: &[Agent], ix: usize, cx: &App) -> Hsla {
    let theme = cx.theme();
    match agents[ix].role {
        Role::Architect => theme.magenta,
        Role::Challenger => theme.yellow,
        Role::Writer => theme.red,
        // There are often more of them at once, each has a colour of its own.
        Role::Analyst | Role::Other => [theme.blue, theme.cyan, theme.green][ix % 3],
    }
}

pub fn tool_color(tool: Tool, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tool {
        Tool::Read => theme.foreground,
        Tool::Grep => theme.muted_foreground,
        Tool::Bash => theme.red,
        Tool::StructuredOutput => theme.green,
        Tool::Other => theme.blue,
    }
}

/// The branch of a folder, or that it has none.
pub fn branch_name(git: &GitStatus) -> String {
    let branch = git.branch.clone();
    branch.unwrap_or_else(|| "No repository".to_string())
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

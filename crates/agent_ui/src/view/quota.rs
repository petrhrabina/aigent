//! How much of the account is used: a ring with its weekly limit, or what the thread has cost
//! when the account has no limits.

use std::f64::consts::{FRAC_PI_2, TAU};

use bridge::agent::UsageWindow;
use chrono::{DateTime, Local, TimeZone, Utc};
use floem::{
    IntoView, ParentView, Renderer,
    accesskit::Role,
    kurbo::{Arc, Point, Stroke},
    peniko::Color,
    prelude::Timer,
    reactive::{Effect, SignalGet, SignalWith},
    views::{Canvas, Decorators, Label, Stack, Tooltip},
};

use super::{context::Cx, parts::tip};
use crate::{panel::AgentPanelData, setup::QUOTA_REFRESH, theme::AgentTheme};

const SIZE: f64 = 16.0;
const STROKE: f64 = 2.5;

/// The window the ring shows: the weekly limit, else what may be spent in a month.
fn main_window(windows: &[UsageWindow]) -> Option<&UsageWindow> {
    let of = |kind: &str| windows.iter().find(|window| window.kind == kind);
    of("seven_day")
        .or_else(|| of("monthly_cap"))
        .or_else(|| windows.first())
}

/// `seven_day_opus` as `Weekly limit (opus)`.
fn name(kind: &str) -> String {
    let known = [
        ("five_hour", "5-hour limit"),
        ("seven_day", "Weekly limit"),
        ("monthly_cap", "Monthly spend limit"),
    ];
    for (start, name) in known {
        match kind.strip_prefix(start) {
            Some("") => return name.to_string(),
            Some(rest) if rest.starts_with('_') => {
                return format!("{name} ({})", rest[1..].replace('_', " "));
            }
            _ => {}
        }
    }
    kind.replace('_', " ")
}

/// How long until `reset`, such as `18h31m` or `3d4h`.
fn countdown(reset: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let left = reset.signed_duration_since(now);
    let (days, hours) = (left.num_days(), left.num_hours() % 24);
    let minutes = left.num_minutes() % 60;
    match (days, hours, minutes) {
        (1.., _, _) => format!("{days}d{hours}h"),
        (_, 1.., _) => format!("{hours}h{minutes}m"),
        (_, _, 1..) => format!("{minutes}m"),
        _ => "a moment".to_string(),
    }
}

/// What is said about a window in one line, such as `Weekly limit: 72%, resets in 18h31m`.
fn line<Tz: TimeZone>(window: &UsageWindow, now: DateTime<Utc>, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let mut line = format!("{}: {:.0}%", name(&window.kind), window.used_percent);
    if let (Some(used), Some(limit)) = (window.used, window.limit) {
        let currency = window.currency.as_deref().unwrap_or_default();
        let spent = format!(", {used:.2} / {limit} {currency}");
        line.push_str(spent.trim_end());
    }
    let reset = window.resets_at.as_deref();
    let reset = reset.and_then(|reset| DateTime::parse_from_rfc3339(reset).ok());
    if let Some(reset) = reset.map(|reset| reset.to_utc()) {
        let at = reset.with_timezone(zone).format("%a %-d. %-m. %H:%M");
        line.push_str(&format!(", resets in {} ({at})", countdown(reset, now)));
    }
    line
}

/// What the thread has cost. Less than a cent has four places.
fn spend(amount: f64, currency: &str) -> String {
    let places = if amount < 0.01 { 4 } else { 2 };
    match currency {
        "USD" => format!("${amount:.places$}"),
        _ => format!("{amount:.places$} {currency}"),
    }
}

/// Green through yellow to red.
fn color(percent: f64, theme: &AgentTheme) -> Color {
    let part = (percent / 100.0).clamp(0.0, 1.0) as f32;
    if part < 0.5 {
        mixed(theme.success, theme.warning, part * 2.0)
    } else {
        mixed(theme.warning, theme.error, part * 2.0 - 1.0)
    }
}

fn mixed(from: Color, to: Color, part: f32) -> Color {
    let (from, to) = (from.components, to.components);
    Color::new(std::array::from_fn(|at| {
        from[at] + (to[at] - from[at]) * part
    }))
}

/// Asks for the numbers from time to time as long as the panel is there.
fn keep_fresh(data: AgentPanelData) {
    Timer::after(QUOTA_REFRESH, move || {
        if data.refresh_shown_quota() {
            keep_fresh(data);
        }
    });
}

pub(crate) fn quota(cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let data = cx.data.clone();
    keep_fresh(data.clone());
    let main = {
        let data = data.clone();
        move || main_window(&data.quota()?).cloned()
    };

    let circle = {
        let theme = theme.clone();
        let main = main.clone();
        Canvas::new(move |cx, size| {
            let Some(window) = main() else {
                return;
            };
            let theme = theme();
            let center = Point::new(size.width / 2.0, size.height / 2.0);
            let radius = (SIZE - STROKE) / 2.0;
            let arc = |sweep: f64| {
                Arc::new(center, (radius, radius), -FRAC_PI_2, sweep, 0.0)
            };
            let stroke = Stroke::new(STROKE);
            cx.stroke(&arc(TAU), theme.border, &stroke);
            let part = (window.used_percent / 100.0).clamp(0.0, 1.0);
            if part > 0.0 {
                let color = color(window.used_percent, &theme);
                cx.stroke(&arc(TAU * part), color, &stroke);
            }
        })
        .style(|s| s.size(SIZE, SIZE))
    };
    let told = main.clone();
    let ring = Stack::new().children(circle).semantics(move |node| {
        node.set_role(Role::ProgressIndicator);
        if let Some(window) = told() {
            node.set_label(line(&window, Utc::now(), &Local));
            node.set_numeric_value(window.used_percent);
        }
    });
    let ring = {
        let theme = theme.clone();
        let data = data.clone();
        Tooltip::new(ring, move || {
            let windows = Effect::untrack(|| data.quota()).unwrap_or_default();
            let lines = windows.iter().map(|of| line(of, Utc::now(), &Local));
            tip(lines.collect::<Vec<_>>().join("\n"), &theme)
        })
        .style(move |s| s.apply_if(main().is_none(), |s| s.hide()))
    };

    // An account without limits pays for each thread.
    let cost = {
        let active = data.active;
        move || {
            data.quota().filter(Vec::is_empty)?;
            active
                .get()
                .usage
                .with(|usage| usage.as_ref()?.cost.clone())
        }
    };
    let cost = {
        let theme = theme.clone();
        let shown = cost.clone();
        let label = Label::new(move || {
            let cost = shown();
            cost.map_or_else(String::new, |of| spend(of.amount, &of.currency))
        })
        .style(move |s| {
            let theme = theme();
            s.color(theme.dim_text)
                .font_size(theme.small_font_size)
                .selectable(false)
        });
        let told = cost.clone();
        let theme = cx.theme.clone();
        Tooltip::new(label, move || {
            let cost = Effect::untrack(&told);
            let text = cost.map_or_else(String::new, |of| {
                format!("Session spend: {:.4} {}", of.amount, of.currency)
            });
            tip(text, &theme)
        })
        .style(move |s| s.apply_if(cost().is_none(), |s| s.hide()))
    };
    Stack::horizontal()
        .children((ring, cost))
        .style(|s| s.flex_row().items_center().flex_shrink(0.0))
}

#[cfg(test)]
mod tests {
    use bridge::agent::UsageWindow;
    use chrono::{DateTime, Utc};

    use super::{color, countdown, line, main_window, name, spend};
    use crate::theme::AgentTheme;

    fn window(kind: &str, used_percent: f64) -> UsageWindow {
        UsageWindow {
            kind: kind.to_string(),
            used_percent,
            resets_at: None,
            used: None,
            limit: None,
            currency: None,
        }
    }

    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn the_ring_is_of_the_week_or_of_the_month() {
        let week = [window("five_hour", 1.0), window("seven_day", 2.0)];
        assert_eq!(main_window(&week).unwrap().kind, "seven_day");
        let month = [window("five_hour", 1.0), window("monthly_cap", 2.0)];
        assert_eq!(main_window(&month).unwrap().kind, "monthly_cap");
        assert_eq!(main_window(&[]), None);
    }

    #[test]
    fn a_window_is_told_with_its_reset_and_its_money() {
        let now = time("2026-12-12T18:29:00Z");
        let week = UsageWindow {
            resets_at: Some("2026-12-13T13:00:00.000Z".to_string()),
            ..window("seven_day", 72.0)
        };
        assert_eq!(
            line(&week, now, &Utc),
            "Weekly limit: 72%, resets in 18h31m (Sun 13. 12. 13:00)"
        );
        let month = UsageWindow {
            used: Some(1246.86),
            limit: Some(2500.0),
            currency: Some("USD".to_string()),
            ..window("monthly_cap", 50.0)
        };
        assert_eq!(
            line(&month, now, &Utc),
            "Monthly spend limit: 50%, 1246.86 / 2500 USD"
        );
        assert_eq!(name("seven_day_opus"), "Weekly limit (opus)");
        assert_eq!(name("some_other"), "some other");
    }

    #[test]
    fn the_time_to_a_reset_is_short() {
        let now = time("2026-12-12T12:00:00Z");
        for (reset, expected) in [
            ("2026-12-15T16:20:00Z", "3d4h"),
            ("2026-12-13T06:31:00Z", "18h31m"),
            ("2026-12-12T12:05:30Z", "5m"),
            ("2026-12-12T11:00:00Z", "a moment"),
        ] {
            assert_eq!(countdown(time(reset), now), expected);
        }
    }

    #[test]
    fn a_small_spend_has_four_places() {
        assert_eq!(spend(0.42, "USD"), "$0.42");
        assert_eq!(spend(0.0031, "USD"), "$0.0031");
        assert_eq!(spend(3.0, "EUR"), "3.00 EUR");
    }

    #[test]
    fn the_ring_goes_from_green_through_yellow_to_red() {
        let theme = AgentTheme::dark();
        assert_eq!(color(0.0, &theme), theme.success);
        assert_eq!(color(50.0, &theme), theme.warning);
        assert_eq!(color(100.0, &theme), theme.error);
        assert_eq!(color(130.0, &theme), theme.error);
    }
}

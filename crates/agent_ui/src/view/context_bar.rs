//! How much of the context window the thread uses, as a thin bar above the message.

use bridge::session::UsageUpdate;
use floem::{
    IntoView, ParentView,
    accesskit::Role,
    peniko::Color,
    prelude::UnitExt,
    reactive::{Effect, SignalGet, SignalWith},
    views::{Decorators, Empty, Stack, Tooltip},
};

use super::{
    context::Cx,
    parts::{tip, wrap},
};
use crate::theme::AgentTheme;

/// The height of the bar and of what can be pointed at.
const HEIGHT: (f32, f32) = (3.0, 9.0);

/// Percentage of the context window in use, when the size is known.
fn percent(usage: &UsageUpdate) -> Option<u64> {
    (usage.size > 0).then(|| usage.used.saturating_mul(100) / usage.size)
}

/// `84000` as `84,000`.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn text(usage: &UsageUpdate) -> String {
    let used = grouped(usage.used);
    match percent(usage) {
        Some(percent) => {
            let size = grouped(usage.size);
            format!("Context: {used} / {size} tokens ({percent}%)")
        }
        None => format!("Context: {used} tokens"),
    }
}

fn color(percent: u64, theme: &AgentTheme) -> Color {
    match percent {
        100.. => theme.error,
        80.. => theme.warning,
        _ => theme.accent,
    }
}

pub(crate) fn context_bar(cx: &Cx) -> impl IntoView + use<> {
    let active = cx.data.active;
    let theme = cx.theme.clone();
    let percent = move || active.get().usage.with(|usage| percent(usage.as_ref()?));
    let told = move || active.get().usage.with(|usage| usage.as_ref().map(text));

    let filled = {
        let theme = theme.clone();
        Empty::new().style(move |s| {
            let used = percent().unwrap_or(0);
            s.height_full()
                .width((used.min(100) as f64).pct())
                .border_radius(HEIGHT.0 / 2.0)
                .background(color(used, &theme()))
        })
    };
    let bar_theme = theme.clone();
    let bar = wrap(filled).style(move |s| {
        s.width_full()
            .height(HEIGHT.0)
            .border_radius(HEIGHT.0 / 2.0)
            .background(bar_theme().border)
    });
    let bar = Stack::horizontal()
        .children(bar)
        .semantics(move |node| {
            node.set_role(Role::ProgressIndicator);
            node.set_label(told().unwrap_or_default());
            node.set_numeric_value(percent().unwrap_or(0) as f64);
        })
        .style(|s| s.items_center().width_full().height(HEIGHT.1));
    let hovered = told;
    let tip_theme = theme.clone();
    let bar = Tooltip::new(bar, move || {
        tip(Effect::untrack(hovered).unwrap_or_default(), &tip_theme)
    })
    .style(move |s| s.width_full().apply_if(percent().is_none(), |s| s.hide()));
    // The place stays, so that the message does not move with the first numbers.
    wrap(bar).style(|s| s.width_full().height(HEIGHT.1).margin_vert(-4.0))
}

#[cfg(test)]
mod tests {
    use bridge::session::UsageUpdate;

    use super::{color, percent, text};
    use crate::theme::AgentTheme;

    fn usage(used: u64, size: u64) -> UsageUpdate {
        UsageUpdate {
            used,
            size,
            ..UsageUpdate::default()
        }
    }

    #[test]
    fn the_exact_numbers_are_told() {
        let told = text(&usage(120_345, 500_000));
        assert_eq!(told, "Context: 120,345 / 500,000 tokens (24%)");
        assert_eq!(text(&usage(999, 0)), "Context: 999 tokens");
    }

    #[test]
    fn the_color_warns_from_80_percent() {
        let theme = AgentTheme::dark();
        let of = |used| color(percent(&usage(used, 1000)).unwrap(), &theme);
        assert_eq!(of(799), theme.accent);
        assert_eq!(of(800), theme.warning);
        assert_eq!(of(999), theme.warning);
        assert_eq!(of(1000), theme.error);
        assert_eq!(of(1200), theme.error);
    }
}

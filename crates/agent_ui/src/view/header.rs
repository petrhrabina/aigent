//! The header of the panel: what the shown thread is and does.

use acp::UsageUpdate;
use bridge::agent::ThreadStatus;
use floem::{
    IntoView, ParentView,
    reactive::{SignalGet, SignalWith},
    views::{Button, Decorators, Empty, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, button_style, text_button},
};
use crate::thread::{ThreadData, ThreadPhase};

/// The state of the thread as shown in the header. Reactive.
fn status_text(thread: &ThreadData) -> &'static str {
    match thread.phase.get() {
        ThreadPhase::New => "Not started",
        ThreadPhase::Stored => "Not loaded",
        ThreadPhase::Opening => "Starting…",
        ThreadPhase::Failed { .. } => "Failed",
        ThreadPhase::Lost { .. } => "Stopped",
        ThreadPhase::Open if thread.cancelling.get() => "Stopping…",
        ThreadPhase::Open if thread.is_waiting() => "Waiting for you",
        ThreadPhase::Open if thread.is_working() => "Working…",
        ThreadPhase::Open if thread.status.get() == ThreadStatus::Failed => "Failed",
        ThreadPhase::Open => "Ready",
    }
}

fn short_count(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{}k", tokens / 1_000)
    } else {
        tokens.to_string()
    }
}

/// Percentage of the context window in use, when the size is known.
fn usage_percent(usage: &UsageUpdate) -> Option<u64> {
    (usage.size > 0).then(|| usage.used.saturating_mul(100) / usage.size)
}

/// Compact text of the context usage, for example `12k / 200k (6%)`.
pub(crate) fn usage_text(usage: &UsageUpdate) -> String {
    match usage_percent(usage) {
        Some(percent) => format!(
            "{} / {} ({percent}%)",
            short_count(usage.used),
            short_count(usage.size)
        ),
        None => format!("{} tokens", short_count(usage.used)),
    }
}

pub(crate) fn header(cx: &Cx) -> impl IntoView + use<> {
    let active = cx.data.active;
    let theme = cx.theme.clone();

    let title = {
        let data = cx.data.clone();
        let is_open = data.menu_open;
        let theme = theme.clone();
        let label = Label::new(move || {
            let title = active.get().title.get();
            title.unwrap_or_else(|| "New Thread".to_string())
        })
        .style(|s| s.font_bold().min_width(0.0).text_ellipsis());
        let arrow = Label::new(move || if is_open.get() { "▴" } else { "▾" });
        Button::new()
            .children((label, arrow))
            .semantics(move |node| {
                node.set_label("Show Threads");
                node.set_expanded(is_open.get());
            })
            .on_click(move |_| data.toggle_menu())
            // In a narrow panel the title gives way, not the state or the button.
            .style(move |s| {
                button_style(s, &theme(), ButtonKind::Ghost, false)
                    .flex_row()
                    .items_center()
                    .min_width(0.0)
                    .gap(4.0)
                    .padding_horiz(4.0)
            })
    };
    let status = {
        let theme = theme.clone();
        Label::new(move || status_text(&active.get())).style(move |s| {
            let theme = theme();
            let color = match status_text(&active.get()) {
                "Failed" | "Stopped" => theme.error,
                "Waiting for you" => theme.warning,
                "Working…" => theme.accent,
                _ => theme.dim_text,
            };
            s.color(color)
                .font_size(theme.small_font_size)
                .selectable(false)
                .flex_shrink(0.0)
        })
    };
    let usage = {
        let theme = theme.clone();
        Label::new(move || {
            let usage = active.get().usage;
            usage
                .with(|usage| usage.as_ref().map(usage_text))
                .unwrap_or_default()
        })
        .style(move |s| {
            let theme = theme();
            let usage = active.get().usage;
            let percent = usage.with(|usage| usage.as_ref().and_then(usage_percent));
            let color = match percent {
                Some(percent) if percent >= 100 => theme.error,
                Some(percent) if percent >= 80 => theme.warning,
                _ => theme.dim_text,
            };
            s.color(color)
                .font_size(theme.small_font_size)
                .selectable(false)
                .apply_if(usage.with(Option::is_none), |s| s.hide())
        })
    };
    let new_thread = {
        let data = cx.data.clone();
        text_button(
            "New Thread",
            &theme,
            ButtonKind::Plain,
            || false,
            move || data.new_thread(),
        )
        .style(|s| s.flex_shrink(0.0))
    };

    Stack::horizontal()
        .children((
            title,
            status,
            Empty::new().style(|s| s.flex_grow(1.0)),
            usage,
            new_thread,
        ))
        .style(move |s| {
            let theme = theme();
            s.flex_row()
                .items_center()
                .width_full()
                .gap(8.0)
                .padding_horiz(10.0)
                .padding_vert(6.0)
                .border_bottom(1.0)
                .border_color(theme.border)
        })
}

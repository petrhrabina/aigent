//! The header of the panel: what the shown thread is and does.

use bridge::agent::ThreadStatus;
use floem::{
    IntoView, ParentView,
    reactive::SignalGet,
    views::{Button, Decorators, Empty, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, Does, button_style, dim_label, text_button},
};
use crate::{
    setup::Picker,
    thread::{ThreadData, ThreadPhase},
};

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
            .does(|| "Show Threads", &cx.theme)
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
    let account = {
        let data = cx.data.clone();
        let theme = theme.clone();
        let account = {
            let data = data.clone();
            move || data.account_name()
        };
        // Of one account there is nothing to say.
        Stack::horizontal()
            .children_from(account, move |name| {
                let label = |name| {
                    dim_label(name, &theme)
                        .style(|s| s.text_ellipsis().selectable(false))
                };
                Vec::from_iter(name.map(label))
            })
            .style(move |s| {
                s.min_width(0.0)
                    .apply_if(data.account_name().is_none(), |s| s.hide())
            })
    };
    let new_thread = {
        let data = cx.data.clone();
        text_button(
            "+",
            "New Thread",
            &theme,
            ButtonKind::Plain,
            || false,
            move || data.new_thread(),
        )
        .accessible_label("New Thread")
        .style(|s| s.flex_shrink(0.0))
    };
    let new_thread_of = {
        let data = cx.data.clone();
        let picking = data.setup.picking;
        let is_open = move || {
            picking
                .get()
                .is_some_and(|picking| picking.what == Picker::Profile)
        };
        let has_accounts = {
            let data = data.clone();
            move || data.account_name().is_some()
        };
        let theme = theme.clone();
        Button::new()
            .children(Label::new("▾"))
            .semantics(move |node| {
                node.set_label("New Thread With Account");
                node.set_expanded(is_open());
            })
            .does(|| "New Thread With Account", &cx.theme)
            .on_click(move |_| data.toggle_picker(Picker::Profile))
            .style(move |s| {
                button_style(s, &theme(), ButtonKind::Plain, false)
                    .padding_horiz(6.0)
                    .flex_shrink(0.0)
                    .apply_if(!has_accounts(), |s| s.hide())
            })
    };
    let new_buttons = Stack::horizontal()
        .children((new_thread, new_thread_of))
        .style(|s| s.flex_row().gap(2.0).flex_shrink(0.0));

    Stack::horizontal()
        .children((
            title,
            account,
            status,
            Empty::new().style(|s| s.flex_grow(1.0)),
            new_buttons,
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

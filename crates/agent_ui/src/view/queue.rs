//! The messages that wait until the turn before them has ended, above the message.

use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    reactive::{SignalGet, SignalWith},
    views::{Decorators, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, dim_label, text_button, wrap},
};
use crate::{
    compose::Queued,
    thread::{ThreadData, TurnState},
};

pub(crate) fn queue(cx: &Cx) -> impl IntoView + use<> {
    let active = cx.data.active;
    let theme = cx.theme.clone();
    let messages = move || active.get().unsent.queue.get();
    let is_editing = move || active.get().unsent.editing.with(Option::is_some);
    let waits_for_user = move || {
        let thread: ThreadData = active.get();
        thread.unsent.held.get() && thread.turn.get() == TurnState::Idle
    };

    let title_theme = theme.clone();
    let title = Label::new(move || {
        let text = if is_editing() {
            "Editing a queued message: Enter puts it back, Escape leaves it as it was"
        } else if waits_for_user() {
            "Queue: waits for you, the last turn did not finish"
        } else {
            "Queue: sent when the turn ends"
        };
        text.to_string()
    })
    .style(move |s| {
        let theme = title_theme();
        s.color(theme.dim_text)
            .font_size(theme.small_font_size)
            .text_wrap()
            .flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .selectable(false)
    });
    let resume = {
        let data = cx.data.clone();
        let button = text_button(
            "Send Queue",
            "Send the messages that wait",
            &theme,
            ButtonKind::Plain,
            || false,
            move || data.resume_queue(),
        );
        wrap(button).style(move |s| {
            let is_idle = waits_for_user() && !is_editing();
            s.flex_shrink(0.0).apply_if(!is_idle, |s| s.hide())
        })
    };
    let header = Stack::horizontal()
        .children((title, resume))
        .style(|s| s.flex_row().items_center().width_full().gap(8.0));

    let rows = {
        let cx = cx.clone();
        Stack::vertical()
            .children_from(messages, move |messages| {
                let count = messages.len();
                let messages = messages.into_iter().enumerate();
                messages
                    .map(|(at, queued)| row(at, count, queued, &cx))
                    .collect::<Vec<_>>()
            })
            .style(|s| s.flex_col().width_full().min_width(0.0))
    };
    Stack::vertical()
        .children((header, rows))
        .accessible_role(Role::Group)
        .accessible_label("Queue")
        .style(move |s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .gap(2.0)
                .apply_if(messages().is_empty() && !is_editing(), |s| s.hide())
        })
}

fn row(at: usize, count: usize, queued: Queued, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    let id = queued.id;
    let text = queued.message.text.trim();
    let mut line = text.lines().next().unwrap_or_default().to_string();
    if text.lines().count() > 1 {
        line.push_str(" …");
    }
    let images = match queued.message.images.len() {
        0 => String::new(),
        1 => "1 image".to_string(),
        images => format!("{images} images"),
    };
    let name = if line.is_empty() {
        images.clone()
    } else {
        line.clone()
    };
    let label = Label::new(line).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .text_ellipsis()
            .selectable(false)
    });
    let images =
        dim_label(images, &theme).style(|s| s.flex_shrink(0.0).selectable(false));
    let small = |sign: &'static str, does: &str, action: Box<dyn Fn()>| {
        let theme = theme.clone();
        let colors = theme.clone();
        text_button(sign, does, &theme, ButtonKind::Ghost, || false, action)
            .accessible_label(format!("{does} {name}"))
            .style(move |s| {
                let theme = colors();
                s.padding_horiz(4.0)
                    .padding_vert(2.0)
                    .flex_shrink(0.0)
                    .font_size(theme.small_font_size)
            })
    };
    let on = |act: fn(&crate::AgentPanelData, u64)| {
        let data = cx.data.clone();
        Box::new(move || act(&data, id))
    };
    let up = small("▴", "Move Up", on(|data, id| data.move_queued(id, false)))
        .style(move |s| s.apply_if(at == 0, |s| s.hide()));
    let down = small("▾", "Move Down", on(|data, id| data.move_queued(id, true)))
        .style(move |s| s.apply_if(at + 1 == count, |s| s.hide()));
    let edit = small("Edit", "Edit", on(|data, id| data.edit_queued(id)));
    let now = small(
        "Send Now",
        "Send Now",
        on(|data, id| data.send_queued_now(id)),
    );
    let remove = small("×", "Remove", on(|data, id| data.remove_queued(id)));
    let row_theme = cx.theme.clone();
    Stack::horizontal()
        .children((label, images, up, down, edit, now, remove))
        .accessible_role(Role::Group)
        .accessible_label(format!("Queued: {name}"))
        .style(move |s| {
            let theme = row_theme();
            s.flex_row()
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(2.0)
                .padding_left(8.0)
                .border_top(1.0)
                .border_color(theme.border)
        })
        .into_any()
}

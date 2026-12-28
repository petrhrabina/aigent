//! The place at the bottom where the message is written, with what sends it and stops the turn.

use floem::{
    IntoView, ParentView,
    event::listener,
    reactive::{SignalGet, SignalWith},
    taffy::FlexWrap,
    views::{Decorators, Stack},
};

use super::{
    context::Cx,
    context_bar::context_bar,
    images::attached,
    parts::{ButtonKind, text_button, wrap},
    queue::queue,
    quota::quota,
    toolbar::toolbar,
};
use crate::{
    input::InputHandle,
    thread::{Asked, TurnState},
};

pub(crate) fn input_area(cx: &Cx, input: InputHandle) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let box_theme = theme.clone();
    let input_view = wrap((input.view)()).style(move |s| {
        let theme = box_theme();
        s.width_full()
            .min_width(0.0)
            .border(1.0)
            .border_radius(6.0)
            .border_color(theme.border)
            .background(theme.input_background)
    });
    let row = Stack::horizontal()
        .children((toolbar(cx), quota(cx), send_and_stop(cx, input)))
        .style(|s| {
            // In a narrow panel the buttons go under what the thread runs with.
            s.flex_row()
                .flex_wrap(FlexWrap::Wrap)
                .items_center()
                .justify_end()
                .width_full()
                .gap(8.0)
        });
    let data = cx.data.clone();
    let input_view = input_view
        .on_event_cont(listener::PointerDown, move |_, _| data.close_picker());
    Stack::vertical()
        .children((queue(cx), context_bar(cx), attached(cx), input_view, row))
        .style(move |s| {
            let theme = theme();
            s.flex_col()
                .width_full()
                .gap(8.0)
                .padding(10.0)
                .border_top(1.0)
                .border_color(theme.border)
        })
}

fn send_and_stop(cx: &Cx, input: InputHandle) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let active = cx.data.active;
    let is_working = move || active.get().is_working();
    // While the agent has a question, a message is the answer.
    let has_question = move || {
        let asked = active.get().first_asked();
        matches!(asked, Some((_, Asked::Question(_))))
    };
    let queues =
        move || active.get().turn.get() == TurnState::Running && !has_question();
    let is_empty = {
        let text = input.text.clone();
        move || {
            let thread = active.get();
            text().trim().is_empty() && thread.unsent.images.with(Vec::is_empty)
        }
    };

    let button = |name, does: &str, disabled: Box<dyn Fn() -> bool>| {
        let action = cx.data.clone();
        text_button(
            name,
            does,
            &theme,
            ButtonKind::Primary,
            disabled,
            move || {
                action.submit();
            },
        )
    };
    let send = button("Send", "Send the message", Box::new(is_empty.clone()));
    let send = wrap(send)
        .style(move |s| s.apply_if(is_working() && !has_question(), |s| s.hide()));
    // It is there only with a message to add.
    let queue = button(
        "Queue",
        "Send the message when the agent is done",
        Box::new(|| false),
    );
    let queue = wrap(queue)
        .style(move |s| s.apply_if(!queues() || is_empty(), |s| s.hide()));

    let stop = {
        let action = cx.data.clone();
        text_button(
            "Stop",
            "Stop what the agent does",
            &theme,
            ButtonKind::Plain,
            move || active.get().cancelling.get(),
            move || action.cancel(),
        )
    };
    let stop = wrap(stop).style(move |s| s.apply_if(!is_working(), |s| s.hide()));

    Stack::horizontal()
        .children((queue, send, stop))
        .style(|s| s.flex_row().gap(8.0).flex_shrink(0.0))
}

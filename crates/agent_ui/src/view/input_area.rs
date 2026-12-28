//! The place at the bottom where the message is written, with what sends it and stops the turn.

use floem::{
    IntoView, ParentView,
    event::listener,
    reactive::SignalGet,
    views::{Decorators, Stack},
};

use super::{
    context::Cx,
    context_bar::context_bar,
    parts::{ButtonKind, text_button, wrap},
    quota::quota,
    toolbar::toolbar,
};
use crate::input::InputHandle;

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
        .style(|s| s.flex_row().items_center().width_full().gap(8.0));
    let data = cx.data.clone();
    let input_view = input_view
        .on_event_cont(listener::PointerDown, move |_, _| data.close_picker());
    Stack::vertical()
        .children((context_bar(cx), input_view, row))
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
    // While the agent asks, a message is the answer.
    let is_waiting = move || active.get().is_waiting();

    let send = {
        let enabled = cx.data.clone();
        let action = cx.data.clone();
        let text = input.text.clone();
        text_button(
            "Send",
            &theme,
            ButtonKind::Primary,
            move || {
                let can_send = enabled.can_send() || is_waiting();
                !can_send || text().trim().is_empty()
            },
            move || {
                action.submit();
            },
        )
    };
    let send = wrap(send)
        .style(move |s| s.apply_if(is_working() && !is_waiting(), |s| s.hide()));

    let stop = {
        let action = cx.data.clone();
        text_button(
            "Stop",
            &theme,
            ButtonKind::Plain,
            move || active.get().cancelling.get(),
            move || action.cancel(),
        )
    };
    let stop = wrap(stop).style(move |s| s.apply_if(!is_working(), |s| s.hide()));

    Stack::horizontal()
        .children((send, stop))
        .style(|s| s.flex_row().gap(8.0).flex_shrink(0.0))
}

//! The row under the message, left of the Send button: what the thread runs with, each as a
//! button that shows the choices.

use floem::{
    IntoView, ParentView,
    reactive::SignalGet,
    views::{Button, Decorators, Empty, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, Does, button_style},
};
use crate::setup::{Picker, Setting};

pub(crate) fn toolbar(cx: &Cx) -> impl IntoView + use<> {
    Stack::horizontal()
        .children((
            setting(cx, Setting::Mode),
            Empty::new().style(|s| s.flex_grow(1.0)),
            setting(cx, Setting::Model),
            setting(cx, Setting::Effort),
        ))
        .style(|s| {
            s.flex_row()
                .items_center()
                .flex_grow(1.0)
                .flex_basis(220.0)
                .min_width(0.0)
        })
}

fn setting(cx: &Cx, setting: Setting) -> impl IntoView + use<> {
    let what = Picker::Setting(setting);
    let theme = cx.theme.clone();
    let picking = cx.data.setup.picking;
    let is_open = move || picking.get().is_some_and(|picking| picking.what == what);
    let label = {
        let data = cx.data.clone();
        Label::new(move || data.setting_label(setting))
            .style(|s| s.min_width(0.0).text_ellipsis())
    };
    let arrow = Label::new(move || if is_open() { "▴" } else { "▾" })
        .style(|s| s.flex_shrink(0.0));
    let name = cx.data.clone();
    let shown = cx.data.clone();
    let action = cx.data.clone();
    Button::new()
        .children((label, arrow))
        .semantics(move |node| {
            let current = name.setting_label(setting);
            node.set_label(format!("{}: {current}", setting.name()));
            node.set_expanded(is_open());
        })
        .does(
            move || format!("Change the {}", setting.name().to_lowercase()),
            &cx.theme,
        )
        .on_click(move |_| action.toggle_picker(what))
        .style(move |s| {
            let theme = theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .min_width(0.0)
                .gap(3.0)
                .padding_horiz(5.0)
                .font_size(theme.small_font_size)
                .color(theme.dim_text)
                // Dim text is not readable on the mark of every theme.
                .hover(|s| s.color(theme.text))
                .apply_if(is_open(), |s| {
                    s.background(theme.active_background).color(theme.text)
                })
                .apply_if(!shown.has_setting(setting), |s| s.hide())
        })
}

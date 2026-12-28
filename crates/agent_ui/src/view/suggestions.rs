//! What the word at the caret can be completed to, over the end of the transcript.

use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    event::listener,
    kurbo::Rect,
    prelude::UnitExt,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    views::{Button, Decorators, Label, Scroll, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, button_style, dim_label},
};
use crate::compose::Suggestion;

/// The width of the list, less in a narrow panel, and its height.
const SIZE: (f32, f32) = (460.0, 260.0);

/// The height of a suggestion for text of `font_size`.
fn row_height(font_size: f32) -> f32 {
    (font_size * 1.8).round()
}

pub(crate) fn suggestions(cx: &Cx) -> impl IntoView + use<> {
    let compose = cx.data.compose;
    let theme = cx.theme.clone();
    let shown = compose.suggestions;
    let items = move || {
        shown.with(|shown| {
            let shown = shown.as_ref();
            shown.map(|of| of.items.clone()).unwrap_or_default()
        })
    };
    let rows = {
        let cx = cx.clone();
        Stack::vertical()
            .children_from(items, move |items| {
                let items = items.into_iter().enumerate();
                items
                    .map(|(at, item)| row(at, item, &cx))
                    .collect::<Vec<_>>()
            })
            .style(|s| s.flex_col().width_full().min_width(0.0))
    };
    let visible = cx.theme.clone();
    let list = Scroll::new(rows)
        .ensure_visible(move || {
            let height = f64::from(row_height(visible().font_size));
            let top = height * compose.at.get() as f64;
            Rect::new(0.0, top, 1.0, top + height)
        })
        .style(|s| s.width_full().min_width(0.0).max_height(SIZE.1));

    let note = move || shown.with(|shown| shown.as_ref()?.note.clone());
    let note_theme = theme.clone();
    let note = Label::new(move || note().unwrap_or_default()).style(move |s| {
        let theme = note_theme();
        s.padding(4.0)
            .color(theme.dim_text)
            .font_size(theme.small_font_size)
            .text_wrap()
            .min_width(0.0)
            .selectable(false)
            .apply_if(note().is_none(), |s| s.hide())
    });
    Stack::vertical()
        .children((list, note))
        .semantics(move |node| {
            node.set_role(Role::ListBox);
            let title = shown.with(|shown| shown.as_ref().map(|of| of.title));
            node.set_label(title.unwrap_or_default());
        })
        .style(move |s| {
            let theme = theme();
            s.absolute()
                .inset_left(0.0)
                .inset_bottom(0.0)
                .margin(6.0)
                .width(SIZE.0)
                .max_width(96.0.pct())
                .max_height(96.0.pct())
                .z_index(2)
                .flex_col()
                .padding(4.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(theme.border)
                .background(theme.tool_card_background)
                .apply_if(shown.with(Option::is_none), |s| s.hide())
        })
}

fn row(at: usize, item: Suggestion, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    let marked = cx.data.compose.at;
    let is_marked = move || marked.get() == at;
    let Suggestion { name, detail, .. } = item;
    let label = Label::new(name.clone())
        .style(|s| s.flex_shrink(0.0).max_width(80.0.pct()).text_ellipsis());
    let detail = {
        let theme = theme.clone();
        dim_label(detail, &theme).style(move |s| {
            // Dim text is not readable on the mark of every theme.
            s.text_ellipsis()
                .selectable(false)
                .apply_if(is_marked(), |s| s.color(theme().text))
        })
    };
    let data = cx.data.clone();
    Button::new()
        .children((label, detail))
        .semantics(move |node| {
            node.set_role(Role::ListBoxOption);
            node.set_label(name.clone());
            node.set_selected(is_marked());
        })
        .on_click(move |_| data.accept(at))
        .on_event_cont(listener::PointerMove, move |_, _| {
            // Not on entering: the list also moves under a pointer that rests.
            if marked.get_untracked() != at {
                marked.set(at);
            }
        })
        .style(move |s| {
            let theme = theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .justify_start()
                .width_full()
                .min_width(0.0)
                .height(row_height(theme.font_size))
                .gap(8.0)
                .padding_horiz(6.0)
                .padding_vert(0.0)
                .apply_if(is_marked(), |s| s.background(theme.active_background))
        })
        .into_any()
}

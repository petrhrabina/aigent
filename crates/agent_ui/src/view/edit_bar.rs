//! What is said over the input while an older message is written anew.

use floem::{
    IntoView, ParentView,
    accesskit::Role,
    reactive::{SignalGet, SignalWith},
    views::{Decorators, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, text_button},
};

const WHAT: &str = "Editing an earlier message. The agent forgets it and all that came \
                    after it. The files stay as they are now.";

pub(crate) fn edit_bar(cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let active = cx.data.active;
    let is_shown = move || active.get().editing.with(Option::is_some);
    let problem = move || {
        let editing = active.get().editing.get();
        editing.and_then(|editing| editing.problem)
    };
    let what_theme = theme.clone();
    let what = Label::new(WHAT).style(move |s| {
        let theme = what_theme();
        s.color(theme.dim_text)
            .font_size(theme.small_font_size)
            .text_wrap()
            .min_width(0.0)
    });
    let problem_theme = theme.clone();
    let why = Label::new(move || problem().unwrap_or_default()).style(move |s| {
        let theme = problem_theme();
        s.color(theme.warning)
            .font_size(theme.small_font_size)
            .text_wrap()
            .min_width(0.0)
            .apply_if(problem().is_none(), |s| s.hide())
    });
    let texts = Stack::vertical().children((what, why)).style(|s| {
        s.flex_col()
            .flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .gap(2.0)
    });
    let data = cx.data.clone();
    let cancel = text_button(
        "Cancel Edit",
        "Leave the message as it was",
        &theme,
        ButtonKind::Plain,
        move || {
            let editing = active.get().editing.get();
            editing.is_some_and(|editing| editing.is_sent)
        },
        move || {
            data.cancel_edit();
        },
    );
    Stack::horizontal()
        .children((texts, cancel))
        .accessible_role(Role::Group)
        .accessible_label("Editing a message")
        .style(move |s| {
            let theme = theme();
            s.flex_row()
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(8.0)
                .padding_horiz(10.0)
                .padding_vert(6.0)
                .border_top(1.0)
                .border_color(theme.accent)
                .background(theme.tool_card_background)
                .apply_if(!is_shown(), |s| s.hide())
        })
}

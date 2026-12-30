//! The rows and the parts of pages, and how much a change adds and removes.

use gpui_kit::component::{ActiveTheme, StyledExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Stateful,
    Styled, div,
};

/// How many lines a change adds and removes, such as `+3 −1`.
pub fn line_counts(added: usize, removed: usize, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .flex_shrink_0()
        .gap_1()
        .text_xs()
        .when(added > 0, |this| {
            let added = format!("+{added}");
            this.child(div().text_color(theme.success).child(added))
        })
        .when(removed > 0, |this| {
            let removed = format!("−{removed}");
            this.child(div().text_color(theme.danger).child(removed))
        })
}

/// The title of a part of a page, to the right of it is a place for buttons.
pub fn section(
    title: &'static str,
    actions: impl IntoElement,
    content: impl IntoElement,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .justify_between()
                .min_h_6()
                .child(div().font_semibold().child(title))
                .child(actions),
        )
        .child(content)
}

/// A row of a list, the caller makes it clickable with `on_click`.
pub fn row(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .gap_3()
        .px_3()
        .py_2()
        .text_sm()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
}

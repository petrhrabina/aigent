//! What is shown in place of data that are missing.

use std::error::Error;

use gpui_kit::component::{
    ActiveTheme, Sizable, alert::Alert, button::Button, v_flex,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, IntoElement, ParentElement, SharedString, Styled,
    Window, div,
};
use loadable::causes;

/// An error in the place where it arose: what failed, why, and a button for another attempt.
pub fn failed(
    id: &'static str,
    error: &dyn Error,
    retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (title, causes) = (error.to_string(), causes(error));
    let text = if causes.is_empty() {
        title.clone()
    } else {
        causes.join(": ")
    };

    v_flex()
        .w_full()
        .items_start()
        .gap_2()
        .child(Alert::error((id, 0usize), text).title(title))
        .child(
            Button::new(id)
                .small()
                .label("Retry")
                .tooltip("Try again")
                .on_click(retry),
        )
        .into_any_element()
}

pub fn loading(cx: &App) -> AnyElement {
    message("Loading…", cx)
}

/// A grey sentence where there is nothing to show.
pub fn message(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}

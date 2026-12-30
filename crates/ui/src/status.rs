//! The states of threads and runs, and the rows of lists on pages.

use git::LineCounts;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt, h_flex, spinner::Spinner,
    tag::Tag, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement,
    Stateful, Styled, assets, div,
};
use thread::ThreadStatus;
use workflow::{Run, State};

use crate::format::{dollars, seconds};

pub(crate) fn state_tag(state: State) -> AnyElement {
    let (tag, text) = match state {
        State::Waiting => (Tag::secondary(), "Waiting"),
        State::Running => (Tag::info().outline(), "Running"),
        State::Done => (Tag::success().outline(), "Done"),
        State::Failed => (Tag::danger().outline(), "Failed"),
        State::Cancelled => (Tag::warning().outline(), "Cancelled"),
    };
    let tag = tag.small().child(text);
    if state != State::Running {
        return tag.into_any_element();
    }
    h_flex()
        .gap_2()
        .child(Spinner::new().xsmall())
        .child(tag)
        .into_any_element()
}

pub fn thread_icon(status: ThreadStatus, cx: &App) -> Icon {
    let theme = cx.theme();
    match status {
        ThreadStatus::Idle => Icon::new(IconName::SquareTerminal),
        ThreadStatus::Working => {
            Icon::new(assets::IconName::LoaderCircle).text_color(theme.info)
        }
        ThreadStatus::Waiting => {
            Icon::new(assets::IconName::MessageCircleQuestionMark)
                .text_color(theme.warning)
        }
        ThreadStatus::Failed => {
            Icon::new(IconName::CircleX).text_color(theme.danger)
        }
    }
}

/// The state, the time and the price of a run on one line.
#[must_use]
pub fn run_status(run: &Run) -> Div {
    h_flex()
        .gap_3()
        .child(state_tag(run.state))
        .child(seconds(run.elapsed))
        .child(dollars(run.cost_usd()))
}

/// How many lines a change adds and removes, such as `+3 −1`.
pub fn line_counts(LineCounts { added, removed }: LineCounts, cx: &App) -> Div {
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

//! The state of a run, for its page and for the lists of runs elsewhere.

use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, h_flex, spinner::Spinner, tag::Tag,
};
use gpui_kit::{AnyElement, App, Div, IntoElement, ParentElement, Styled, assets};
use ui::{dollars, seconds};
use workflow::{Run, State};

fn state_tag(state: State) -> AnyElement {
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

/// The icon of a run in a list, in the color of its state.
pub fn run_icon(state: State, cx: &App) -> Icon {
    let theme = cx.theme();
    let color = match state {
        State::Running | State::Waiting => theme.info,
        State::Done => theme.success,
        State::Failed => theme.danger,
        State::Cancelled => theme.warning,
    };
    Icon::new(assets::IconName::Workflow).text_color(color)
}

/// The state, the time and the price of a run on one line.
#[must_use]
pub(crate) fn run_status(run: &Run) -> Div {
    h_flex()
        .gap_3()
        .child(state_tag(run.state))
        .child(seconds(run.elapsed))
        .child(dollars(run.cost_usd()))
}

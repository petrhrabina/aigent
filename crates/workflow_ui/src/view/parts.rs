//! Small parts of the panel.

use std::{rc::Rc, sync::Arc};

use app_types::alert::AlertButton;
use bridge::workflow::RunState;
use command::InternalCommand;
use common::CommonData;
use floem::{
    ParentView, View,
    accesskit::Toggled,
    peniko::Color,
    reactive::{Memo, ReadSignal, SignalGet, SignalWith},
    style::{CursorStyle, Style, TextOverflow},
    text::{OverflowWrap, WordBreak},
    views::{Button, Decorators, Label, Stack},
};
use settings::{LapceConfig, color::LapceColor};
use ui::{focus_target::navigable, widgets::Does};

use crate::model::{Outcome, Place, Workflows};

pub(super) type Config = ReadSignal<Arc<LapceConfig>>;

/// How much a button stands out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Emphasis {
    Plain,
    /// What the user most likely wants.
    Primary,
}

/// Text that takes as many lines as it needs.
pub(super) fn wrapped(s: Style) -> Style {
    s.min_width(0.0)
        .max_width_full()
        .text_overflow(TextOverflow::Wrap {
            overflow_wrap: OverflowWrap::Anywhere,
            word_break: WordBreak::Normal,
        })
}

/// Rows under each other, `gap` apart, with the padding of the panel.
pub(super) fn column(gap: f64) -> Stack {
    Stack::new().style(move |s| {
        s.width_full()
            .min_width(0.0)
            .flex_col()
            .items_start()
            .padding(10.0)
            .gap(gap)
    })
}

/// Buttons beside each other, in as many rows as they need.
pub(super) fn button_row() -> Stack {
    Stack::new().style(|s| {
        s.width_full()
            .min_width(0.0)
            .flex_wrap(floem::taffy::FlexWrap::Wrap)
            .items_center()
            .gap(6.0)
    })
}

/// Less important text.
pub(super) fn dim(text: String, config: Config) -> Label {
    Label::new(text)
        .style(move |s| wrapped(s).color(config.get().color(LapceColor::EDITOR_DIM)))
}

/// The text of an error.
pub(super) fn error(text: String, config: Config) -> Label {
    Label::new(text).style(move |s| {
        wrapped(s).color(config.get().color(LapceColor::LAPCE_ERROR))
    })
}

/// A button. `name` is what assistive technology calls it and what its tooltip says.
pub(super) fn text_button(
    text: impl IntoLabel,
    name: &str,
    emphasis: Emphasis,
    is_disabled: impl Fn() -> bool + 'static,
    config: Config,
    on_click: impl Fn() + 'static,
) -> Button {
    Button::new()
        .children(text.into_label().style(|s| s.selectable(false)))
        .accessible_label(name)
        .does(described(name), config)
        .on_click(move |_| on_click())
        .style(move |s| {
            let config = config.get();
            let (background, foreground) = match emphasis {
                Emphasis::Plain => (
                    LapceColor::PANEL_CURRENT_BACKGROUND,
                    LapceColor::PANEL_FOREGROUND,
                ),
                Emphasis::Primary => (
                    LapceColor::LAPCE_BUTTON_PRIMARY_BACKGROUND,
                    LapceColor::LAPCE_BUTTON_PRIMARY_FOREGROUND,
                ),
            };
            let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
            let dim = config.color(LapceColor::EDITOR_DIM);
            navigable(s, &config)
                .set_disabled(is_disabled())
                .padding_horiz(8.0)
                .padding_vert(2.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(background))
                .color(config.color(foreground))
                .cursor(CursorStyle::Pointer)
                .apply_if(emphasis == Emphasis::Plain, |s| {
                    s.hover(|s| s.background(hovered))
                })
                .disabled(|s| s.color(dim).cursor(CursorStyle::Default))
        })
}

/// The text of a tooltip that does not change.
fn described(text: &str) -> impl Fn() -> String + 'static + use<> {
    let text = text.to_string();
    move || text.clone()
}

/// A button that shows more of a list.
pub(super) fn more_button(
    text: impl Fn() -> String + 'static,
    is_shown: impl Fn() -> bool + 'static,
    is_busy: impl Fn() -> bool + 'static,
    config: Config,
    on_click: impl Fn() + 'static,
) -> Stack {
    let text = Rc::new(text);
    let name = text.clone();
    let button = text_button(
        move || text(),
        "Show more of the list",
        Emphasis::Plain,
        is_busy,
        config,
        on_click,
    )
    .semantics(move |node| node.set_label(name()));
    Stack::new()
        .children(button)
        .style(move |s| s.padding(10.0).apply_if(!is_shown(), |s| s.hide()))
}

/// One of several values of which one is chosen.
pub(super) fn choice(
    text: impl Into<String>,
    name: &str,
    does: &str,
    is_chosen: impl Fn() -> bool + 'static,
    config: Config,
    on_click: impl Fn() + 'static,
) -> Button {
    let is_chosen = Memo::new(move |_| is_chosen());
    Button::new()
        .children(Label::new(text.into()).style(|s| s.selectable(false)))
        .accessible_label(name)
        .does(described(does), config)
        .on_click(move |_| on_click())
        .semantics(move |node| {
            node.set_toggled(if is_chosen.get() {
                Toggled::True
            } else {
                Toggled::False
            });
        })
        .style(move |s| {
            let config = config.get();
            let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
            let (background, border) = if is_chosen.get() {
                (
                    config.color(LapceColor::PANEL_CURRENT_BACKGROUND),
                    config.color(LapceColor::EDITOR_CARET),
                )
            } else {
                (Color::TRANSPARENT, config.color(LapceColor::LAPCE_BORDER))
            };
            navigable(s, &config)
                .padding_horiz(8.0)
                .padding_vert(2.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(border)
                .background(background)
                .color(config.color(LapceColor::PANEL_FOREGROUND))
                .cursor(CursorStyle::Pointer)
                .hover(|s| s.background(hovered))
        })
}

/// Text that does something when it is clicked.
pub(super) fn text_link(
    text: String,
    name: &str,
    config: Config,
    on_click: impl Fn() + 'static,
) -> Button {
    Button::new()
        .children(Label::new(text).style(|s| wrapped(s).selectable(false)))
        .accessible_label(name)
        .does(described(name), config)
        .on_click(move |_| on_click())
        .style(move |s| {
            let config = config.get();
            let hovered = config.color(LapceColor::EDITOR_LINK);
            navigable(s, &config)
                .min_width(0.0)
                .padding(0.0)
                .border(0.0)
                .background(Color::TRANSPARENT)
                .color(config.color(LapceColor::PANEL_FOREGROUND))
                .cursor(CursorStyle::Pointer)
                .hover(|s| s.background(Color::TRANSPARENT).color(hovered))
        })
}

/// The colour of a state.
pub(super) fn state_color(state: RunState) -> &'static str {
    match state {
        RunState::Waiting => LapceColor::EDITOR_DIM,
        RunState::Running => LapceColor::EDITOR_LINK,
        RunState::Done => LapceColor::SOURCE_CONTROL_ADDED,
        RunState::Failed => LapceColor::LAPCE_ERROR,
        RunState::Cancelled | RunState::Interrupted => LapceColor::LAPCE_WARN,
    }
}

/// What came of what the user did at `place`.
pub(super) fn outcome_line(
    workflows: &Workflows,
    place: Place,
    config: Config,
) -> impl View + use<> {
    let workflows = workflows.clone();
    let outcome = Memo::new(move |_| workflows.outcome(&place));
    Stack::new()
        .children_from(
            move || outcome.get(),
            move |outcome| match outcome {
                None => Vec::new(),
                Some(Outcome::Failed(text)) => vec![error(text, config)],
                Some(Outcome::Busy(text) | Outcome::Done(text)) => {
                    vec![dim(text, config)]
                }
            },
        )
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .apply_if(outcome.with(Option::is_none), |s| s.hide())
        })
}

/// Asks before something that cannot be taken back. `on_yes` runs after a click on `button`.
pub(super) fn confirm(
    common: &CommonData,
    title: String,
    message: &str,
    button: &str,
    on_yes: impl Fn() + 'static,
) {
    let internal_command = common.internal_command;
    let on_yes = move || {
        internal_command.send(InternalCommand::HideAlert);
        on_yes();
    };
    internal_command.send(InternalCommand::ShowAlert {
        title,
        msg: message.to_string(),
        buttons: vec![AlertButton {
            text: button.to_string(),
            action: Rc::new(on_yes),
        }],
    });
}

/// What a button can have as its text: one that stays, or one that follows signals.
pub(super) trait IntoLabel {
    fn into_label(self) -> Label;
}

impl IntoLabel for &'static str {
    fn into_label(self) -> Label {
        Label::new(self)
    }
}

impl<F: Fn() -> String + 'static> IntoLabel for F {
    fn into_label(self) -> Label {
        Label::new(self)
    }
}

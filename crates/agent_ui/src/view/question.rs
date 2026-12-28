//! The card with the questions of the agent.

use bridge::agent::{Answer, QuestionItem};
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    views::{Button, Decorators, Empty, Label, Stack},
};

use super::{
    context::{Cx, MessageKind},
    parts::{ButtonKind, Does, button_style, card_style, dim_label, text_button},
};
use crate::question::{QuestionData, QuestionState};

pub(crate) fn question_view(
    question: QuestionData,
    cx: &Cx,
) -> impl IntoView + use<> {
    let state = question.state;
    let theme = cx.theme.clone();
    let cx = cx.clone();
    Stack::vertical()
        .children_from(
            move || state.get(),
            move |state| match state {
                QuestionState::Pending => pending(&question, &cx),
                QuestionState::Answered(answers) => question
                    .items
                    .iter()
                    .flat_map(|item| {
                        let answer = answers.get(&item.question);
                        let answer = answer.cloned().unwrap_or_default();
                        [
                            dim_label(item.question.clone(), &cx.theme).into_any(),
                            text(answer).into_any(),
                        ]
                    })
                    .collect(),
                QuestionState::Cancelled => question
                    .items
                    .iter()
                    .map(|item| {
                        dim_label(item.question.clone(), &cx.theme).into_any()
                    })
                    .chain([dim_label("Not answered", &cx.theme).into_any()])
                    .collect(),
            },
        )
        .accessible_role(Role::Group)
        .accessible_label("Question")
        .style(move |s| card_style(s, &theme()))
}

fn text(text: String) -> Label {
    Label::new(text).style(|s| s.text_wrap().min_width(0.0).max_width_full())
}

fn pending(question: &QuestionData, cx: &Cx) -> Vec<AnyView> {
    let current = question.current;
    let shown = {
        let question = question.clone();
        let cx = cx.clone();
        Stack::vertical()
            .children_from(
                move || current.get(),
                move |at| match question.items.get(at) {
                    Some(item) => shown_question(&question, at, item, &cx),
                    None => Vec::new(),
                },
            )
            .style(|s| s.flex_col().width_full().min_width(0.0).gap(6.0))
    };
    let mut views = Vec::new();
    if question.items.len() > 1 {
        views.push(tabs(question, cx).into_any());
    }
    views.push(shown.into_any());
    views.push(actions(question, cx).into_any());
    views
}

/// The names of the questions; the one that is shown and those with an answer are marked.
fn tabs(question: &QuestionData, cx: &Cx) -> impl IntoView + use<> {
    let current = question.current;
    let tabs = question.items.iter().enumerate().map(|(at, item)| {
        let theme = cx.theme.clone();
        let answered = question.clone();
        let name = if item.header.is_empty() {
            format!("Question {}", at + 1)
        } else {
            item.header.clone()
        };
        let label = name.clone();
        Button::new()
            .children(Label::new(move || {
                let mark = if answered.has_answer(at) { "✓ " } else { "" };
                format!("{mark}{label}")
            }))
            .semantics(move |node| {
                node.set_label(name.as_str());
                node.set_selected(current.get() == at);
            })
            .does(move || format!("Show question {}", at + 1), &cx.theme)
            .on_click(move |_| current.set(at))
            .style(move |s| {
                let theme = theme();
                let is_shown = current.get() == at;
                button_style(s, &theme, ButtonKind::Ghost, false)
                    .padding_vert(2.0)
                    .color(if is_shown { theme.text } else { theme.dim_text })
                    .border_bottom(if is_shown { 2.0 } else { 0.0 })
                    .border_color(theme.accent)
            })
            .into_any()
    });
    Stack::horizontal()
        .children(tabs.collect::<Vec<_>>())
        .style(|s| {
            s.flex_row()
                .flex_wrap(floem::taffy::FlexWrap::Wrap)
                .width_full()
                .gap(4.0)
        })
}

fn shown_question(
    question: &QuestionData,
    at: usize,
    item: &QuestionItem,
    cx: &Cx,
) -> Vec<AnyView> {
    let mut views = vec![
        text(item.question.clone())
            .style(|s| s.font_bold())
            .into_any(),
    ];
    if item.multi_select {
        views.push(dim_label("More can be picked.", &cx.theme).into_any());
    }
    for (number, answer) in item.options.iter().enumerate() {
        let multi = item.multi_select;
        views.push(option_row(question, at, number, answer, multi, cx).into_any());
    }
    let previews: Vec<_> =
        item.options.iter().map(|of| of.preview.clone()).collect();
    if previews.iter().any(Option::is_some) {
        views.push(preview(question, at, previews, cx).into_any());
    }
    let other = question.clone();
    let theme = cx.theme.clone();
    views.push(
        Label::new(move || match other.other(at) {
            Some(other) => format!("Your answer: {other}"),
            None => "Or write another answer as the message.".to_string(),
        })
        .style(move |s| {
            let theme = theme();
            s.color(theme.dim_text)
                .font_size(theme.small_font_size)
                .text_wrap()
                .min_width(0.0)
        })
        .into_any(),
    );
    views
}

fn option_row(
    question: &QuestionData,
    at: usize,
    number: usize,
    answer: &Answer,
    is_multi: bool,
    cx: &Cx,
) -> impl IntoView + use<> {
    let is_picked = {
        let question = question.clone();
        move || question.is_picked(at, number)
    };
    let glyph = {
        let is_picked = is_picked.clone();
        Label::new(move || match (is_multi, is_picked()) {
            (true, true) => "✓",
            (false, true) => "●",
            (_, false) => "○",
        })
    };
    let name = Stack::vertical()
        .children((
            text(answer.label.clone()),
            dim_label(answer.description.clone(), &cx.theme),
        ))
        .style(|s| s.flex_col().flex_grow(1.0).flex_basis(0.0).min_width(0.0));
    let digit = dim_label((number + 1).to_string(), &cx.theme);
    let label = answer.label.clone();
    let action = question.clone();
    let theme = cx.theme.clone();
    let marked = is_picked.clone();
    Button::new()
        .children((digit, glyph, name))
        .semantics(move |node| {
            node.set_label(label.as_str());
            node.set_toggled(is_picked().into());
        })
        .does(
            move || format!("Pick this answer (key {})", number + 1),
            &cx.theme,
        )
        .on_click(move |_| action.pick(number))
        .style(move |s| {
            let theme = theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .flex_row()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(8.0)
                .apply_if(marked(), |s| s.background(theme.active_background))
        })
}

/// The example of the option that is picked, or of the first.
fn preview(
    question: &QuestionData,
    at: usize,
    previews: Vec<Option<String>>,
    cx: &Cx,
) -> impl IntoView + use<> {
    let shown = question.clone();
    let cx = cx.clone();
    let theme = cx.theme.clone();
    let current = move || {
        let picked = (0..previews.len()).find(|number| shown.is_picked(at, *number));
        previews.get(picked.unwrap_or(0)).cloned().flatten()
    };
    let has_one = current.clone();
    Stack::new()
        .children_from(current, move |preview| {
            let preview = preview.map(RwSignal::new);
            let view = preview.map(|text| cx.markdown(text, MessageKind::Tool));
            Vec::from_iter(view)
        })
        .accessible_role(Role::Group)
        .accessible_label("Preview")
        .style(move |s| {
            let theme = theme();
            s.width_full()
                .min_width(0.0)
                .padding(8.0)
                .border(1.0)
                .border_radius(4.0)
                .border_color(theme.border)
                .apply_if(has_one().is_none(), |s| s.hide())
        })
}

fn actions(question: &QuestionData, cx: &Cx) -> impl IntoView + use<> {
    let submit = {
        let data = cx.data.clone();
        let complete = question.clone();
        let question = question.clone();
        text_button(
            "Submit",
            "Send the answers to the agent",
            &cx.theme,
            ButtonKind::Primary,
            move || !complete.is_complete(),
            move || data.answer_question(&question),
        )
    };
    let cancel = {
        let data = cx.data.clone();
        let id = question.id;
        text_button(
            "Cancel",
            "Close the question without an answer",
            &cx.theme,
            ButtonKind::Plain,
            || false,
            move || data.dismiss_question(id),
        )
    };
    Stack::horizontal()
        .children((Empty::new().style(|s| s.flex_grow(1.0)), submit, cancel))
        .style(|s| s.flex_row().width_full().gap(6.0))
}

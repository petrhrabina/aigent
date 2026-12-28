//! The entries that are text: messages, thoughts, the plan, ends and errors.

use acp::{PlanEntry, PlanEntryPriority, PlanEntryStatus, StopReason};
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
    views::{Button, Decorators, Label, Stack},
};

use super::{
    context::{Cx, MessageKind},
    icons,
    images::sent_images,
    parts::{
        ButtonKind, Does, button_style, card_style, chevron, folds, icon_button,
        wrap,
    },
};
use crate::{
    mention,
    theme::ThemeFn,
    transcript::{EntryId, StreamedText, ThoughtEntry, UserEntry},
};

/// A message of the user, which can be written anew while the agent does nothing.
pub(crate) fn user_message(
    id: EntryId,
    user: UserEntry,
    cx: &Cx,
) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let thread = cx.data.active.get_untracked();
    let text = user.content.text;
    let data = cx.data.clone();
    let edited = thread.clone();
    let edit = icon_button(icons::EDIT, "Edit Message", &theme, move || {
        data.edit_message(id, &user)
    })
    .style(move |s| {
        let can_edit = user.message_id.with(Option::is_some) && !edited.is_working();
        s.apply_if(!can_edit, |s| s.hide())
    });
    let copy = cx.copy.clone();
    let copy = icon_button(icons::COPY, "Copy Your Message", &theme, move || {
        text.with_untracked(|text| copy(&mention::as_written(text)))
    });
    let buttons = Stack::horizontal()
        .children((edit, copy))
        .style(|s| s.flex_row().flex_shrink(0.0));
    let words = wrap(cx.markdown(text, MessageKind::User)).style(move |s| {
        s.width_full()
            .min_width(0.0)
            .apply_if(text.with(String::is_empty), |s| s.hide())
    });
    let body = Stack::vertical()
        .children((sent_images(user.images), words))
        .style(|s| {
            s.flex_col()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .gap(6.0)
        });
    Stack::horizontal()
        .children((body, buttons))
        .accessible_role(Role::Group)
        .accessible_label("User message")
        .style(move |s| {
            let theme = theme();
            let is_edited = thread.editing.with(|editing| {
                editing.as_ref().is_some_and(|editing| editing.entry == id)
            });
            let border = if is_edited {
                theme.accent
            } else {
                theme.user_message_border
            };
            s.flex_row()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .padding(8.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(border)
                .background(theme.user_message_background)
                .color(theme.user_message_foreground)
        })
}

pub(crate) fn assistant_message(
    content: StreamedText,
    cx: &Cx,
) -> impl IntoView + use<> {
    let copy = cx.copy.clone();
    let text = content.text;
    let streaming = content.streaming;
    let copy = icon_button(icons::COPY, "Copy Message", &cx.theme, move || {
        text.with_untracked(|text| copy(text))
    })
    .style(move |s| s.apply_if(streaming.get(), |s| s.hide()));
    Stack::vertical()
        .children((cx.markdown(text, MessageKind::Assistant), copy))
        .accessible_role(Role::Group)
        .accessible_label("Agent message")
        .style(|s| {
            s.flex_col()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(2.0)
        })
}

pub(crate) fn thought_view(thought: ThoughtEntry, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let collapsed = thought.collapsed;
    let thread = cx.data.active.get_untracked();
    let streaming = thought.content.streaming;

    let header_theme = theme.clone();
    let header = Button::new()
        .children(Label::new(move || {
            let arrow = if collapsed.get() { "▸" } else { "▾" };
            if streaming.get() {
                format!("{arrow} Thinking…")
            } else {
                format!("{arrow} Thought")
            }
        }))
        .semantics(move |node| {
            node.set_label("Thought");
            node.set_expanded(!collapsed.get());
        })
        .does(
            move || folds(!collapsed.get_untracked(), "what the agent thought"),
            &theme,
        )
        .on_click(move |_| {
            thread.resizes(collapsed.get_untracked());
            collapsed.update(|collapsed| *collapsed = !*collapsed);
        })
        .style(move |s| {
            let theme = header_theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .padding_horiz(0.0)
                .padding_vert(0.0)
                .color(theme.dim_text)
                .font_size(theme.small_font_size)
        });

    let body_theme = theme.clone();
    let body = wrap(cx.markdown(thought.content.text, MessageKind::Thought)).style(
        move |s| {
            let theme = body_theme();
            s.width_full()
                .min_width(0.0)
                .padding_left(10.0)
                .border_left(2.0)
                .border_color(theme.border)
                .font_size(theme.small_font_size)
                .apply_if(collapsed.get(), |s| s.hide())
        },
    );

    Stack::vertical()
        .children((header, body))
        .accessible_role(Role::Group)
        .accessible_label("Thought")
        .style(|s| {
            s.flex_col()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(4.0)
        })
}

/// The plan of a turn that is over, on one line until it is opened.
pub(crate) fn plan_view(
    plan: RwSignal<Vec<PlanEntry>>,
    cx: &Cx,
) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let row_theme = theme.clone();
    let is_open = RwSignal::new(false);
    let title = Label::new(move || {
        plan.with(|plan| {
            let is_done =
                |entry: &&PlanEntry| entry.status == PlanEntryStatus::Completed;
            let done = plan.iter().filter(is_done).count();
            format!("Plan · {done} of {} done", plan.len())
        })
    });
    let thread = cx.data.active.get_untracked();
    let style_theme = theme.clone();
    let header = Button::new()
        .children((chevron(move || is_open.get(), &theme), title))
        .semantics(move |node| {
            node.set_label("Plan");
            node.set_expanded(is_open.get());
        })
        .does(move || folds(is_open.get_untracked(), "the plan"), &theme)
        .on_click(move |_| {
            thread.resizes(!is_open.get_untracked());
            is_open.update(|is_open| *is_open = !*is_open);
        })
        .style(move |s| {
            button_style(s, &style_theme(), ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .gap(6.0)
                .padding(0.0)
        });
    let rows = Stack::vertical()
        .children_from(
            move || is_open.get().then(|| plan.get()),
            move |entries| {
                let entries = entries.into_iter().flatten();
                entries
                    .map(|entry| plan_row(entry, &row_theme))
                    .collect::<Vec<_>>()
            },
        )
        .style(move |s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .gap(2.0)
                .apply_if(!is_open.get(), |s| s.hide())
        });
    Stack::vertical()
        .children((header, rows))
        .accessible_role(Role::Group)
        .accessible_label("Plan")
        .style(move |s| card_style(s, &theme()).padding_vert(4.0))
}

pub(crate) fn plan_row(entry: PlanEntry, theme: &ThemeFn) -> AnyView {
    let glyph = match entry.status {
        PlanEntryStatus::Pending => "○",
        PlanEntryStatus::InProgress => "●",
        PlanEntryStatus::Completed => "✓",
        PlanEntryStatus::Other(_) => "•",
    };
    let priority = match &entry.priority {
        PlanEntryPriority::High => " (high)",
        PlanEntryPriority::Low => " (low)",
        PlanEntryPriority::Medium | PlanEntryPriority::Other(_) => "",
    };
    let status = entry.status.clone();
    let theme = theme.clone();
    Label::new(format!("{glyph} {}{priority}", entry.content))
        .style(move |s| {
            let theme = theme();
            let color = match status {
                PlanEntryStatus::Completed => theme.dim_text,
                PlanEntryStatus::InProgress => theme.accent,
                _ => theme.text,
            };
            s.color(color).text_wrap().min_width(0.0).max_width_full()
        })
        .into_any()
}

/// Text of the marker that ends a turn which did not end normally.
pub(crate) fn turn_end_text(reason: &StopReason) -> String {
    let reason = match reason {
        StopReason::EndTurn => "finished",
        StopReason::MaxTokens => "the token limit was reached",
        StopReason::MaxTurnRequests => "the request limit of the turn was reached",
        StopReason::Refusal => "the model refused to continue",
        StopReason::Cancelled => "cancelled",
        StopReason::Other(other) => other,
    };
    format!("Turn ended: {reason}")
}

pub(crate) fn turn_end_view(reason: &StopReason, cx: &Cx) -> impl IntoView + use<> {
    let text = turn_end_text(reason);
    let warn = !matches!(reason, StopReason::Cancelled | StopReason::EndTurn);
    let theme = cx.theme.clone();
    wrap(Label::new(text.clone()).style(move |s| {
        let theme = theme();
        s.color(if warn { theme.warning } else { theme.dim_text })
            .font_size(theme.small_font_size)
            .text_wrap()
            .min_width(0.0)
    }))
    .accessible_role(Role::Group)
    .accessible_label(text)
    .style(|s| s.width_full().min_width(0.0))
}

pub(crate) fn error_view(message: String, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let border = cx.theme.clone();
    wrap(Label::new(message).style(move |s| {
        s.color(theme().error)
            .text_wrap()
            .min_width(0.0)
            .max_width_full()
    }))
    .accessible_role(Role::Group)
    .accessible_label("Error")
    .style(move |s| {
        let theme = border();
        s.width_full()
            .min_width(0.0)
            .padding(8.0)
            .border(1.0)
            .border_radius(6.0)
            .border_color(theme.error)
    })
}

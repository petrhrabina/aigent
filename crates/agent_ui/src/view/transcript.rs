//! The transcript of the shown thread.

use floem::{
    AnyView, IntoView, ParentView,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    views::{Decorators, Stack},
};

use super::{
    column::entry_scroll,
    context::Cx,
    messages::{
        assistant_message, error_view, plan_view, thought_view, turn_end_view,
        user_message,
    },
    parts::{ButtonKind, dim_label, text_button, wrap},
    question::question_view,
    tool_call::tool_call_view,
};
use crate::{
    thread::{ScrollPlace, ThreadData, ThreadPhase},
    transcript::{Entry, EntryKind},
};

/// The space around the entries and between them.
const GAP: f64 = 10.0;

pub(crate) fn transcript(cx: &Cx) -> impl IntoView + use<> {
    let active = cx.data.active;
    let cx = cx.clone();
    // The views of the entries near the viewport are all there are, so they are built again
    // when another thread is shown.
    Stack::new()
        .children_from(
            move || active.get(),
            move |thread| vec![thread_view(&thread, &cx)],
        )
        .style(|s| {
            s.width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(0.0)
        })
}

fn thread_view(thread: &ThreadData, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    let place = thread.place;
    let entries = thread.log.entries;
    let entry_cx = cx.clone();
    let scroll = entry_scroll(entries, place, GAP, move |entry| {
        entry_view(entry, &entry_cx)
    })
    .accessible_label("Transcript")
    .style(|s| s.absolute().inset(0.0).size_full());

    let phase = thread.phase;
    let hint =
        dim_label("Ask the agent something to begin.", &theme).style(move |s| {
            let is_shown = entries.with(Vec::is_empty)
                && matches!(phase.get(), ThreadPhase::New | ThreadPhase::Open);
            s.absolute()
                .inset_left(10.0)
                .inset_top(10.0)
                .apply_if(!is_shown, |s| s.hide())
        });

    let jump = text_button(
        "Jump to Latest",
        &theme,
        ButtonKind::Plain,
        || false,
        move || place.set(ScrollPlace::End),
    );
    let jump = wrap(jump).style(move |s| {
        s.absolute()
            .inset_right(16.0)
            .inset_bottom(8.0)
            .apply_if(place.get() == ScrollPlace::End, |s| s.hide())
    });

    Stack::new()
        .children((scroll, hint, jump))
        .style(|s| s.size_full())
        .into_any()
}

/// The view of an entry of any kind.
pub(crate) fn entry_view(entry: Entry, cx: &Cx) -> AnyView {
    match entry.kind {
        EntryKind::User(user) => user_message(user.content, cx).into_any(),
        EntryKind::Assistant(content) => assistant_message(content, cx).into_any(),
        EntryKind::Thought(thought) => thought_view(thought, cx).into_any(),
        EntryKind::ToolCall(tool) | EntryKind::Asking(tool) => {
            tool_call_view(tool, cx).into_any()
        }
        EntryKind::Question(question) => question_view(question, cx).into_any(),
        EntryKind::Plan(plan) => plan_view(plan, cx).into_any(),
        EntryKind::TurnEnd(reason) => turn_end_view(&reason, cx).into_any(),
        EntryKind::Error(message) => error_view(message, cx).into_any(),
    }
}

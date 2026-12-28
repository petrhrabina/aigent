//! The transcript of the shown thread.

use std::rc::Rc;

use floem::{
    AnyView, IntoView, ParentView,
    reactive::{Effect, RwSignal, SignalGet, SignalTrack, SignalUpdate, SignalWith},
    views::{Decorators, Stack},
};

use super::{
    changes::changes_view,
    column::{Source, row_scroll},
    context::Cx,
    messages::{
        assistant_message, error_view, plan_view, thought_view, turn_end_view,
        user_message,
    },
    parts::{ButtonKind, dim_label, text_button, wrap},
    question::question_view,
    steps::{group_view, steps_view},
    tool_call::tool_call_view,
};
use crate::{
    thread::{ThreadData, ThreadPhase},
    transcript::{Entry, EntryKind},
    turns::{Item, Mend, Row, ScrollPlace, Shown, Turns, mend},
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

/// The rows of the thread, which follow its entries.
fn rows_of(thread: &ThreadData) -> RwSignal<Rc<Vec<Row>>> {
    let rows = RwSignal::new(Rc::default());
    let thread = thread.clone();
    let turns = std::cell::RefCell::new(Turns::default());
    Effect::new(move |_| {
        // What asks is not in a group.
        thread.asked.track();
        let is_working = thread.is_working();
        let now = thread.log.entries.with(|entries| {
            thread.open_rows.with(|open| {
                let how = Shown {
                    open,
                    is_working,
                    is_nested: false,
                };
                let now = turns.borrow_mut().rows(entries, &how);
                let place = thread.place.get_untracked();
                match mend(entries, &now, place) {
                    // The rows come once more, with these.
                    Some(Mend::Open(id)) => Err(id),
                    Some(Mend::Move(place)) => {
                        thread.place.set(place);
                        Ok(now)
                    }
                    None => Ok(now),
                }
            })
        });
        match now {
            Ok(now) => {
                if rows.with_untracked(|rows: &Rc<Vec<Row>>| **rows != now) {
                    rows.set(Rc::new(now));
                }
            }
            Err(id) => thread.open_rows.update(|open| {
                open.insert(id);
            }),
        }
    });
    rows
}

fn thread_view(thread: &ThreadData, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    let place = thread.place;
    let entries = thread.log.entries;
    let at_end = RwSignal::new(true);
    let source = Source {
        rows: rows_of(thread),
        place,
        at_end,
        resize: thread.resize.clone(),
        item: Rc::new(move |row| {
            entries.with_untracked(|entries| Item::new(entries, row))
        }),
    };
    let item_cx = cx.clone();
    let scroll = row_scroll(source, GAP, move |item| item_view(item, &item_cx))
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
        "Scroll to the end and follow what comes",
        &theme,
        ButtonKind::Plain,
        || false,
        move || place.set(ScrollPlace::End),
    );
    let jump = wrap(jump).style(move |s| {
        s.absolute()
            .inset_right(16.0)
            .inset_bottom(8.0)
            .apply_if(at_end.get(), |s| s.hide())
    });

    Stack::new()
        .children((scroll, hint, jump))
        .style(|s| s.size_full())
        .into_any()
}

/// The view of a row, which follows it.
pub(crate) fn item_view(item: RwSignal<Item>, cx: &Cx) -> AnyView {
    // An entry changes in its signals.
    if let Item::Entry(entry) = item.get_untracked() {
        return entry_view(entry, cx);
    }
    let cx = cx.clone();
    Stack::new()
        .children_from(
            move || item.get(),
            move |item| {
                vec![match item {
                    Item::Entry(entry) => entry_view(entry, &cx),
                    Item::Steps { id, steps, is_open } => {
                        steps_view(id, steps, is_open, &cx).into_any()
                    }
                    Item::Group { id, tools, is_open } => {
                        group_view(id, tools, is_open, &cx)
                    }
                    Item::Changes { turn, .. } => changes_view(turn, &cx).into_any(),
                }]
            },
        )
        .style(|s| s.width_full().min_width(0.0))
        .into_any()
}

/// The view of an entry of any kind.
fn entry_view(entry: Entry, cx: &Cx) -> AnyView {
    match entry.kind {
        EntryKind::User(user) => user_message(entry.id, user, cx).into_any(),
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

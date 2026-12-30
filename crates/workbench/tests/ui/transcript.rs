//! The conversation in the panel of a thread: a streamed answer, following its end, tools, diagrams.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use app_state::TabKind;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Pixels, ScrollDelta, SharedString, TestAppContext,
    point, px,
};
use mock_backend::{edited_turn, every_item, long_conversation};
use thread::{Event, ThreadId, ThreadStatus};
use transcript::{Item, ItemContent, ItemId};

use crate::{Test, open};

/// Longer than what the window waits before it draws the next step of a stream.
const STEP: Duration = Duration::from_millis(40);

/// The workspace gpui, in which nothing works by itself, with an open thread of these items.
fn open_items(
    name: &str,
    items: Vec<Arc<Item>>,
    cx: &mut TestAppContext,
) -> (Test, ThreadId) {
    let test = open(name, 4, cx);
    let thread = test.read_with(cx, |state, cx| state.all_threads(cx)[0].id.clone());
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    test.give(&thread, items, cx);
    (test, thread)
}

fn with_answer(items: &[Arc<Item>], text: &str) -> Vec<Arc<Item>> {
    let answer = Item {
        id: ItemId::new("growing"),
        time: None,
        content: ItemContent::Assistant(text.to_string()),
    };
    let mut items = items.to_vec();
    items.push(Arc::new(answer));
    items
}

impl Test {
    /// Gives the thread other items and waits until they are drawn. Waiting for the user, so that the
    /// last turn is not folded and nothing moves.
    fn give(
        &self,
        thread: &ThreadId,
        items: Vec<Arc<Item>>,
        cx: &mut TestAppContext,
    ) {
        self.backend
            .give_items(thread, items, ThreadStatus::Waiting)
            .unwrap();
        cx.executor().advance_clock(STEP);
        self.draw(cx);
    }

    fn bounds(&self, id: &str, cx: &mut TestAppContext) -> Bounds<Pixels> {
        let id = SharedString::from(id.to_string());
        cx.update_window(self.window, |_, window, _| window.find(id).bounds())
            .unwrap()
    }

    fn scroll(&self, distance: f32, cx: &mut TestAppContext) {
        let delta = ScrollDelta::Pixels(point(px(0.), px(distance)));
        cx.update_window(self.window, |_, window, cx| {
            window.scroll("thread-panel", delta, cx);
        })
        .unwrap();
        self.draw(cx);
    }
}

#[gpui_kit::test]
fn a_stream_is_gathered_and_only_the_transcript_hears_of_it(
    cx: &mut TestAppContext,
) {
    let base = long_conversation(21);
    let (test, thread) = open_items("ui-stream", base.clone(), cx);
    test.give(&thread, with_answer(&base, "Word"), cx);

    let heard = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
    let threads = test.read(cx, |state| state.threads().unwrap().clone());
    let subscriptions = cx.update(|cx| {
        let (notified, changed) = (heard.clone(), heard.clone());
        [
            cx.observe(&test.state, move |_, _| {
                let (all, transcript) = notified.get();
                notified.set((all + 1, transcript));
            }),
            cx.subscribe(&threads, move |_, event: &Event, _| {
                if matches!(event, Event::Said) {
                    let (all, transcript) = changed.get();
                    changed.set((all, transcript + 1));
                }
            }),
        ]
    });
    cx.run_until_parked();
    let (before, mut content) = (test.draws.get(), "Word".to_string());
    // A word each millisecond for 0.3 s.
    for ix in 0..300 {
        write!(content, " word{ix}").unwrap();
        let items = with_answer(&base, &content);
        test.backend
            .give_items(&thread, items, ThreadStatus::Waiting)
            .unwrap();
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
    }
    cx.executor().advance_clock(STEP);
    cx.run_until_parked();
    let (all, transcript) = heard.get();
    assert_eq!(all, 0, "the rest of the window heard of the stream");
    assert!((9..=11).contains(&transcript), "{transcript} changes");
    let draws = test.draws.get() - before;
    assert!((9..=11).contains(&draws), "{draws} draws");
    drop(subscriptions);

    // All of it is there, and then there is nothing to draw.
    test.read_with(cx, |state, cx| {
        let last = state
            .conversation(cx)
            .unwrap()
            .items
            .last()
            .unwrap()
            .clone();
        assert_eq!(last.content, ItemContent::Assistant(content.clone()));
    });
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_end_is_followed_until_the_user_scrolls_up(cx: &mut TestAppContext) {
    let base = long_conversation(21);
    let (test, thread) = open_items("ui-follow", base.clone(), cx);
    let paragraphs = |count: usize| "A paragraph of the answer.\n\n".repeat(count);
    test.give(&thread, with_answer(&base, &paragraphs(3)), cx);
    let panel = test.bounds("thread-panel", cx);
    let short = test.bounds("answer-growing", cx);

    // It grows up from the end.
    test.give(&thread, with_answer(&base, &paragraphs(30)), cx);
    let long = test.bounds("answer-growing", cx);
    assert!(long.size.height > short.size.height * 5.);
    assert!((long.bottom() - short.bottom()).abs() < px(1.));
    assert!(long.bottom() <= panel.bottom());

    // Scrolled up, what is read stays where it is, however the answer grows.
    test.scroll(200., cx);
    let read = test.bounds("answer-growing", cx);
    assert!((read.bottom() - long.bottom() - px(200.)).abs() < px(1.));
    for count in 31..60 {
        test.give(&thread, with_answer(&base, &paragraphs(count)), cx);
    }
    let later = test.bounds("answer-growing", cx);
    assert_eq!(later.top(), read.top());
    assert!(later.size.height > read.size.height);

    // At the end again, it is followed again.
    test.scroll(-100_000., cx);
    test.give(&thread, with_answer(&base, &paragraphs(80)), cx);
    let end = test.bounds("answer-growing", cx);
    assert!((end.bottom() - short.bottom()).abs() < px(1.));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn only_what_is_in_sight_is_drawn(cx: &mut TestAppContext) {
    let items = long_conversation(500);
    let (test, _) = open_items("ui-long", items, cx);
    let count = cx
        .update_window(test.window, |_, window, _| {
            let ids =
                (0..500).map(|ix| SharedString::from(format!("answer-item-{ix}")));
            ids.filter(|id| !window.find_all(id.clone()).is_empty())
                .count()
        })
        .unwrap();
    assert!((1..5).contains(&count), "{count} answers");
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_tool_opens_and_shows_all_only_when_asked(cx: &mut TestAppContext) {
    let items: Vec<_> = every_item().into_iter().take(7).collect();
    let (test, thread) = open_items("ui-tools", items.clone(), cx);
    // Closed, a tool is one row.
    let closed = test.bounds("tool-tool-long", cx);
    assert_eq!(test.count("body", cx), 0);

    test.click("tool-tool-long", cx);
    assert_eq!(test.count("body", cx), 1);
    // It opens down, though it is at the end, which is followed.
    assert_eq!(test.bounds("tool-tool-long", cx).top(), closed.top());
    // The command is short, its output is cut.
    assert_eq!(test.count(("input", 0usize), cx), 0);
    test.click(("output", 0usize), cx);
    assert_eq!(test.count(("output", 0usize), cx), 0);
    test.click(("output", 1usize), cx);
    assert_eq!(test.count(("output", 0usize), cx), 1);
    test.click("tool-tool-long", cx);
    assert_eq!(test.count("body", cx), 0);
    assert_eq!(test.bounds("tool-tool-long", cx).size, closed.size);
    // Closed, the end is in sight and is followed again.
    let growing = |count: usize| with_answer(&items, &"More.\n\n".repeat(count));
    test.give(&thread, growing(40), cx);
    let end = test.bounds("answer-growing", cx).bottom();
    test.give(&thread, growing(80), cx);
    assert_eq!(test.bounds("answer-growing", cx).bottom(), end);
    test.give(&thread, items.clone(), cx);

    // A subagent has its own items inside, and they open too.
    test.click("subagent-subagent", cx);
    assert_eq!(test.count("answer-inside-text", cx), 1);
    test.click("tool-inside-tool", cx);
    assert_eq!(test.count("body", cx), 2);
    test.click("thinking-thinking", cx);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_diagram_that_cannot_be_drawn_shows_its_source(cx: &mut TestAppContext) {
    let items = every_item();
    let ItemContent::Assistant(content) = items[10].content.clone() else {
        panic!("{:?}", items[10]);
    };
    let places: Vec<_> =
        content.match_indices("```mermaid").map(|it| it.0).collect();
    let (test, thread) = open_items("ui-diagram", items[9..11].to_vec(), cx);
    assert_eq!(test.count(("diagram", places[0]), cx), 1);
    assert_eq!(test.count(("diagram-failed", places[1]), cx), 1);

    // While it is written, it is code and nobody tries to draw it.
    let half = &content[..places[0] + 30];
    test.give(&thread, with_answer(&items[9..10], half), cx);
    assert_eq!(test.count(("diagram", places[0]), cx), 0);
    test.give(&thread, with_answer(&items[9..10], &content), cx);
    assert_eq!(test.count(("diagram", places[0]), cx), 1);

    // Formulas, a table and alerts are there too.
    test.give(&thread, items[..8].to_vec(), cx);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_turn_lists_its_files_and_each_opens_its_diff(cx: &mut TestAppContext) {
    let (test, _) = open_items("ui-edits", edited_turn(), cx);
    // Five of the seven are in sight until the user wants all.
    assert_eq!(test.count("edit-end-4", cx), 1);
    assert_eq!(test.count("edit-end-5", cx), 0);
    test.click("all-edits-end", cx);
    assert_eq!(test.count("edit-end-6", cx), 1);
    test.click("all-edits-end", cx);
    assert_eq!(test.count("edit-end-5", cx), 0);

    // The text of this one is not known.
    test.click("edit-end-2", cx);
    assert!(test.read(cx, |state| state.tabs.is_empty()));

    test.click("tool-edit-total", cx);
    let tabs = |cx: &TestAppContext| test.read(cx, |state| state.tabs.clone());
    assert_eq!(tabs(cx)[0].path, "crates/total/src/total.rs");
    assert!(matches!(tabs(cx)[0].kind, TabKind::Edit(_)));
    let patch = |cx: &TestAppContext| {
        test.look(cx, |state, cx| {
            state.active_diff(cx).unwrap().ready().unwrap().text.clone()
        })
    };
    assert!(patch(cx).contains("-    items[1..].iter().sum()"));
    // The world has no such file, so there is no way to it.
    assert_eq!(test.count("open-edited-file", cx), 0);
    // The turn has changed nothing more in it, so it is the same tab.
    test.click("edit-end-0", cx);
    assert_eq!(tabs(cx).len(), 1);
    test.click("edit-end-1", cx);
    assert_eq!(tabs(cx).len(), 2);
    assert!(patch(cx).contains("+fn all_items_count() {}"));
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

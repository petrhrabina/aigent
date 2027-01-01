//! The conversation in the panel of a thread: a streamed answer, following its end, tools, diagrams.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use fake_world::{edited_turn, every_item, long_conversation};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Pixels, ScrollDelta, SharedString, TestAppContext,
    point, px,
};
use thread::{Event, ThreadId, ThreadStatus};
use transcript::{Item, ItemContent, ItemId};
use window::TabKind;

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
        self.give_as(ThreadStatus::Waiting, thread, items, cx);
    }

    fn give_as(
        &self,
        status: ThreadStatus,
        thread: &ThreadId,
        items: Vec<Arc<Item>>,
        cx: &mut TestAppContext,
    ) {
        self.world.give_items(thread, items, status).unwrap();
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
        test.world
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

/// A conversation with an answer that is being written below rows one can open. The glide goes by the
/// clock of the test, so it stands still until that moves.
struct Writing {
    test: Test,
    thread: ThreadId,
    base: Vec<Arc<Item>>,
}

impl Writing {
    fn open(name: &str, cx: &mut TestAppContext) -> Self {
        let base: Vec<_> = (0..40)
            .map(|ix| {
                Arc::new(Item {
                    id: ItemId::new(format!("t{ix}")),
                    time: None,
                    content: ItemContent::Thinking(format!("Thought {ix}")),
                })
            })
            .collect();
        let (test, thread) = open_items(name, base.clone(), cx);
        let writing = Self { test, thread, base };
        writing.write(1, cx);
        writing.write(2, cx);
        writing.frames(60, cx);
        writing
    }

    fn items(&self, lines: usize) -> Vec<Arc<Item>> {
        let lines: Vec<_> = (0..lines).map(|ix| format!("Line {ix}")).collect();
        with_answer(&self.base, &lines.join("\n\n"))
    }

    /// So many lines of the answer have come.
    fn write(&self, lines: usize, cx: &mut TestAppContext) {
        let items = self.items(lines);
        self.test
            .give_as(ThreadStatus::Working, &self.thread, items, cx);
    }

    /// The display draws the window so many times, when it wants to.
    fn frames(&self, count: usize, cx: &mut TestAppContext) {
        for _ in 0..count {
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.update_window(self.test.window, |_, window, cx| {
                window.simulate_next_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    }

    fn top(&self, cx: &mut TestAppContext) -> f32 {
        self.test.bounds("answer-growing", cx).top().as_f32()
    }

    /// The first row that is drawn.
    fn first(&self, cx: &mut TestAppContext) -> String {
        let id = |ix: usize| SharedString::from(format!("thinking-t{ix}"));
        let drawn = (0..40).find(|ix| self.test.count(id(*ix), cx) > 0);
        id(drawn.unwrap()).to_string()
    }
}

#[gpui_kit::test]
fn a_written_answer_glides_to_its_end(cx: &mut TestAppContext) {
    let writing = Writing::open("ui-glide", cx);
    let test = &writing.test;
    let (before, mark) = (writing.top(cx), test.bounds("working", cx));
    let first = writing.first(cx);
    let first_before = test.bounds(&first, cx);

    // Nothing has moved yet but for a few milliseconds, and the rows that the list has left out are
    // still there.
    writing.write(5, cx);
    assert!(
        (writing.top(cx) - before).abs() <= 3.,
        "{}",
        writing.top(cx)
    );
    let moved = test.bounds(&first, cx).top() - first_before.top();
    assert!(moved.abs() <= px(3.), "{moved:?}");
    let mut tops = vec![writing.top(cx)];
    for _ in 0..40 {
        writing.frames(1, cx);
        tops.push(writing.top(cx));
        assert_eq!(test.bounds("working", cx), mark, "it stands still");
    }
    assert!(tops.is_sorted_by(|a, b| a >= b), "{tops:?}");
    let steps = tops.windows(2).map(|it| it[0] - it[1]);
    let most = steps.fold(0., f32::max);
    let all = tops[0] - tops[40];
    assert!(all > 60. && most < all / 5., "{most} of {all}");
    assert_eq!(tops[30], tops[40], "it has settled");
    assert_ne!(writing.first(cx), first);

    // The end of the turn shows the rest at once, and then the window rests.
    writing.write(14, cx);
    writing.frames(3, cx);
    let gliding = writing.top(cx);
    let items = writing.items(14);
    test.give_as(ThreadStatus::Waiting, &writing.thread, items, cx);
    let end = writing.top(cx);
    assert!(end < gliding);
    test.expect_rest(cx);
    assert!((writing.top(cx) - end).abs() < 0.1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_click_hits_what_is_drawn_while_it_glides(cx: &mut TestAppContext) {
    let writing = Writing::open("ui-glide-click", cx);
    let test = &writing.test;
    let height = test.bounds("thinking-t39", cx).size.height.as_f32();
    // Far enough that a row is drawn where another one belongs.
    writing.write(5, cx);
    writing.frames(2, cx);
    let (at, below) = (
        test.bounds("thinking-t38", cx).top(),
        test.bounds("thinking-t39", cx).top(),
    );
    test.click("thinking-t38", cx);
    let (now, grown) = (
        test.bounds("thinking-t38", cx).top(),
        test.bounds("thinking-t39", cx).top(),
    );
    let apart = (grown - now) - (below - at);
    assert!(apart.as_f32() > height / 2., "it is open: {apart:?}");

    test.capture.expect_errors(&[]);
}

/// The list itself does not draw such a row any more.
#[gpui_kit::test]
fn a_row_that_glides_out_of_sight_can_be_clicked(cx: &mut TestAppContext) {
    let writing = Writing::open("ui-glide-above", cx);
    let test = &writing.test;
    let first = writing.first(cx);
    let number: usize = first.trim_start_matches("thinking-t").parse().unwrap();
    // The first one can be cut in half by the top of the panel.
    let second = SharedString::from(format!("thinking-t{}", number + 1));
    let third = format!("thinking-t{}", number + 2);
    writing.write(6, cx);
    let before = (
        test.bounds(&second, cx).top(),
        test.bounds(&third, cx).top(),
    );
    test.click(second.clone(), cx);
    // It is open and stays where the user has opened it, and the one below it is lower.
    let after = (
        test.bounds(&second, cx).top(),
        test.bounds(&third, cx).top(),
    );
    assert!(after.1 - after.0 > before.1 - before.0 + px(10.));
    assert!((after.0 - before.0).abs() < px(1.), "{before:?} {after:?}");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn only_what_is_followed_and_in_sight_glides(cx: &mut TestAppContext) {
    let writing = Writing::open("ui-glide-off", cx);
    let test = &writing.test;
    // At once where it belongs, and there is nothing more to draw for it.
    let is_still = |lines: usize, cx: &mut TestAppContext| {
        writing.write(lines, cx);
        let top = writing.top(cx);
        writing.frames(30, cx);
        (writing.top(cx) - top).abs() < 0.1
    };
    assert!(!is_still(4, cx));

    cx.update(|cx| cx.set_reduce_motion(true));
    assert!(is_still(6, cx));
    cx.update(|cx| cx.set_reduce_motion(false));
    writing.write(7, cx);
    writing.frames(60, cx);

    // Another thread and back: the answer has grown meanwhile.
    let other = test.read_with(cx, |state, cx| state.all_threads(cx)[1].id.clone());
    test.act(cx, |state, cx| state.open_thread(other, cx));
    test.world
        .give_items(&writing.thread, writing.items(10), ThreadStatus::Working)
        .unwrap();
    test.act(cx, |state, cx| {
        state.open_thread(writing.thread.clone(), cx);
    });
    let top = writing.top(cx);
    writing.frames(30, cx);
    assert!((writing.top(cx) - top).abs() < 0.1, "the first drawing");
    // What comes first only says where the end is.
    writing.write(11, cx);
    assert!(!is_still(13, cx));

    // Another workspace and back, where the same conversation is still open.
    let workspaces = test.workspaces(cx);
    let (here, there) = (workspaces[4].clone(), workspaces[1].clone());
    test.act(cx, |state, cx| state.select_workspace(there, cx));
    test.world
        .give_items(&writing.thread, writing.items(15), ThreadStatus::Working)
        .unwrap();
    cx.executor().advance_clock(STEP);
    test.draw(cx);
    test.act(cx, |state, cx| state.select_workspace(here, cx));
    let top = writing.top(cx);
    writing.frames(30, cx);
    assert!((writing.top(cx) - top).abs() < 0.1, "back in the workspace");
    writing.write(16, cx);
    assert!(!is_still(17, cx));

    // Claude does not work.
    for lines in [17, 18, 19] {
        let items = writing.items(lines);
        test.give_as(ThreadStatus::Waiting, &writing.thread, items, cx);
    }
    let top = writing.top(cx);
    writing.frames(30, cx);
    assert!((writing.top(cx) - top).abs() < 0.1, "Claude waits");

    // The user reads what is above.
    writing.write(20, cx);
    writing.write(21, cx);
    test.scroll(60., cx);
    let top = writing.top(cx);
    writing.write(24, cx);
    writing.frames(30, cx);
    assert!((writing.top(cx) - top).abs() < 0.1);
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

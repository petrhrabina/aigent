//! What has to be reached in a small window and with large letters.

use gpui_kit::{Bounds, ElementId, Pixels, VisualTestContext, size};
use serde_json::json;

use super::*;
use crate::claude::World;

impl<B: 'static> Test<B> {
    pub(super) fn resize(&self, width: f32, height: f32, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window, cx)
            .simulate_resize(size(px(width), px(height)));
        self.draw(cx);
    }

    pub(super) fn zoom(&self, zoom: f64, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| {
            let preferences = state.preferences().clone();
            preferences
                .update(cx, |it, cx| it.set("window.zoom", Some(json!(zoom)), cx));
        });
        // The panels learn their sizes from the last frame.
        self.draw(cx);
    }

    fn place_of(
        &self,
        id: impl Into<ElementId>,
        cx: &mut TestAppContext,
    ) -> Bounds<Pixels> {
        cx.update_window(self.window, |_, window, _| window.find(id).bounds())
            .unwrap()
    }

    /// Fails when a part of the element is out of the other one.
    fn expect_inside(
        &self,
        id: impl Into<ElementId>,
        outer: Bounds<Pixels>,
        cx: &mut TestAppContext,
    ) {
        let id = id.into();
        let place = self.place_of(id.clone(), cx);
        assert!(
            place.left() >= outer.left()
                && place.right() <= outer.right()
                && place.top() >= outer.top()
                && place.bottom() <= outer.bottom(),
            "{id:?} is at {place:?}, out of {outer:?}"
        );
    }

    fn whole(&self, cx: &mut TestAppContext) -> Bounds<Pixels> {
        cx.update_window(self.window, |_, window, _| {
            Bounds::new(gpui_kit::Point::default(), window.viewport_size())
        })
        .unwrap()
    }
}

#[gpui_kit::test]
async fn a_question_of_claude_leaves_place_for_the_message(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("sizes-question", cx);
    test.click("new-thread", cx);
    let options: Vec<_> = (0..4)
        .map(|it| json!({ "label": format!("Choice {it}"), "description": "What it does" }))
        .collect();
    let question = json!({
        "question": "Which one?", "header": "Choice", "multiSelect": false, "options": options,
    });
    test.ask_for(
        json!([{ "tool_name": "AskUserQuestion", "input": { "questions": [question] } }]),
        cx,
    )
    .await;
    for (width, height, zoom) in
        [(900., 600., 1.), (800., 500., 1.), (1440., 900., 1.5)]
    {
        test.resize(width, height, cx);
        test.zoom(zoom, cx);
        let panel = test.place_of("thread-panel", cx);
        test.expect_inside("thread-panel", test.whole(cx), cx);
        test.expect_inside("send-answers", panel, cx);
        test.expect_inside("reject", panel, cx);
        test.expect_inside("stop-thread", panel, cx);
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_presets_stay_within_reach(cx: &mut TestAppContext) {
    let test = open("sizes-presets", 0, cx);
    let names = [
        "Daily",
        "Plan",
        "A review of all that has changed since the last release of the application",
        "Fast",
        "Deep",
    ];
    let presets = names.map(|name| {
        format!("[[claude.presets]]\nname = \"{name}\"\nmode = \"acceptEdits\"\n")
    });
    test.write_settings(&presets.concat(), cx);
    test.click("new-thread", cx);
    test.write("A message", cx);
    for (width, height, zoom) in
        [(1440., 900., 1.), (800., 500., 1.), (1440., 900., 1.5)]
    {
        test.resize(width, height, cx);
        test.zoom(zoom, cx);
        let panel = test.place_of("thread-panel", cx);
        for name in names {
            let id = gpui_kit::SharedString::from(format!("preset-{name}"));
            test.expect_inside(id, panel, cx);
        }
        test.expect_inside("choices", panel, cx);
        test.expect_inside("send-message", panel, cx);
        test.expect_inside("ways-to-send", panel, cx);
        let rows = ["choices", "send-message", "ways-to-send"];
        let rows = rows.map(|id| test.place_of(id, cx).center().y);
        assert!(
            rows.iter().all(|it| (*it - rows[0]).abs() < px(4.)),
            "{rows:?}"
        );
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn large_letters_push_nothing_out(cx: &mut TestAppContext) {
    let test = open("sizes-letters", 4, cx);
    for _ in 0..8 {
        test.click("new-thread", cx);
    }
    let thread = test
        .read(cx, |state| state.shown_thread().cloned())
        .unwrap();
    for (width, height, zoom) in
        [(1440., 900., 1.5), (1000., 700., 1.5), (720., 480., 1.)]
    {
        test.resize(width, height, cx);
        test.zoom(zoom, cx);
        test.expect_inside("thread-panel", test.whole(cx), cx);
        let panel = test.place_of("thread-panel", cx);
        test.expect_inside("close-thread-panel", panel, cx);
        let bar = test.place_of("title-bar", cx);
        for id in [
            "toggle-sidebar",
            "add-workspace",
            "open-palette",
            "app-menu",
        ] {
            test.expect_inside(id, bar, cx);
        }
        // Both rows show the selected tab, the tabs of all do not fit.
        let strip = test.place_of("workspace-tabs", cx);
        test.expect_inside("workspace-tabs", bar, cx);
        test.expect_inside(test.workspace_tab("gpui", cx), strip, cx);
        let row = test.place_of("thread-row", cx);
        test.expect_inside("thread-row", test.whole(cx), cx);
        for id in ["root", "thread-tabs", "new-thread"] {
            test.expect_inside(id, row, cx);
        }
        let strip = test.place_of("thread-tabs", cx);
        test.expect_inside(tab_id("thread-tab", &thread), strip, cx);
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_cards_of_the_overview_stay_readable(cx: &mut TestAppContext) {
    let test = open("sizes-cards", 0, cx);
    let thread = test.read_with(cx, |state, cx| state.all_threads(cx)[0].id.clone());
    test.act(cx, |state, cx| state.open_thread(thread, cx));
    test.resize(900., 600., cx);
    for card in ["Projects", "Waiting for you", "Working", "Failed runs"] {
        let place = test.place_of(card, cx);
        assert!(place.size.width >= px(120.), "{card} is at {place:?}");
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_letters_of_a_diff_grow_only_once(cx: &mut TestAppContext) {
    let test = open("sizes-diff", 0, cx);
    test.act(cx, WindowState::open_all_diffs);
    let line = |cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, _| {
            let lines = window.find_all("source");
            f32::from(lines.first().expect("a line is drawn").bounds().size.height)
        })
        .unwrap()
    };
    let plain = line(cx);
    test.zoom(1.5, cx);
    let grown = line(cx) / plain;
    assert!((1.4..1.6).contains(&grown), "{grown} times");
    test.capture.expect_errors(&[]);
}

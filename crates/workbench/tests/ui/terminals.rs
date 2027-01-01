//! The bottom panel with terminals: over the mock, whose shell only pretends, and at the end over the
//! real world with `/bin/sh`.

use std::os::unix::fs::PermissionsExt;

use diagnostics::capture_all_threads;
use gpui_kit::{
    ClipboardItem, CursorHideMode, Keystroke, Pixels, ScrollDelta,
    SystemNotificationResponse, point,
};
use process::Environment;
use terminal::{FakeShell, Frame, Program, Programs};
use window::LocalParts;
use workbench::actions::ShowAbout;
use workspace::Store as _;

use super::real::{Disk, open_again, open_store};
use super::*;

pub(super) const SCREEN: &str = "terminal";

impl<B> Test<B> {
    /// The text in the terminal the user was in last.
    pub(super) fn screen(&self, cx: &TestAppContext) -> String {
        cx.read(|cx| {
            let state = self.state.read(cx);
            let id = state.selected_terminal(cx).expect("a terminal is open");
            let open = state.terminals().unwrap().read(cx).find(id).unwrap();
            open.terminal
                .read(cx)
                .frame()
                .map_or_default(|it| it.text())
        })
    }

    /// The last frame of the terminal the user was in last.
    fn frame(&self, cx: &TestAppContext) -> Arc<Frame> {
        self.look(cx, |state, cx| {
            let id = state.selected_terminal(cx).expect("a terminal is open");
            let open = state.terminals().unwrap().read(cx).find(id).unwrap();
            open.terminal.read(cx).frame().unwrap().clone()
        })
    }

    /// The ids of the terminals of the shown workspace.
    pub(super) fn terminals(&self, cx: &TestAppContext) -> Vec<String> {
        cx.read(|cx| {
            let state = self.state.read(cx);
            let workspace = &state.workspace.as_ref().unwrap().id;
            let terminals = state.terminals().unwrap().read(cx);
            terminals
                .of(workspace)
                .map(|it| it.id.to_string())
                .collect()
        })
    }

    fn last_terminal(&self, cx: &TestAppContext) -> Option<String> {
        cx.read(|cx| {
            let last = self.state.read(cx).selected_terminal(cx);
            last.map(|it| it.to_string())
        })
    }

    pub(super) fn type_line(&self, line: &str, cx: &mut TestAppContext) {
        for key in line.chars() {
            let key = key.to_string();
            self.press(if key == " " { "space" } else { &key }, cx);
        }
        self.press("enter", cx);
    }

    /// A key as the keyboard gives it. `press` draws the whole window before it and after it, so it
    /// cannot say what the key alone has drawn.
    fn key(&self, key: &'static str, cx: &mut TestAppContext) {
        let key = Keystroke::parse(key).unwrap();
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_keystroke(key, cx);
        })
        .unwrap();
        self.settle_terminals(cx);
    }

    /// Where the screens are drawn, from the left and from the top.
    fn places(&self, cx: &mut TestAppContext) -> Vec<[Pixels; 2]> {
        cx.update_window(self.window, |_, window, _| {
            let screens = window.find_all(SCREEN).into_iter();
            let places = screens.map(|it| {
                let origin = it.bounds().origin;
                [origin.x, origin.y]
            });
            let mut places: Vec<_> = places.collect();
            places.sort_unstable();
            places
        })
        .unwrap()
    }
}

impl Test {
    fn shell(&self, index: usize) -> FakeShell {
        self.world.terminals()[index].clone()
    }
}

#[gpui_kit::test]
fn the_panel_opens_a_shell_that_takes_the_keys(cx: &mut TestAppContext) {
    let test = open("terminal-keys", 4, cx);
    assert_eq!(test.terminals(cx), [] as [std::string::String; 0]);
    test.run(ToggleBottom, cx);
    assert_eq!(test.terminals(cx).len(), 1);
    assert_eq!(test.screen(cx), "~/code/ade/gpui main\n$");
    let size = test.shell(0).size();
    assert!(size.columns > 40 && size.lines > 5, "{size:?}");

    test.type_line("git status", cx);
    assert!(test.screen(cx).contains("$ git status\nOn branch main"));

    // What a shell needs goes to it, whatever the key does in the rest of the window.
    drop(test.shell(0).take_written());
    for (key, expected) in [
        ("ctrl-c", "\x03"),
        ("ctrl-r", "\x12"),
        ("ctrl-g", "\x07"),
        ("ctrl--", "\x1f"),
        ("escape", "\x1b"),
        ("tab", "\t"),
        ("shift-tab", "\x1b[Z"),
        ("f7", "\x1b[18~"),
        ("alt-left", "\x1bb"),
        ("cmd-backspace", "\x15"),
        ("up", "\x1b[A"),
    ] {
        test.press(key, cx);
        assert_eq!(test.shell(0).take_written(), expected, "{key}");
    }
    // A program can ask for the other arrows.
    test.shell(0).print("\x1b[?1h");
    test.draw(cx);
    test.press("up", cx);
    assert_eq!(test.shell(0).take_written(), "\x1bOA");

    // The keys of the window work from it, and it gets the focus back from the palette.
    test.press("cmd-shift-p", cx);
    assert_eq!(test.count("palette", cx), 1);
    test.press("escape", cx);
    assert_eq!(test.shell(0).take_written(), "");
    test.press("x", cx);
    assert_eq!(test.shell(0).take_written(), "x");

    // The hidden panel takes no key, those of the window still work.
    test.press("cmd-j", cx);
    assert_eq!(test.count(SCREEN, cx), 0);
    test.press("x", cx);
    assert_eq!(test.shell(0).take_written(), "");
    test.press("cmd-j", cx);
    assert_eq!((test.count(SCREEN, cx), test.terminals(cx).len()), (1, 1));
    test.press("y", cx);
    assert_eq!(test.shell(0).take_written(), "y");
    test.capture.expect_errors(&[]);
}

/// The lag between a key and its letter: each frame that is drawn before the one with the letter makes
/// the letter wait for it.
#[gpui_kit::test]
fn a_key_draws_one_frame_and_the_letter_is_in_it(cx: &mut TestAppContext) {
    let test = open("terminal-key-frames", 4, cx);
    test.run(ToggleBottom, cx);
    let shell = test.shell(0);
    // The first key after the mouse draws the window for itself: what has the focus is seen then.
    test.press("z", cx);
    drop(shell.take_written());
    for (typed, key) in ["a", "b", "c"].into_iter().enumerate() {
        // A real program answers later than the emulator has sent the key.
        shell.hold();
        let before = test.draws.get();
        test.key(key, cx);
        assert_eq!(shell.take_written(), key);
        let drawn = test.draws.get() - before;
        assert_eq!(drawn, 0, "a frame without the letter was drawn after {key}");

        shell.release();
        test.settle_terminals(cx);
        let drawn = test.draws.get() - before;
        assert_eq!(drawn, 1, "the letter {key} did not come with one frame");
        let line = &"$ zabc"[..4 + typed];
        assert!(test.screen(cx).ends_with(line), "{}", test.screen(cx));
    }

    // Nothing more comes of it: the frame that was drawn is the last one.
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

/// The sidebar, the center, the panel of a thread and the terminal beside are as they were, so the window
/// does not build them again with each letter.
#[gpui_kit::test]
fn the_output_of_a_terminal_builds_only_its_screen(cx: &mut TestAppContext) {
    let test = open("terminal-only-built", 4, cx);
    test.act(cx, |state, cx| state.open_file("CLAUDE.md".into(), cx));
    test.click("new-thread", cx);
    test.run(ToggleBottom, cx);
    test.press("cmd-d", cx);
    assert_eq!(test.count(SCREEN, cx), 2);
    assert!(test.read(cx, |state| state.is_thread_open));
    assert!(test.read(cx, |state| !state.is_sidebar_collapsed));
    test.press("z", cx);
    let all = ui::take_built();
    for view in ["sidebar", "document", "thread", "terminal"] {
        assert!(
            all.contains_key(view),
            "{view} is not in the window: {all:?}"
        );
    }

    let only_screen = [("terminal", 1)].into_iter().collect();
    test.key("a", cx);
    assert!(test.screen(cx).ends_with("$ za"), "{}", test.screen(cx));
    assert_eq!(ui::take_built(), only_screen, "after a key");

    // The output of the one beside, where the user is not.
    test.shell(0).print("make: done\r\n");
    test.settle_terminals(cx);
    assert_eq!(ui::take_built(), only_screen, "after an output beside");

    // The page in the center is kept as well as a file.
    test.act(cx, window::WindowState::select_page_tab);
    drop(ui::take_built());
    test.key("b", cx);
    assert_eq!(ui::take_built(), only_screen, "over a page");

    // What is kept is built again with a change of the state, without a draw of the whole window that
    // somebody has asked for.
    test.state.update(cx, window::WindowState::toggle_bottom);
    cx.run_until_parked();
    let built = ui::take_built();
    for view in ["sidebar", "overview", "thread"] {
        assert!(
            built.contains_key(view),
            "{view} was left as it was: {built:?}"
        );
    }
    test.capture.expect_errors(&[]);
}

/// A dialog gives the keys back to where they were, whichever way it is closed, and at once: the next key
/// of the user is not lost.
#[gpui_kit::test]
fn the_keys_come_back_to_the_terminal_after_a_dialog(cx: &mut TestAppContext) {
    let test = open("terminal-after-dialog", 4, cx);
    test.run(ToggleBottom, cx);
    let shell = test.shell(0);
    let close = |way: &'static str, cx: &mut TestAppContext| {
        if way == "escape" {
            test.press(way, cx);
        } else {
            test.click(way, cx);
        }
        drop(shell.take_written());
        test.press("x", cx);
        assert_eq!(shell.take_written(), "x", "right after {way}");
        // The kit looks after the focus once more when the dialog has faded.
        cx.executor().advance_clock(Duration::from_secs(1));
        test.draw(cx);
        test.press("y", cx);
        assert_eq!(shell.take_written(), "y", "a while after {way}");
    };

    for way in ["ok", "escape"] {
        test.run(ShowAbout, cx);
        assert_eq!(test.count("ok", cx), 1, "About is not open");
        close(way, cx);
        assert_eq!(test.count("ok", cx), 0, "About is open after {way}");
    }
    for way in ["cancel-form", "close", "escape"] {
        let state = test.state.clone();
        cx.update_window(test.window, |_, window, cx| {
            project_view::new_project(state, window, cx);
        })
        .unwrap();
        test.draw(cx);
        assert_eq!(test.count("submit-form", cx), 1, "the form is not open");
        close(way, cx);
        assert_eq!(
            test.count("submit-form", cx),
            0,
            "the form is open after {way}"
        );
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn terminals_have_tabs_and_splits(cx: &mut TestAppContext) {
    let test = open("terminal-splits", 4, cx);
    test.run(ToggleBottom, cx);
    // A new tab is over the first one.
    test.press("cmd-t", cx);
    assert_eq!(test.terminals(cx), ["1", "2"]);
    assert_eq!(test.count(SCREEN, cx), 1);

    // To the right, and below that one.
    test.press("cmd-d", cx);
    let [[left, top], [right, same]] = test.places(cx)[..] else {
        panic!("{:?}", test.places(cx));
    };
    assert!(left + px(100.) < right && top == same);
    test.press("cmd-shift-d", cx);
    let places = test.places(cx);
    assert_eq!(places.len(), 3);
    assert!(places[1][0] == places[2][0] && places[1][1] + px(20.) < places[2][1]);
    // The narrower shells know of it.
    assert!(test.shell(2).size().columns < test.shell(0).size().columns);

    // The focus goes around, and the keys go where it is.
    assert_eq!(test.last_terminal(cx).as_deref(), Some("4"));
    for expected in ["1", "2", "3", "4"] {
        test.press("cmd-shift-]", cx);
        assert_eq!(test.last_terminal(cx).as_deref(), Some(expected));
    }
    test.press("ctrl-shift-tab", cx);
    drop(test.shell(2).take_written());
    test.press("z", cx);
    assert_eq!(test.shell(2).take_written(), "z");

    // Closing takes the split with it, by the key and by the button.
    test.press("cmd-w", cx);
    assert_eq!(test.terminals(cx), ["1", "2", "4"]);
    assert!(test.shell(2).is_closed() && !test.shell(3).is_closed());
    assert_eq!(test.count(SCREEN, cx), 2);
    test.click("close-terminal-4", cx);
    assert_eq!(test.count(SCREEN, cx), 1);
    test.click("close-terminal-1", cx);
    // After the last one the panel closes.
    test.click("close-terminal-2", cx);
    assert_eq!(test.terminals(cx), [] as [std::string::String; 0]);
    assert!(!test.read(cx, |state| state.is_bottom_open));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_buttons_of_a_group_are_about_its_terminal(cx: &mut TestAppContext) {
    let test = open("terminal-buttons", 4, cx);
    test.run(ToggleBottom, cx);
    test.click("split-terminal-right", cx);
    assert_eq!(test.count(SCREEN, cx), 2);
    // Those of the left group, the focus is in the right one.
    let mut visual = VisualTestContext::from_window(test.window, cx);
    let place = visual.update(|window, _| {
        let mut buttons = window.find_all("split-terminal-down");
        buttons.sort_by_key(|it| it.bounds().origin.x);
        buttons[0].bounds().center()
    });
    visual.simulate_click(place, Modifiers::default());
    test.draw(cx);
    let places = test.places(cx);
    assert_eq!(places.len(), 3);
    assert_eq!(places[0][0], places[1][0], "the left one is split");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_tab_moves_to_another_group(cx: &mut TestAppContext) {
    let test = open("terminal-drag", 4, cx);
    test.run(ToggleBottom, cx);
    test.press("cmd-t", cx);
    test.press("cmd-d", cx);
    let drag = |from: &str, to: &str, cx: &mut TestAppContext| {
        let (from, to) = (from.to_string(), to.to_string());
        cx.update_window(test.window, |_, window, cx| {
            // Beside the button, on the name.
            let from = window.find(from).bounds();
            let from = point(from.left() - px(12.), from.center().y);
            let to = window.find(to).bounds();
            let to = point(to.left() - px(12.), to.center().y);
            window.drag(from, to, cx);
        })
        .unwrap();
        test.draw(cx);
    };
    // The second one goes next to the third one, the first one stays alone.
    drag("close-terminal-2", "close-terminal-3", cx);
    assert_eq!(test.count(SCREEN, cx), 2);
    let left = |id: &str, cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, _| {
            f32::from(window.find(id.to_string()).bounds().left())
        })
        .unwrap()
    };
    let [one, two, three] =
        ["1", "2", "3"].map(|id| left(&format!("close-terminal-{id}"), cx));
    assert!(
        one + 200. < two && one + 200. < three,
        "{one} {two} {three}"
    );
    // Without the first one there is only one group.
    test.click("close-terminal-1", cx);
    assert_eq!(test.count(SCREEN, cx), 1);
    assert_eq!(test.terminals(cx), ["2", "3"]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn closing_asks_only_when_a_program_runs(cx: &mut TestAppContext) {
    let test = open("terminal-question", 4, cx);
    test.run(ToggleBottom, cx);
    test.press("cmd-t", cx);
    test.type_line("sleep 100", cx);
    test.press("cmd-w", cx);
    assert_eq!(test.count_label("Stop sleep and close?", cx), 1);
    test.click("cancel-close", cx);
    assert_eq!(test.terminals(cx), ["1", "2"]);

    // Another workspace leaves it alone, the end of the window does not.
    let [gpui, other] = [4, 0].map(|index| test.workspaces(cx)[index].clone());
    test.act(cx, |state, cx| state.select_workspace(other, cx));
    assert!(test.read(cx, |state| state.question.is_none()));
    assert!(!test.shell(1).is_closed());
    let close = |cx: &mut TestAppContext| {
        test.state.update(cx, window::WindowState::close_window)
    };
    assert!(!close(cx));
    test.draw(cx);
    let asked = test.read(cx, |state| {
        let question = state.question.as_ref().unwrap();
        question.programs.iter().map(|it| it.name.clone()).collect()
    });
    let asked: Vec<String> = asked;
    assert_eq!(asked, ["sleep"]);
    test.click("cancel-close", cx);

    // It is there after the return, and once it has ended nothing asks.
    test.act(cx, |state, cx| state.select_workspace(gpui.clone(), cx));
    assert_eq!(test.last_terminal(cx).as_deref(), Some("2"));
    assert!(test.screen(cx).contains("sleep 100"));
    test.act(cx, |state, cx| state.remove_workspace(gpui.id.clone(), cx));
    test.click("end-threads", cx);
    assert!(test.shell(0).is_closed() && test.shell(1).is_closed());
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_shell_that_ends_closes_and_a_task_stays_with_its_code(cx: &mut TestAppContext) {
    let test = open("terminal-end", 0, cx);
    test.run(ToggleBottom, cx);
    test.act(cx, |state, cx| state.run_task("build".into(), cx));
    assert_eq!(test.terminals(cx), ["1", "2"]);
    assert_eq!(test.count_label("task build", cx), 1);
    assert_eq!(test.count_label("Done, exit code 0", cx), 1);
    assert!(test.screen(cx).contains("done in 0.0s"));

    // A shell the user has written to has ended because they wanted it.
    test.press("cmd-shift-[", cx);
    test.click(SCREEN, cx);
    test.type_line("exit 1", cx);
    assert_eq!(test.terminals(cx), ["2"]);

    // One that ends by itself says so.
    test.run(terminal_view::NewTerminal, cx);
    test.shell(2).print("the profile is broken\r\n");
    test.shell(2).end(Some(1));
    test.draw(cx);
    assert_eq!(test.terminals(cx), ["2", "3"]);
    assert_eq!(test.count_label("Failed, exit code 1", cx), 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_terminals_stand_the_same_after_a_restart(cx: &mut TestAppContext) {
    let test = open("terminal-restart", 0, cx);
    test.run(ToggleBottom, cx);
    test.press("cmd-t", cx);
    test.press("cmd-d", cx);
    // A task does not run again by itself.
    test.act(cx, |state, cx| state.run_task("build".into(), cx));
    let folder = test.shell(0).folder();
    let places = test.places(cx);
    assert_eq!(places.len(), 2);
    test.act(cx, |state, cx| state.save_waiting(cx).detach());
    assert!((0..4).all(|index| test.shell(index).is_closed()));

    let Test {
        capture,
        world,
        state,
        window,
        ..
    } = test;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(state);
    cx.run_until_parked();
    let test = open_over(capture, world.clone(), world.parts(), cx);
    assert_eq!(test.terminals(cx).len(), 3);
    assert_eq!(test.places(cx), places);
    // A shell starts when it is seen, the first tab of the left group is not.
    assert_eq!(test.world.terminals().len(), 6);
    assert_eq!(test.shell(4).folder(), folder);
    assert!(test.screen(cx).ends_with('$'));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_hidden_terminal_takes_its_output_and_draws_nothing(cx: &mut TestAppContext) {
    let test = open("terminal-hidden", 4, cx);
    test.run(ToggleBottom, cx);
    test.press("cmd-t", cx);
    test.expect_rest(cx);
    let draws = |cx: &mut TestAppContext| {
        test.settle_terminals(cx);
        test.draws.get()
    };
    let before = draws(cx);
    for line in 0..50 {
        test.shell(0).print(&format!("hidden {line}\r\n"));
        test.settle_terminals(cx);
    }
    assert_eq!(draws(cx), before, "the tab is not selected");
    assert_eq!(test.shell(0).waiting(), 0, "all of it was taken");
    test.shell(1).print("seen");
    assert_eq!(draws(cx), before + 1);

    test.run(ToggleBottom, cx);
    test.expect_rest(cx);
    let before = draws(cx);
    test.shell(1).print("not seen");
    assert_eq!(draws(cx), before, "the panel is closed");
    test.run(ToggleBottom, cx);
    test.press("cmd-shift-[", cx);
    assert!(test.screen(cx).contains("hidden 49"));
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_text_is_selected_copied_and_pasted(cx: &mut TestAppContext) {
    let test = open("terminal-selection", 4, cx);
    test.run(ToggleBottom, cx);
    test.shell(0)
        .print("\x1b[2J\x1b[Hfirst word\r\nsecond line\r\n");
    test.draw(cx);
    let clicked = |count: usize, cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, cx| {
            // In the first word of the first line.
            let options = gpui_kit::test::ClickOptions::new()
                .with_offset(point(px(20.), px(10.)))
                .with_count(count);
            window.click_with_options(SCREEN, options, cx);
        })
        .unwrap();
        test.draw(cx);
        test.press("cmd-c", cx);
        cx.read_from_clipboard().and_then(|it| it.text())
    };
    assert_eq!(clicked(2, cx).as_deref(), Some("first"));
    assert_eq!(clicked(3, cx).as_deref(), Some("first word"));
    // Nothing is selected by one click, and the copy leaves the clipboard alone.
    assert_eq!(clicked(1, cx).as_deref(), Some("first word"));

    cx.update_window(test.window, |_, window, cx| {
        let place = window.find(SCREEN).bounds();
        let from = point(place.left() + px(2.), place.top() + px(10.));
        let to = point(place.right() - px(9.), place.top() + px(28.));
        window.drag(from, to, cx);
    })
    .unwrap();
    test.draw(cx);
    test.press("cmd-c", cx);
    let copied = cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.as_deref(), Some("first word\nsecond line"));

    drop(test.shell(0).take_written());
    // A line of it would be run at once, so the user is asked. The escape does not come to the program.
    cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo\x1b[201~".into()));
    test.press("cmd-v", cx);
    assert_eq!(test.count_label("Paste this text?", cx), 1);
    assert_eq!(test.shell(0).take_written(), "");
    test.press("enter", cx);
    assert_eq!(test.shell(0).take_written(), "one\rtwo [201~");
    // The keys are of the terminal again, also while the question fades.
    test.press("x", cx);
    assert_eq!(test.shell(0).take_written(), "x");
    // A program that knows a pasted text gets it whole, unless it has the end of it inside.
    test.shell(0).print("\x1b[?2004h");
    test.draw(cx);
    test.press("cmd-v", cx);
    test.press("enter", cx);
    assert_eq!(
        test.shell(0).take_written(),
        "\x1b[200~one\ntwo [201~\x1b[201~"
    );
    cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));
    test.press("cmd-v", cx);
    assert_eq!(test.shell(0).take_written(), "\x1b[200~one\ntwo\x1b[201~");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_wheel_moves_the_history_or_a_program_with_the_whole_screen(
    cx: &mut TestAppContext,
) {
    let test = open("terminal-wheel", 4, cx);
    test.run(ToggleBottom, cx);
    for line in 0..200 {
        test.shell(0).print(&format!("line {line}\r\n"));
    }
    test.draw(cx);
    let wheel = |lines: f32, cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, cx| {
            window.scroll(SCREEN, ScrollDelta::Lines(point(0., lines)), cx);
        })
        .unwrap();
        test.draw(cx);
    };
    assert!(test.screen(cx).ends_with("line 199"));
    wheel(5., cx);
    assert!(test.screen(cx).ends_with("line 185"), "{}", test.screen(cx));
    // New lines do not move what is read, a key goes back to the end.
    test.shell(0).print("line 200\r\n");
    test.draw(cx);
    assert!(test.screen(cx).ends_with("line 185"));
    test.press("shift-end", cx);
    assert!(test.screen(cx).ends_with("line 200"));
    test.press("shift-home", cx);
    assert!(test.screen(cx).starts_with("~/code"));
    test.press("a", cx);
    assert!(test.screen(cx).ends_with("200\na"));

    drop(test.shell(0).take_written());
    test.shell(0).print("\x1b[?1049h");
    test.draw(cx);
    wheel(-3., cx);
    assert_eq!(test.shell(0).take_written(), "\x1b[B".repeat(9));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn control_and_an_arrow_split_to_that_side(cx: &mut TestAppContext) {
    let test = open("terminal-sides", 4, cx);
    test.run(ToggleBottom, cx);
    test.press("a", cx);
    test.press("ctrl-right", cx);
    test.press("b", cx);
    test.press("ctrl-up", cx);
    test.press("c", cx);
    test.press("ctrl-left", cx);
    test.press("d", cx);
    let written = (0..4).map(|at| test.shell(at).take_written());
    assert_eq!(written.collect::<Vec<_>>(), ["a", "b", "c", "d"]);
    // d and c above b, all of them to the right from a.
    let places = test.places(cx);
    let [a, d, b, c] = places[..] else {
        panic!("{places:?}");
    };
    assert!(a[0] < d[0] && d[0] == b[0] && d[0] < c[0], "{places:?}");
    assert!(d[1] == c[1] && d[1] < b[1], "{places:?}");
    // The user is in d.
    assert_eq!(test.last_terminal(cx).as_deref(), Some("4"));
    test.press("ctrl-down", cx);
    assert_eq!(test.count(SCREEN, cx), 5);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_line_between_splits_moves_by_a_key(cx: &mut TestAppContext) {
    let test = open("terminal-resize", 4, cx);
    test.run(ToggleBottom, cx);
    test.press("cmd-d", cx);
    test.expect_rest(cx);
    let middle = |cx: &mut TestAppContext| test.places(cx)[1][0];
    let before = middle(cx);
    test.press("ctrl-shift-left", cx);
    test.press("ctrl-shift-left", cx);
    assert_eq!(middle(cx), before - px(20.));
    test.press("ctrl-shift-right", cx);
    assert_eq!(middle(cx), before - px(10.));
    // No line lies across this side.
    test.press("ctrl-shift-up", cx);
    assert_eq!(middle(cx), before - px(10.));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_zoomed_split_is_alone_until_another_one_is_chosen(cx: &mut TestAppContext) {
    let test = open("terminal-zoom", 4, cx);
    test.run(ToggleBottom, cx);
    test.press("cmd-d", cx);
    test.press("cmd-shift-enter", cx);
    assert_eq!(test.count(SCREEN, cx), 1);
    drop(test.shell(1).take_written());
    test.press("x", cx);
    assert_eq!(test.shell(1).take_written(), "x");
    test.press("cmd-shift-]", cx);
    assert_eq!(test.count(SCREEN, cx), 2);
    test.press("cmd-shift-enter", cx);
    assert_eq!(test.count(SCREEN, cx), 1);
    test.press("cmd-shift-enter", cx);
    assert_eq!(test.count(SCREEN, cx), 2);
    // It goes away with the one that is closed.
    test.press("cmd-shift-enter", cx);
    test.press("cmd-w", cx);
    assert_eq!(test.count(SCREEN, cx), 1);
    test.press("ctrl-right", cx);
    assert_eq!(test.count(SCREEN, cx), 2);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_text_is_found_and_the_history_goes_to_it(cx: &mut TestAppContext) {
    let test = open("terminal-search", 4, cx);
    test.run(ToggleBottom, cx);
    test.shell(0).print("needle\r\n");
    for line in 0..200 {
        test.shell(0).print(&format!("line {line}\r\n"));
    }
    test.shell(0).print("needle\r\n");
    test.draw(cx);
    let found = |cx: &TestAppContext| test.frame(cx).marks.search;
    test.press("cmd-f", cx);
    test.write("NEEDLE", cx);
    assert_eq!(found(cx), Some((0, 2)));
    test.press("enter", cx);
    assert_eq!(found(cx), Some((1, 2)));
    assert_eq!(test.count_label("1/2", cx), 1);
    test.press("cmd-g", cx);
    assert_eq!(found(cx), Some((2, 2)));
    assert!(test.screen(cx).contains("needle\nline 0\n"));
    test.press("cmd-shift-g", cx);
    assert_eq!(found(cx), Some((1, 2)));
    drop(test.shell(0).take_written());
    test.press("escape", cx);
    assert_eq!((found(cx), test.count("terminal-search", cx)), (None, 0));
    // The keys are of the program again.
    test.press("escape", cx);
    test.press("x", cx);
    assert_eq!(test.shell(0).take_written(), "\x1bx");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_tabulator_is_of_the_program(cx: &mut TestAppContext) {
    // The kit moves the focus with it.
    let test = open("terminal-tabulator", 4, cx);
    test.run(ToggleBottom, cx);
    drop(test.shell(0).take_written());
    for key in ["a", "tab", "b", "shift-tab", "c"] {
        test.press(key, cx);
    }
    assert_eq!(test.shell(0).take_written(), "a\tb\x1b[Zc");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn all_is_selected_and_the_screen_is_cleared(cx: &mut TestAppContext) {
    let test = open("terminal-all", 4, cx);
    test.run(ToggleBottom, cx);
    test.shell(0).print("\x1b[2J\x1b[Hfirst\r\nsecond");
    test.draw(cx);
    test.press("cmd-a", cx);
    test.press("cmd-c", cx);
    let copied = |cx: &TestAppContext| {
        cx.read_from_clipboard().and_then(|it| it.text()).unwrap()
    };
    assert_eq!(copied(cx), "first\nsecond");
    // The end of a selection is moved by the arrows, and without one they are of the program.
    test.press("shift-left", cx);
    test.press("cmd-c", cx);
    assert_eq!(copied(cx), "first\nsecon");
    drop(test.shell(0).take_written());
    test.press("x", cx);
    test.press("shift-left", cx);
    assert_eq!(test.shell(0).take_written(), "x\x1b[1;2D");
    test.press("cmd-k", cx);
    assert_eq!(test.screen(cx), "");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_bell_is_in_the_title_until_the_user_comes(cx: &mut TestAppContext) {
    let test = open("terminal-bell", 4, cx);
    // The bell waits also for a window in which the user is not.
    cx.update_window(test.window, |_, window, _| window.activate_window())
        .unwrap();
    test.run(ToggleBottom, cx);
    test.press("cmd-t", cx);
    test.shell(0).print("\x07");
    test.draw(cx);
    assert_eq!(test.count_label("🔔 gpui", cx), 1);
    test.press("cmd-shift-[", cx);
    assert_eq!(test.count_label("🔔 gpui", cx), 0);
    test.capture.expect_errors(&[]);
}

/// Notifications of macOS, by the platform of GPUI for tests.
impl Test {
    /// The window with one terminal in which the user is.
    fn open_for_notices(name: &str, cx: &mut TestAppContext) -> Self {
        // It takes none without the name of the application.
        cx.update(|cx| cx.set_app_identity("test", "Aigent"));
        let test = open(name, 4, cx);
        test.come_back(cx);
        test.run(ToggleBottom, cx);
        test
    }

    fn come_back(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, _| window.activate_window())
            .unwrap();
        self.draw(cx);
    }

    /// Goes to another application.
    fn go_away(&self, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window, cx).deactivate_window();
        self.draw(cx);
    }

    /// A command that takes so long, as the integration of a shell marks it.
    fn run_marked(
        &self,
        shell: usize,
        code: i32,
        seconds: u64,
        cx: &mut TestAppContext,
    ) {
        self.shell(shell).print("\x1b]133;C\x07secret output\r\n");
        self.draw(cx);
        cx.executor().advance_clock(Duration::from_secs(seconds));
        self.shell(shell).print(&format!("\x1b]133;D;{code}\x07"));
        self.draw(cx);
    }
}

/// The titles and the texts of all that were sent.
fn sent(cx: &TestAppContext) -> Vec<(String, String)> {
    let shown = cx.shown_system_notifications().into_iter();
    shown
        .map(|it| (it.title.to_string(), it.body.to_string()))
        .collect()
}

fn pair(title: &str, body: &str) -> (String, String) {
    (title.to_string(), body.to_string())
}

#[gpui_kit::test]
fn a_long_command_tells_of_its_end_where_the_user_is_not(cx: &mut TestAppContext) {
    let test = Test::open_for_notices("notice-command", cx);
    test.run_marked(0, 0, 60, cx);
    assert_eq!(sent(cx), [], "the user is in it");

    // The title of a shell can have the command in it.
    test.shell(0).print("\x1b]2;deploy --password x\x07");
    test.go_away(cx);
    test.run_marked(0, 0, 9, cx);
    assert_eq!(sent(cx), [], "it was short");
    test.run_marked(0, 0, 10, cx);
    let mut all = vec![pair("gpui", "Done in 10.0s")];
    assert_eq!(sent(cx), all, "the window is not active");
    test.come_back(cx);
    test.run_marked(0, 0, 60, cx);
    assert_eq!(sent(cx), all, "the user is back");

    test.press("cmd-d", cx);
    test.run_marked(0, 2, 126, cx);
    all.push(pair("gpui", "Failed in 2m 6s, exit code 2"));
    assert_eq!(sent(cx), all, "the user is in the one beside");
    test.run_marked(1, 0, 60, cx);
    assert_eq!(sent(cx), all);

    test.run(ToggleBottom, cx);
    test.run_marked(1, 0, 60, cx);
    all.push(pair("gpui", "Done in 1m 0s"));
    assert_eq!(sent(cx), all, "the panel is hidden");

    test.world
        .write_settings("[terminal]\nnotify-after-seconds = 0\n");
    test.draw(cx);
    test.run_marked(1, 0, 600, cx);
    assert_eq!(sent(cx), all, "they are turned off");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_long_task_and_a_program_that_asks_send_a_notification(cx: &mut TestAppContext) {
    let test = Test::open_for_notices("notice-task", cx);
    test.act(cx, |state, cx| state.run_task("run".into(), cx));
    test.go_away(cx);
    // This one is done at once.
    test.act(cx, |state, cx| state.run_task("build".into(), cx));
    cx.executor().advance_clock(Duration::from_secs(30));
    test.shell(1).end(Some(1));
    test.draw(cx);
    let task = pair("task run", "Failed in 30.0s, exit code 1");
    assert_eq!(sent(cx), std::slice::from_ref(&task));

    // What a program asks for is up to it, whatever is set for the others.
    test.world
        .write_settings("[terminal]\nnotify-after-seconds = 0\n");
    test.shell(0).print("\x1b]9;it is ready\x07");
    test.draw(cx);
    test.shell(0).print("\x1b]777;notify;Claude;needs you\x07");
    test.draw(cx);
    let asked = [
        task,
        pair("gpui", "it is ready"),
        pair("gpui", "Claude\nneeds you"),
    ];
    assert_eq!(sent(cx), asked);
    // The last one of a terminal takes the place of those before.
    assert_eq!(cx.delivered_system_notifications().len(), 2);

    test.come_back(cx);
    test.press("cmd-shift-]", cx);
    assert_eq!(test.last_terminal(cx).as_deref(), Some("1"));
    test.shell(0).print("\x1b]9;again\x07");
    test.draw(cx);
    assert_eq!(sent(cx), asked, "the user is in it");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_click_on_a_notification_goes_to_its_terminal(cx: &mut TestAppContext) {
    let test = Test::open_for_notices("notice-click", cx);
    test.press("cmd-t", cx);
    test.shell(0).print("\x1b]9;it is ready\x07");
    test.draw(cx);
    let tag = cx.shown_system_notifications()[0].tag.clone();
    let click = |tag: gpui_kit::SharedString, cx: &mut TestAppContext| {
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag,
            action_id: None,
        });
        test.draw(cx);
    };
    let workspace = |cx: &TestAppContext| {
        test.read(cx, |state| state.workspace.as_ref().unwrap().name.clone())
    };
    let name = workspace(cx);

    // From another workspace, with the panel hidden and from another application.
    test.run(ToggleBottom, cx);
    test.act(cx, |state, cx| {
        let other = state.workspaces(cx).items()[0].clone();
        state.select_workspace(other, cx);
    });
    test.go_away(cx);
    assert_ne!(workspace(cx), name);
    click(tag.clone(), cx);
    assert_eq!(workspace(cx), name);
    assert_eq!(test.last_terminal(cx).as_deref(), Some("1"));
    drop(test.shell(0).take_written());
    test.press("x", cx);
    assert_eq!(test.shell(0).take_written(), "x", "the keys go to it");
    let is_active = cx
        .update_window(test.window, |_, window, _| window.is_window_active())
        .unwrap();
    assert!(is_active);

    // One of an earlier run, and one whose terminal is closed, only bring the window.
    test.press("cmd-shift-]", cx);
    click("1-terminal-1".into(), cx);
    assert_eq!(test.last_terminal(cx).as_deref(), Some("2"));
    test.click("close-terminal-1", cx);
    click(tag, cx);
    assert_eq!(test.terminals(cx), ["2"]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_change_of_the_settings_is_seen_in_an_open_terminal(cx: &mut TestAppContext) {
    let test = open("terminal-settings", 4, cx);
    test.run(ToggleBottom, cx);
    let rgb = |color: &str| {
        let color: ::settings::Color = color.parse().unwrap();
        (color.red, color.green, color.blue)
    };
    let look = |cx: &TestAppContext| {
        let frame = test.frame(cx);
        let color = frame.background;
        let cursor = frame.cursor.as_ref().unwrap();
        ((color.r, color.g, color.b), cursor.does_blink)
    };
    assert_eq!(look(cx), (rgb("#292C33"), false));
    assert_ne!(
        cx.read(gpui_kit::App::cursor_hide_mode),
        CursorHideMode::Never
    );
    let size = test.shell(0).size();
    test.world.write_settings(
        "[terminal]\nbackground = \"#102030\"\ncursor-blink = true\nfont-size = 26\n\
         hide-mouse-while-typing = false\ncursor-color = \"red\"\n",
    );
    test.draw(cx);
    assert_eq!(look(cx), (rgb("#102030"), true));
    assert_eq!(
        cx.read(gpui_kit::App::cursor_hide_mode),
        CursorHideMode::Never
    );
    assert!(test.shell(0).size().columns < size.columns);
    let mistakes = test.look(cx, |it, cx| {
        let mistakes = it.preferences().read(cx).mistakes();
        mistakes["settings.toml"].clone()
    });
    assert_eq!(
        mistakes,
        ["line 6: terminal.cursor-color has to be a colour as \"#292C33\""]
    );
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_program_gets_its_answers_and_names_its_tab(cx: &mut TestAppContext) {
    let test = open("terminal-answers", 4, cx);
    test.run(ToggleBottom, cx);
    // The tab of the terminal has the name of the folder, as that of the workspace has.
    assert_eq!(test.count_label("gpui", cx), 2);
    drop(test.shell(0).take_written());
    // Where the cursor is, and which background the window has.
    test.shell(0)
        .print("\x1b[6n\x1b]11;?\x07\x1b]0;my editor\x07");
    test.draw(cx);
    let written = test.shell(0).take_written();
    assert!(written.starts_with("\x1b[2;3R\x1b]11;rgb:"), "{written:?}");
    assert_eq!(test.count_label("my editor", cx), 1);
    assert_eq!(test.count_label("gpui", cx), 1);

    // What a program holds back is shown after a while, though it never says so.
    test.shell(0).print("\x1b[?2026hheld");
    test.draw(cx);
    assert!(!test.screen(cx).contains("held"));
    // The emulator has a real clock.
    let started = std::time::Instant::now();
    while !test.screen(cx).contains("held") {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
        test.draw(cx);
    }

    // It is told of the focus when it wants to be.
    cx.update_window(test.window, |_, window, _| window.activate_window())
        .unwrap();
    // The window tells of its own focus with the next frame, and the program asks only after that.
    test.draw(cx);
    test.shell(0).print("\x1b[?1004h");
    test.draw(cx);
    test.press("cmd-shift-p", cx);
    assert_eq!(test.shell(0).take_written(), "\x1b[O");
    test.press("escape", cx);
    assert_eq!(test.shell(0).take_written(), "\x1b[I");
    test.capture.expect_errors(&[]);
}

/// A shell that reads no file of the user, and a program in place of `task`.
pub(super) fn shell(disk: &Disk, script: &str) -> (Programs, Environment) {
    let folder = disk.folder("programs", &[]);
    let task = folder.join("task");
    fs::write(&task, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&task, fs::Permissions::from_mode(0o755)).unwrap();
    let home = folder.display().to_string();
    let environment = [
        ("PS1", "ready> "),
        ("ENV", ""),
        ("HISTFILE", ""),
        ("HOME", &home),
    ];
    let programs = Programs {
        shell: Program {
            path: "/bin/sh".into(),
            arguments: Vec::new(),
        },
        task: task.display().to_string(),
        ghostty: None,
    };
    let environment = environment.map(|(name, value)| (name.into(), value.into()));
    (programs, Environment::with(environment))
}

#[gpui_kit::test]
async fn a_real_shell_runs_and_comes_back_in_its_folder(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["src/main.rs", "Taskfile.yml"]);
    let list = r#"{"tasks":[{"name":"lint","desc":"Look for mistakes"}]}"#;
    let script = format!(
        "case $1 in --list) echo '{list}';; *) echo \"$1 found one\"; exit 3;; esac"
    );
    let shell = shell(&disk, &script);
    let world = LocalParts::in_environment(open_store(), shell.1.clone())
        .with_programs(shell.0.clone());
    world.workspaces().add(&cwd).unwrap();
    let test = open_again(capture_all_threads("terminal-real"), world, cx);
    test.run(ToggleBottom, cx);
    wait_for_text(&test, "ready>", cx).await;
    test.type_line("cd src; echo in $PWD", cx);
    wait_for_text(&test, "/app/src", cx).await;

    // The tasks are those that the program lists.
    let tasks = test.look(cx, |state, cx| state.tasks(cx).to_vec());
    assert_eq!(tasks[0].name, "lint");
    test.act(cx, |state, cx| state.run_task("lint".into(), cx));
    test.wait_for(cx, |window, _| {
        window.try_find_by_label("Failed, exit code 3").is_some()
    })
    .await;
    assert!(test.screen(cx).contains("lint found one"));

    test.act(cx, |state, cx| state.save_waiting(cx).detach());
    let Test {
        capture,
        world,
        state,
        window,
        ..
    } = test;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(state);
    cx.run_until_parked();
    drop(world);

    let world = LocalParts::in_environment(open_store(), shell.1.clone())
        .with_programs(shell.0.clone());
    let test = open_again(capture, world, cx);
    assert_eq!(test.terminals(cx).len(), 1, "the task is not there");
    wait_for_text(&test, "ready>", cx).await;
    test.click(SCREEN, cx);
    test.type_line("pwd", cx);
    wait_for_text(&test, "/app/src", cx).await;
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_path_that_a_program_has_written_opens_at_its_line(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &[]);
    fs::create_dir(cwd.join("src")).unwrap();
    fs::write(cwd.join("src/main.rs"), "one\ntwo\nthree\n").unwrap();
    let elsewhere = disk.folder("elsewhere", &["b.txt"]).join("b.txt");
    let elsewhere = fs::canonicalize(elsewhere).unwrap();
    let (programs, environment) = shell(&disk, "");
    // Relative to the folder where the shell is, and in the second line one out of the workspace.
    let say = format!(
        "printf '\\033[2J\\033[Hmain.rs:3:2 wrong\\n%s:1\\n' {}",
        elsewhere.display()
    );
    let home = std::path::Path::new(&programs.task).parent().unwrap();
    fs::write(home.join("say"), say).unwrap();
    let world = LocalParts::in_environment(open_store(), environment)
        .with_programs(programs);
    world.workspaces().add(&cwd).unwrap();
    let test = open_again(capture_all_threads("terminal-path"), world, cx);
    test.run(ToggleBottom, cx);
    wait_for_text(&test, "ready>", cx).await;
    test.type_line("cd src; sh $HOME/say", cx);
    wait_for_text(&test, "main.rs:3:2 wrong", cx).await;
    wait_for_text(&test, "ready>", cx).await;

    let click = |line: f32, modifiers: Modifiers, cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, cx| {
            let options = gpui_kit::test::ClickOptions::new()
                .with_offset(point(px(20.), px(10. + 18. * line)))
                .with_modifiers(modifiers);
            window.click_with_options(SCREEN, options, cx);
        })
        .unwrap();
        test.draw(cx);
        test.read(cx, |state| {
            let tab = state.active_tab();
            tab.map(|it| (it.cwd.clone(), it.path.clone()))
        })
    };
    assert_eq!(click(0., Modifiers::default(), cx), None);
    let app = fs::canonicalize(&cwd).unwrap();
    let main = Some((app.clone(), "src/main.rs".to_string()));
    assert_eq!(click(0., Modifiers::command(), cx), main);
    let caret = test.look(cx, |state, cx| {
        let file = state.active_file(cx).unwrap();
        file.document.ready().unwrap().read(cx).caret(cx)
    });
    assert_eq!(caret, Some((3, 2)));
    let outside = Some((app, elsewhere.display().to_string()));
    assert_eq!(click(1., Modifiers::command(), cx), outside);
    let is_open = test.look(cx, |state, cx| {
        state.active_file(cx).unwrap().document.ready().is_some()
    });
    assert!(is_open);

    // The arrow back returns to where the user was.
    test.act(cx, window::WindowState::go_back);
    let path = test.read(cx, |state| state.active_tab().unwrap().path.clone());
    assert_eq!(path, "src/main.rs");
    test.capture.expect_errors(&[]);
}

pub(super) async fn wait_for_text(
    test: &Test<LocalParts>,
    content: &str,
    cx: &mut TestAppContext,
) {
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(20) {
        if test.screen(cx).contains(content) {
            return;
        }
        // The shell runs in real time.
        std::thread::sleep(Duration::from_millis(10));
        test.draw(cx);
    }
    panic!("{content:?} is not in {:?}", test.screen(cx));
}

/// The panel would be empty, without a word or a button.
#[gpui_kit::test]
fn a_workspace_without_a_terminal_has_no_bottom_panel(cx: &mut TestAppContext) {
    let test = open("terminal-none", 4, cx);
    let go_to = |index: usize, cx: &mut TestAppContext| {
        test.act(cx, |state, cx| {
            let workspace = state.workspaces(cx).items()[index].clone();
            state.select_workspace(workspace, cx);
        });
    };
    let seen =
        |cx: &mut TestAppContext| test.read_with(cx, WindowState::is_bottom_seen);
    test.run(ToggleBottom, cx);
    assert!(seen(cx));
    assert_eq!(test.world.terminals().len(), 1);
    go_to(3, cx);
    assert!(!seen(cx));
    // It comes back with the workspace that has it.
    go_to(4, cx);
    assert!(seen(cx));
    go_to(3, cx);
    // The first press opens it, with a shell.
    test.run(ToggleBottom, cx);
    assert!(seen(cx));
    assert_eq!(test.world.terminals().len(), 2);
    test.capture.expect_errors(&[]);
}

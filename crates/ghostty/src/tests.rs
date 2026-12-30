//! The whole window over real shells, without a display.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, thread};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ClipboardItem, Entity, TaskExt as _,
    TestAppContext, Window, WindowOptions, init, open_window,
};

use crate::config::Config;
use crate::frame::Frame;
use crate::surface::bind_keys;
use crate::window::Terminals;

/// How long a shell can take. They are slow when all tests run at once.
const PATIENCE: Duration = Duration::from_secs(20);

struct Stage<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    terminals: Entity<Terminals>,
}

impl<'a> Stage<'a> {
    fn new(config: Config, cx: &'a mut TestAppContext) -> Self {
        // The frames come from a thread of the terminal.
        cx.executor().allow_parking();
        let opened = Rc::new(RefCell::new(None));
        let place = opened.clone();
        cx.update(|cx| {
            init(cx);
            bind_keys(cx);
            open_window(WindowOptions::default(), cx, move |window, cx| {
                let folder = env::temp_dir();
                let terminals = cx
                    .new(|cx| Terminals::new(&Arc::new(config), folder, window, cx));
                *place.borrow_mut() = Some(terminals.clone());
                terminals
            })
            .detach_and_log_err(cx);
        });
        cx.run_until_parked();
        let window = cx.update(|cx| cx.windows()[0]);
        let terminals = opened.borrow().clone().expect("the window is open");
        Self {
            cx,
            window,
            terminals,
        }
    }

    /// One whose shell runs the script and then writes back what it gets, line by line.
    fn running(script: &str, cx: &'a mut TestAppContext) -> Self {
        let config = Config {
            command: Some(format!("/bin/sh -c '{script}; exec cat'")),
            ..Config::default()
        };
        Self::new(config, cx)
    }

    fn update<T>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let done = self.cx.update_window(self.window, |_, window, cx| {
            window.draw(cx).clear(cx);
            act(window, cx)
        });
        let done = done.expect("the window is open");
        self.cx.run_until_parked();
        done
    }

    fn press(&mut self, key: &str) {
        self.update(|window, cx| window.press(key, cx));
    }

    fn write(&mut self, text: &str) {
        self.update(|window, cx| window.input(text, cx));
    }

    fn terminals<T>(&mut self, read: impl FnOnce(&Terminals, &App) -> T) -> T {
        let terminals = self.terminals.clone();
        self.update(|_, cx| read(terminals.read(cx), cx))
    }

    /// The frames of the terminals that are seen, in the order of their places.
    fn frames(&mut self) -> Vec<Frame> {
        self.terminals(Terminals::frames)
    }

    fn text(&mut self) -> String {
        self.frames().first().map_or_default(text_of)
    }

    fn titles(&mut self) -> Vec<String> {
        self.terminals(Terminals::titles)
    }

    #[track_caller]
    fn wait(&mut self, what: &str, is_so: impl Fn(&mut Self) -> bool) {
        let start = Instant::now();
        while !is_so(self) {
            assert!(
                start.elapsed() < PATIENCE,
                "{what} has not come, there is:\n{}",
                self.text()
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn wait_for(&mut self, text: &str) {
        self.wait(text, |it| it.text().contains(text));
    }
}

fn text_of(frame: &Frame) -> String {
    let lines = frame.lines.iter().map(|line| {
        let mut text = String::new();
        for run in &line.runs {
            let before = usize::from(run.columns.start);
            let blank = before.saturating_sub(text.chars().count());
            text.extend(std::iter::repeat_n(' ', blank));
            text.push_str(&run.text);
        }
        text
    });
    lines.collect::<Vec<_>>().join("\n").trim_end().to_string()
}

#[gpui_kit::test]
fn what_is_written_comes_to_the_program_and_back(cx: &mut TestAppContext) {
    let mut stage = Stage::running("echo ready", cx);
    stage.wait_for("ready");
    stage.write("ahoj, příšero");
    stage.press("enter");
    // The terminal writes what is typed, and then the program does.
    stage.wait_for("ahoj, příšero\nahoj, příšero");
}

#[gpui_kit::test]
fn a_program_that_ends_closes_its_split_and_tab(cx: &mut TestAppContext) {
    let mut stage = Stage::running("echo ready", cx);
    stage.wait_for("ready");
    stage.press("cmd-d");
    stage.press("cmd-shift-d");
    stage.wait("three", |it| {
        let frames = it.frames();
        frames.len() == 3 && frames.iter().all(|it| text_of(it) == "ready")
    });
    stage.press("ctrl-d");
    stage.wait("two", |it| it.frames().len() == 2);

    stage.press("cmd-t");
    assert_eq!(stage.titles().len(), 2);
    stage.wait_for("ready");
    stage.press("ctrl-d");
    stage.wait("the first tab", |it| it.titles().len() == 1);
    assert_eq!(stage.frames().len(), 2);
}

#[gpui_kit::test]
fn a_zoomed_split_is_alone_until_another_one_is_chosen(cx: &mut TestAppContext) {
    let mut stage = Stage::running("echo ready", cx);
    stage.wait_for("ready");
    stage.press("cmd-d");
    stage.wait("both", |it| it.frames().len() == 2);
    stage.press("cmd-shift-enter");
    assert_eq!(stage.frames().len(), 1);
    stage.press("cmd-[");
    assert_eq!(stage.frames().len(), 2);
}

#[gpui_kit::test]
fn a_program_names_its_tab(cx: &mut TestAppContext) {
    let mut stage = Stage::running(r#"printf "\033]2;named\007""#, cx);
    stage.wait("the name", |it| it.titles() == ["named"]);
}

#[gpui_kit::test]
fn a_text_is_found_and_the_history_goes_to_it(cx: &mut TestAppContext) {
    let mut stage = Stage::running("echo needle; seq 1 200; echo needle", cx);
    stage.wait_for("200\nneedle");
    stage.press("cmd-f");
    stage.write("NEEDLE");
    let search = |stage: &mut Stage<'_>| stage.frames()[0].marks.search;
    stage.wait("both", |it| search(it) == Some((0, 2)));
    stage.press("enter");
    stage.wait("the last one", |it| search(it) == Some((1, 2)));
    stage.press("enter");
    stage.wait("the first one", |it| search(it) == Some((2, 2)));
    stage.wait_for("needle\n1\n2");
    stage.press("escape");
    stage.wait("no search", |it| search(it).is_none());
    // The keys are of the terminal again.
    stage.write("back");
    stage.wait_for("back");
}

#[gpui_kit::test]
fn a_text_of_more_lines_is_pasted_only_with_consent(cx: &mut TestAppContext) {
    let mut stage = Stage::running("echo ready", cx);
    stage.wait_for("ready");
    let copy = |stage: &mut Stage<'_>, text: &str| {
        let item = ClipboardItem::new_string(text.to_string());
        stage.update(|_, cx| cx.write_to_clipboard(item));
    };
    copy(&mut stage, "one line");
    stage.press("cmd-v");
    stage.wait_for("one line");
    copy(&mut stage, "a\nb");
    stage.press("cmd-v");
    stage.press("x");
    stage.wait_for("one linex");
}

#[gpui_kit::test]
fn the_selection_is_copied(cx: &mut TestAppContext) {
    let mut stage = Stage::running("echo ready", cx);
    stage.wait_for("ready");
    stage.press("cmd-a");
    stage.wait("a selection", |it| it.frames()[0].has_selection);
    stage.press("cmd-c");
    stage.wait("the text", |it| {
        let copied = it.update(|_, cx| cx.read_from_clipboard());
        copied.and_then(|it| it.text()).as_deref() == Some("ready")
    });
}

#[gpui_kit::test]
fn keys_are_as_the_program_wants_them(cx: &mut TestAppContext) {
    let mut stage = Stage::running(r#"stty -echo; printf "\033[?1hready""#, cx);
    stage.wait_for("ready");
    // `cat` gives the arrow back, and the terminal would obey it: it is caught by the line editing.
    stage.press("ctrl-v");
    stage.press("up");
    stage.press("alt-left");
    stage.press("enter");
    stage.wait("a new line", |it| {
        it.frames()[0].cursor.as_ref().is_some_and(|it| it.row > 0)
    });
}

#[gpui_kit::test]
fn control_and_an_arrow_split_to_that_side(cx: &mut TestAppContext) {
    let text =
        "keybind = ctrl+right=new_split:right\nkeybind = ctrl+up=new_split:up";
    let mut config = Config {
        command: Some("/bin/sh -c 'echo ready; exec cat'".to_string()),
        ..Config::default()
    };
    config.read(text, None, 0);
    let mut stage = Stage::new(config, cx);
    stage.wait_for("ready");
    stage.write("first");
    stage.press("ctrl-right");
    stage.wait("the right one", |it| it.frames().len() == 2);
    stage.write("right");
    stage.press("ctrl-up");
    stage.wait("the upper one", |it| it.frames().len() == 3);
    stage.write("upper");
    let places = ["ready\nfirst", "ready\nupper", "ready\nright"];
    stage.wait("each on its place", |it| {
        it.frames().iter().map(text_of).eq(places)
    });
}

#[gpui_kit::test]
fn the_tabulator_is_of_the_program(cx: &mut TestAppContext) {
    // The kit moves the focus with it.
    let mut stage = Stage::running("stty -echo; echo ready", cx);
    stage.wait_for("ready");
    stage.write("a");
    stage.press("tab");
    stage.write("b");
    stage.press("shift-tab");
    stage.write("c");
    stage.press("enter");
    // With shift it is an escape that moves the cursor back by a stop, so `c` is over `b`.
    stage.wait_for("ready\na       c");
}

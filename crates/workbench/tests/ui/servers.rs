//! What language servers offer in the editor, over the made-up one of the mock.

use loadable::Loadable;
use std::cell::RefCell;
use std::path::PathBuf;

use gpui_kit::component::input::EditorState;
use lsp::{
    CodeDiagnostic, FileDiagnostics, News, ServerWork, Severity, Utf16Position,
};
use window::Notice;
use workbench::actions::{GoBack, GoForward, ShowProblems};

use super::*;

/// The window over files in Rust, with the first of them open. Nothing runs in the workspace.
pub(super) fn open_files(
    name: &str,
    files: &[(&str, &str)],
    cx: &mut TestAppContext,
) -> (Test, PathBuf) {
    let test = open(name, 4, cx);
    let cwd = test.read(cx, |state| state.cwd().unwrap());
    for (path, text) in files {
        test.world.write_file(&cwd, path, Some(text));
    }
    cx.update_window(test.window, |_, window, _| window.activate_window())
        .unwrap();
    test.act(cx, |state, cx| state.open_file(files[0].0.into(), cx));
    test.pass_a_while(cx);
    (test, cwd)
}

impl Test {
    /// Lets all the pauses before the questions pass.
    pub(super) fn pass_a_while(&self, cx: &mut TestAppContext) {
        for _ in 0..12 {
            cx.executor().advance_clock(Duration::from_millis(100));
            self.draw(cx);
        }
    }

    pub(super) fn editor(&self, cx: &mut TestAppContext) -> Entity<EditorState> {
        let document = self.read_with(cx, |state, cx| {
            let file = state.active_file(cx).unwrap();
            file.document.ready().unwrap().clone()
        });
        cx.update_window(self.window, |_, window, cx| {
            document.update(cx, |it, cx| it.editor(window, cx, |editor| editor))
        })
        .unwrap()
    }

    /// The texts of the open files as the window has them, by the order of the tabs.
    fn texts(&self, cx: &TestAppContext) -> Vec<(String, String, bool)> {
        self.read_with(cx, |state, cx| {
            let texts = state.tabs.iter().map(|tab| {
                let file = state.file_of(tab, cx).unwrap();
                let Loadable::Ready(document) = &file.document else {
                    panic!("{} is not open", tab.path);
                };
                let text = document.read(cx).text();
                (tab.path.clone(), text, file.state.is_unsaved)
            });
            texts.collect()
        })
    }

    fn text(&self, cx: &TestAppContext) -> String {
        let active = self.read(cx, |state| state.tab.unwrap());
        self.texts(cx).remove(active).1
    }

    /// The path of the selected tab, the line and the column of the caret.
    fn place(&self, cx: &mut TestAppContext) -> (String, usize, usize) {
        let editor = self.editor(cx);
        let path = self.read(cx, |state| state.active_tab().unwrap().path.clone());
        let at = cx.read(|cx| editor.read(cx).cursor_position());
        (path, at.line as usize + 1, at.character as usize + 1)
    }

    pub(super) fn go_to(&self, line: usize, column: usize, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| state.go_to_line(line, column, cx));
        let editor = self.editor(cx);
        cx.update_window(self.window, |_, window, cx| {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        })
        .unwrap();
        self.draw(cx);
    }
}

#[gpui_kit::test]
fn a_completion_brings_the_import_of_the_chosen_one(cx: &mut TestAppContext) {
    let (test, _) =
        open_files("servers-import", &[("a.rs", "\nfn main() {}\n")], cx);
    test.go_to(1, 1, cx);
    for letter in ["H", "a", "s"] {
        test.write(letter, cx);
    }
    let labels = |cx: &mut TestAppContext| {
        let editor = test.editor(cx);
        cx.read(|cx| {
            let menu = editor.read(cx).completion_menu_state().clone();
            let items = menu.items.into_iter();
            let labels = items.map(|it| (it.label, it.detail.unwrap_or_default()));
            (menu.open, labels.collect::<Vec<_>>())
        })
    };
    let both = ["std", "hashbrown"].map(|it| ("HashMap".into(), it.into()));
    assert_eq!(labels(cx), (true, both.to_vec()));
    // Both write the same word, only the import tells them apart.
    test.press("down", cx);
    test.press("enter", cx);
    test.draw(cx);
    let done = "use hashbrown::HashMap;\nHashMap\nfn main() {}\n";
    assert_eq!(test.text(cx), done);
    assert_eq!(test.place(cx), ("a.rs".into(), 2, 8));
    // The import comes after the word, so it is a step of its own, and it does not come again.
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), "HashMap\nfn main() {}\n");
    test.press("cmd-z", cx);
    test.pass_a_while(cx);
    assert_eq!(test.text(cx), "Has\nfn main() {}\n");
    // A number and a space ask for nothing.
    test.write(" 12", cx);
    assert!(!labels(cx).0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_definition_in_another_file_opens_it_and_the_arrow_returns(
    cx: &mut TestAppContext,
) {
    let files = [
        ("a.rs", "fn main() { helper(); }\n"),
        ("lib/b.rs", "// one\n/* é😀 */ fn helper() {}\n"),
    ];
    let (test, _) = open_files("servers-definition", &files, cx);
    test.go_to(1, 15, cx);
    test.press("f12", cx);
    test.pass_a_while(cx);
    // The column is in characters, the server has counted the smile as two.
    let there = || ("lib/b.rs".to_string(), 2, 13);
    assert_eq!(test.place(cx), there());
    test.run(GoBack, cx);
    assert_eq!(test.place(cx), ("a.rs".into(), 1, 15));
    test.run(GoForward, cx);
    assert_eq!(test.place(cx), there());
    // In the same file it is a jump too.
    test.press("f12", cx);
    test.pass_a_while(cx);
    test.run(GoBack, cx);
    assert_eq!(test.place(cx), there());
    // A page that is opened now is still remembered.
    test.act(cx, window::WindowState::open_problems);
    test.run(GoBack, cx);
    let view = test.read(cx, |state| state.view.clone());
    assert_ne!(view, View::Problems);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_rename_edits_open_and_closed_files_and_saves_none(cx: &mut TestAppContext) {
    let files = [
        ("a.rs", "fn main() { helper(); }\n"),
        ("b.rs", "fn helper() {}\n"),
        ("c.rs", "use b::helper;\nfn helpers() { helper() }\n"),
        ("d.rs", "fn other() {}\n"),
    ];
    let (test, cwd) = open_files("servers-rename", &files, cx);
    test.act(cx, |state, cx| state.open_file("b.rs".into(), cx));
    // What the user has not saved stays, and the edit counts with it.
    test.go_to(1, 1, cx);
    test.write("// mine\n", cx);
    test.click_center_tab(1, cx);
    test.go_to(1, 14, cx);

    let rename = |name: &str, cx: &mut TestAppContext| {
        test.press("f2", cx);
        test.pass_a_while(cx);
        test.write(name, cx);
        test.press("enter", cx);
        test.pass_a_while(cx);
    };
    rename("two words", cx);
    let refused = [
        ("a.rs", "fn main() { helper(); }\n", false),
        ("b.rs", "// mine\nfn helper() {}\n", true),
    ];
    let owned = |all: &[(&str, &str, bool)]| -> Vec<_> {
        let all = all.iter();
        all.map(|(path, text, unsaved)| {
            (path.to_string(), text.to_string(), *unsaved)
        })
        .collect()
    };
    assert_eq!(test.texts(cx), owned(&refused));
    test.press("escape", cx);

    rename("assist", cx);
    assert_eq!(
        test.texts(cx),
        owned(&[
            ("a.rs", "fn main() { assist(); }\n", true),
            ("b.rs", "// mine\nfn assist() {}\n", true),
            ("c.rs", "use b::assist;\nfn helpers() { assist() }\n", true),
        ])
    );
    let is_selected = test.read(cx, |state| state.tab);
    assert_eq!(is_selected, Some(0), "the user stays where they are");
    for (path, text) in files {
        let on_disk = test.world.file_on_disk(&cwd, path);
        assert_eq!(on_disk.as_deref(), Some(text), "nothing is written");
    }
    // One step to undo in each, also in the one that nobody has looked at yet.
    test.click_center_tab(3, cx);
    test.go_to(1, 1, cx);
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), files[2].1);
    test.press("cmd-shift-z", cx);
    test.press("cmd-alt-s", cx);
    let saved = test.world.file_on_disk(&cwd, "c.rs").unwrap();
    assert_eq!(saved, "use b::assist;\nfn helpers() { assist() }\n");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_action_is_chosen_from_the_menu(cx: &mut TestAppContext) {
    let (test, _) =
        open_files("servers-action", &[("a.rs", "fn a() {}\nfn b() {}\n")], cx);
    test.go_to(2, 4, cx);
    test.press("cmd-.", cx);
    test.press("enter", cx);
    test.pass_a_while(cx);
    assert_eq!(test.text(cx), "fn a() {}\n// See above.\nfn b() {}\n");
    assert_eq!(test.place(cx), ("a.rs".into(), 3, 4));
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), "fn a() {}\nfn b() {}\n");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn only_a_file_with_a_server_has_its_commands(cx: &mut TestAppContext) {
    const NAMES: [&str; 14] = [
        "Go to Definition",
        "Find All References",
        "Go to Implementation",
        "Go to Type Definition",
        "Go to Symbol in File",
        "Go to Symbol in Project",
        "Format File",
        "Format Selection",
        "Restart Language Servers",
        "Show Hover",
        "Show Parameters",
        "Trigger Completion",
        "Rename Symbol",
        "Code Actions",
    ];

    let (test, _) = open_files("servers-commands", &[("a.rs", "fn a() {}\n")], cx);
    let offered = |cx: &mut TestAppContext| {
        // The list draws only what fits in it, so each is looked for.
        let is_there = |name: &&&str| {
            test.run(OpenCommands, cx);
            test.write(name, cx);
            test.wait_for_search(cx);
            let count = test.count_label(name, cx);
            test.press("escape", cx);
            count > 0
        };
        NAMES.iter().filter(is_there).count()
    };
    assert_eq!(offered(cx), 14);
    test.act(cx, |state, cx| state.open_file("CLAUDE.md".into(), cx));
    test.pass_a_while(cx);
    // The servers of the other files can be started again from anywhere.
    assert_eq!(offered(cx), 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_open_file_with_a_server_rests(cx: &mut TestAppContext) {
    let content = "fn main() {\n    let a = 1;\n    main();\n}\n";
    let (test, _) = open_files("servers-rest", &[("a.rs", content)], cx);
    test.go_to(3, 6, cx);
    test.pass_a_while(cx);
    test.expect_rest(cx);

    // A letter is drawn with all that it changes at once: the text, the menu, the mark of an unsaved
    // file. Later come the marks of git, the colours and the hints, and the caret blinks.
    test.press("end", cx);
    test.pass_a_while(cx);
    test.expect_rest(cx);
    let drawn = |cx: &mut TestAppContext| {
        let before = test.draws.get();
        cx.update_window(test.window, |_, window, cx| window.input("m", cx))
            .unwrap();
        for _ in 0..10 {
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
        test.draws.get() - before
    };
    // The kit colours the file with the letter only when it has read it in 2 ms of real time. On a busy computer
    // it can be late, and then the colours are one more draw. So another letter can show that it is not more.
    let mut seen = Vec::new();
    while seen.len() < 10 && !seen.last().is_some_and(|it| (1..=9).contains(it)) {
        if !seen.is_empty() {
            test.press("backspace", cx);
            test.pass_a_while(cx);
            test.expect_rest(cx);
        }
        seen.push(drawn(cx));
    }
    assert!(
        seen.last().is_some_and(|it| (1..=9).contains(it)),
        "one letter was drawn so many times: {seen:?}"
    );
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

/// What a server says of a file: the line from zero, how bad it is and the message.
fn told(cwd: &std::path::Path, path: &str, items: &[(u32, Severity, &str)]) -> News {
    let items = items.iter().map(|(line, severity, message)| {
        let at = |column| Utf16Position {
            line: *line,
            column,
        };
        CodeDiagnostic {
            range: at(3)..at(4),
            severity: *severity,
            code: None,
            source: Some("strict".into()),
            message: message.to_string(),
            item: serde_json::Value::Null,
        }
    });
    News::Diagnostics(FileDiagnostics {
        cwd: cwd.to_path_buf(),
        path: path.into(),
        server: 7,
        revision: None,
        items: items.collect(),
    })
}

impl Test {
    /// How many problems of the code the list draws.
    fn drawn_problems(&self, cx: &mut TestAppContext) -> usize {
        let drawn = |ix: &usize, cx: &mut TestAppContext| {
            self.count(("code-problem", *ix), cx) > 0
        };
        (0..3000).take_while(|ix| drawn(ix, cx)).count()
    }

    fn sidebar_says(&self, text: &str, cx: &TestAppContext) {
        let title = self.read_with(cx, |state, cx| {
            state.places().read(cx).found().title.clone()
        });
        assert_eq!(title, text);
    }
}

#[gpui_kit::test]
fn the_problems_are_listed_by_files_and_lead_to_their_places(
    cx: &mut TestAppContext,
) {
    use Severity::{Error, Hint, Warning};
    let content = "fn a() {}\nfn b() {}\nfn c() {}\n";
    let (test, cwd) = open_files(
        "servers-problems",
        &[("a.rs", content), ("b.rs", content)],
        cx,
    );
    let send = |path: &str, items: &[(u32, Severity, &str)]| {
        test.world.send_servers(&told(&cwd, path, items));
    };
    send("a.rs", &[(2, Warning, "unused"), (0, Hint, "a hint")]);
    send(
        "b.rs",
        &[(1, Warning, "unused too"), (2, Error, "it is bad")],
    );
    test.pass_a_while(cx);
    let counts = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            let it = state.code_problems(cx).unwrap();
            (it.errors, it.warnings, it.notes)
        })
    };
    assert_eq!(counts(cx), (1, 2, 1));
    test.run(ShowProblems, cx);
    // The file with an error is the first one, and the error in it. Hints are hidden.
    let paths = test.read_with(cx, |state, cx| {
        let files = state.code_problems(cx).unwrap().files.iter();
        files.map(|it| it.path.clone()).collect::<Vec<_>>()
    });
    assert_eq!(paths, ["b.rs", "a.rs"]);
    assert_eq!(test.drawn_problems(cx), 3);
    test.click("show-notes", cx);
    assert_eq!(test.drawn_problems(cx), 4);
    test.click("show-errors", cx);
    test.click("show-warnings", cx);
    assert_eq!(test.drawn_problems(cx), 1);
    test.click("show-errors", cx);
    test.click("show-warnings", cx);
    test.click(("problem-file", 0usize), cx);
    assert_eq!(test.drawn_problems(cx), 2);
    test.click(("problem-file", 0usize), cx);

    // It leads to a file that was not open, and the arrow returns.
    test.click(("code-problem", 0usize), cx);
    test.pass_a_while(cx);
    assert_eq!(test.place(cx), ("b.rs".into(), 3, 4));
    test.run(GoBack, cx);
    // The text of an open file has moved since the server has spoken.
    test.click_center_tab(1, cx);
    test.go_to(1, 1, cx);
    test.write("// new\n", cx);
    test.run(ShowProblems, cx);
    test.click(("code-problem", 2usize), cx);
    test.pass_a_while(cx);
    assert_eq!(test.place(cx), ("a.rs".into(), 4, 4));

    // What is gone goes from the list.
    send("b.rs", &[]);
    test.pass_a_while(cx);
    assert_eq!(counts(cx), (0, 1, 1));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn thousands_of_problems_rest_and_only_those_in_sight_are_drawn(
    cx: &mut TestAppContext,
) {
    let (test, cwd) = open_files("servers-many", &[("a.rs", "fn a() {}\n")], cx);
    let many: Vec<_> = (0..2000)
        .map(|line| (line, Severity::Error, "it is bad"))
        .collect();
    test.world.send_servers(&told(&cwd, "b.rs", &many));
    test.pass_a_while(cx);
    test.run(ShowProblems, cx);
    test.pass_a_while(cx);
    let drawn = test.drawn_problems(cx);
    assert!((5..200).contains(&drawn), "{drawn} rows are drawn");
    test.expect_rest(cx);
    // A server that says the same again changes nothing.
    let before = test.draws.get();
    for _ in 0..20 {
        test.world.send_servers(&told(&cwd, "b.rs", &many));
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert_eq!(test.draws.get(), before);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn references_are_listed_with_their_lines(cx: &mut TestAppContext) {
    let files = [
        ("a.rs", "fn main() { helper(); }\n"),
        ("b.rs", "fn helper() {}\n// one\nfn other() { helper() }\n"),
    ];
    let (test, _) = open_files("servers-references", &files, cx);
    test.go_to(1, 1, cx);
    // The list has the text of the editor and not that of the disk.
    test.write("/* é */ ", cx);
    test.go_to(1, 23, cx);
    test.press("shift-f12", cx);
    test.pass_a_while(cx);
    test.sidebar_says("References to helper", cx);
    let listed = test.read_with(cx, |state, cx| {
        assert_eq!(state.shown_panel(cx), Some(Panel::Places));
        let files = state.places().read(cx).found().files.iter();
        let lines = files.flat_map(|file| {
            let lines = file.lines.iter();
            lines.map(|it| (file.path.clone(), it.line, it.text.clone()))
        });
        lines.collect::<Vec<_>>()
    });
    let line = |path: &str, line, text: &str| (path.into(), line, text.into());
    let expected: [(String, usize, String); 2] = [
        line("a.rs", 1, "/* é */ fn main() { helper(); }"),
        line("b.rs", 3, "fn other() { helper() }"),
    ];
    assert_eq!(listed, expected);
    // The list has an icon of its own, so the user can leave it and return.
    test.click("Explorer", cx);
    test.click("References", cx);
    test.click("place-line-1-0", cx);
    test.pass_a_while(cx);
    assert_eq!(test.place(cx).0, "b.rs");
    assert_eq!(test.selected(cx), "helper");
    test.run(GoBack, cx);
    assert_eq!(test.place(cx), ("a.rs".into(), 1, 23));
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn one_implementation_is_a_jump_and_more_of_them_a_list(cx: &mut TestAppContext) {
    let files = [
        ("a.rs", "trait Draw {}\ntrait Move {}\ntrait Rest {}\n"),
        ("b.rs", "impl Draw for A {}\nimpl Move for A {}\n"),
        ("c.rs", "impl Move for B {}\n"),
    ];
    let (test, _) = open_files("servers-implementations", &files, cx);
    test.go_to(1, 8, cx);
    test.press("cmd-f12", cx);
    test.pass_a_while(cx);
    assert_eq!(test.place(cx), ("b.rs".into(), 1, 6));
    test.sidebar_says("", cx);
    test.run(GoBack, cx);
    test.go_to(2, 8, cx);
    test.press("cmd-f12", cx);
    test.pass_a_while(cx);
    test.sidebar_says("Implementations of Move", cx);
    let count =
        |state: &WindowState, cx: &App| state.places().read(cx).found().count;
    assert_eq!(test.read_with(cx, count), 2);
    // Nothing to go to is said.
    test.go_to(3, 8, cx);
    test.press("cmd-f12", cx);
    test.pass_a_while(cx);
    assert_eq!(test.place(cx), ("a.rs".into(), 3, 8));
    test.sidebar_says("Implementations of Move", cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_palette_goes_to_symbols(cx: &mut TestAppContext) {
    let files = [
        ("a.rs", "fn first() {}\n\nfn second() {}\n"),
        ("lib/b.rs", "struct Third;\nfn fourth() {}\n"),
    ];
    let (test, _) = open_files("servers-symbols", &files, cx);
    let found = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            let found = state.symbols().read(cx).found().items().iter();
            found.map(|it| it.name.clone()).collect::<Vec<_>>()
        })
    };
    test.press("cmd-shift-o", cx);
    test.pass_a_while(cx);
    assert_eq!(found(cx), ["first", "second"]);
    test.write("scnd", cx);
    test.pass_a_while(cx);
    assert_eq!(found(cx), ["second"]);
    test.press("enter", cx);
    test.pass_a_while(cx);
    assert_eq!(test.place(cx), ("a.rs".into(), 3, 4));
    assert!(test.read_with(cx, |state, cx| state.symbols().read(cx).of().is_none()));

    test.press("cmd-t", cx);
    test.pass_a_while(cx);
    assert!(found(cx).is_empty(), "the whole project is not listed");
    test.write("Thi", cx);
    test.pass_a_while(cx);
    assert_eq!(found(cx), ["Third"]);
    test.press("enter", cx);
    test.pass_a_while(cx);
    assert_eq!(test.place(cx), ("lib/b.rs".into(), 1, 8));
    test.run(GoBack, cx);
    assert_eq!(test.place(cx), ("a.rs".into(), 3, 4));
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_file_is_formatted_by_a_key_and_when_it_is_saved(cx: &mut TestAppContext) {
    let content = "fn  a() {}\nfn  b() {}\n";
    let (test, cwd) = open_files("servers-format", &[("a.rs", content)], cx);
    let on_disk = || test.world.file_on_disk(&cwd, "a.rs").unwrap();
    test.go_to(2, 6, cx);
    test.press("alt-shift-f", cx);
    test.pass_a_while(cx);
    assert_eq!(test.text(cx), "fn a() {}\nfn b() {}\n");
    assert_eq!(test.place(cx), ("a.rs".into(), 2, 5));
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), content);
    // Only the line with the selection.
    test.go_to(2, 6, cx);
    test.press("cmd-k", cx);
    test.press("cmd-f", cx);
    test.pass_a_while(cx);
    assert_eq!(test.text(cx), "fn  a() {}\nfn b() {}\n");

    // A save does it only when the user wants it.
    test.press("cmd-s", cx);
    test.pass_a_while(cx);
    assert_eq!(on_disk(), "fn  a() {}\nfn b() {}\n");
    test.act(cx, window::WindowState::toggle_format_on_save);
    test.go_to(1, 1, cx);
    test.write("//   c\n", cx);
    test.press("cmd-s", cx);
    test.pass_a_while(cx);
    let formatted = "// c\nfn a() {}\nfn b() {}\n";
    assert_eq!(
        (on_disk().as_str(), test.text(cx).as_str()),
        (formatted, formatted)
    );

    // Without an answer it is saved as it is.
    test.world.never_format();
    test.write("//   d\n", cx);
    test.press("cmd-s", cx);
    let started = on_disk();
    assert_eq!(started, formatted, "it waits for the server");
    test.pass_a_while(cx);
    test.pass_a_while(cx);
    assert_eq!(on_disk(), test.text(cx));
    assert!(on_disk().contains("//   d\n"));
    let is_unsaved = test.read_with(cx, WindowState::has_unsaved_files);
    assert!(!is_unsaved);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_work_of_a_server_is_seen_seldom_and_its_end_is_told(cx: &mut TestAppContext) {
    let (test, cwd) = open_files("servers-work", &[("a.rs", "fn a() {}\n")], cx);
    test.expect_rest(cx);
    let send = |message: Option<String>| {
        let work = message.map(|message| ServerWork {
            title: "Indexing".into(),
            message: Some(message),
            percent: None,
        });
        test.world.send_servers(&News::Work {
            cwd: cwd.clone(),
            id: (7, "index".into()),
            work,
        });
    };
    let before = test.draws.get();
    // A second of it, with a word each 5 ms.
    for step in 0..200 {
        send(Some(format!("{step}/200")));
        cx.executor().advance_clock(Duration::from_millis(5));
        cx.run_until_parked();
    }
    let drawn = test.draws.get() - before;
    assert!((5..=11).contains(&drawn), "it was drawn {drawn} times");
    assert_eq!(test.count("server-work", cx), 1);
    // Nothing moves while the server is quiet, however long the work takes.
    test.expect_rest(cx);
    assert_eq!(test.count_label("Indexing 199/200", cx), 1);
    send(None);
    test.pass_a_while(cx);
    assert_eq!(test.count("server-work", cx), 0);

    let notices = Rc::new(RefCell::new(Vec::new()));
    let (state, told) = (test.state.clone(), notices.clone());
    cx.update(|cx| {
        cx.subscribe(&state, move |_, notice: &Notice, _| {
            told.borrow_mut().push(notice.title.clone());
        })
        .detach();
    });
    test.world.send_servers(&News::Failed {
        cwd: cwd.clone(),
        name: "Rust".into(),
        why: "It has stopped by itself".into(),
    });
    test.pass_a_while(cx);
    let title = "Rust: a language server does not run";
    assert_eq!(*notices.borrow(), [title]);
    test.press("cmd-k", cx);
    test.press("cmd-r", cx);
    test.pass_a_while(cx);
    assert_eq!(test.world.restarts(), [cwd]);
    test.capture.expect_errors(&[]);
}

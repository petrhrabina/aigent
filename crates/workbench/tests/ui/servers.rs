//! What language servers offer in the editor, over the made-up one of the mock.

use std::path::PathBuf;

use app_state::Loadable;
use gpui_kit::component::input::EditorState;
use workbench::actions::{GoBack, GoForward};

use super::*;

/// The window over files in Rust, with the first of them open. Nothing runs in the workspace.
fn open_files(
    name: &str,
    files: &[(&str, &str)],
    cx: &mut TestAppContext,
) -> (Test, PathBuf) {
    let test = open(name, 4, cx);
    let cwd = test.read(cx, |state| state.cwd().unwrap());
    for (path, text) in files {
        test.backend.write_file(&cwd, path, Some(text));
    }
    cx.update_window(test.window, |_, window, _| window.activate_window())
        .unwrap();
    test.act(cx, |state, cx| state.open_file(files[0].0.into(), cx));
    test.pass_a_while(cx);
    (test, cwd)
}

impl Test {
    /// Lets all the pauses before the questions pass.
    fn pass_a_while(&self, cx: &mut TestAppContext) {
        for _ in 0..12 {
            cx.executor().advance_clock(Duration::from_millis(100));
            self.draw(cx);
        }
    }

    fn editor(&self, cx: &mut TestAppContext) -> Entity<EditorState> {
        let document = self.read(cx, |state| {
            let file = state.active_file().unwrap();
            file.document.ready().unwrap().clone()
        });
        cx.update_window(self.window, |_, window, cx| {
            document.update(cx, |it, cx| it.editor(window, cx, |editor| editor))
        })
        .unwrap()
    }

    /// The texts of the open files as the window has them, by the order of the tabs.
    fn texts(&self, cx: &TestAppContext) -> Vec<(String, String, bool)> {
        self.read(cx, |state| {
            let texts = state.tabs.iter().map(|tab| {
                let file = state.file_of(tab).unwrap();
                let Loadable::Ready(document) = &file.document else {
                    panic!("{} is not open", tab.path);
                };
                let text = cx.read(|cx| document.read(cx).text());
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

    fn go_to(&self, line: usize, column: usize, cx: &mut TestAppContext) {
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
    test.act(cx, |state, cx| state.open_problems(cx));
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
        let on_disk = test.backend.file_on_disk(&cwd, path);
        assert_eq!(on_disk.as_deref(), Some(text), "nothing is written");
    }
    // One step to undo in each, also in the one that nobody has looked at yet.
    test.click_center_tab(3, cx);
    test.go_to(1, 1, cx);
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), files[2].1);
    test.press("cmd-shift-z", cx);
    test.press("cmd-alt-s", cx);
    let saved = test.backend.file_on_disk(&cwd, "c.rs").unwrap();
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
    let (test, _) = open_files("servers-commands", &[("a.rs", "fn a() {}\n")], cx);
    const NAMES: [&str; 6] = [
        "Go to Definition",
        "Show Hover",
        "Show Parameters",
        "Trigger Completion",
        "Rename Symbol",
        "Code Actions",
    ];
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
    assert_eq!(offered(cx), 6);
    test.act(cx, |state, cx| state.open_file("CLAUDE.md".into(), cx));
    test.pass_a_while(cx);
    assert_eq!(offered(cx), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_open_file_with_a_server_rests(cx: &mut TestAppContext) {
    let text = "fn main() {\n    let a = 1;\n    main();\n}\n";
    let (test, _) = open_files("servers-rest", &[("a.rs", text)], cx);
    test.go_to(3, 6, cx);
    test.pass_a_while(cx);
    test.expect_rest(cx);

    // A letter is drawn with all that it changes at once: the text, the menu, the mark of an unsaved
    // file. Later come the marks of git, the colours and the hints, and the caret blinks.
    test.press("end", cx);
    test.pass_a_while(cx);
    test.expect_rest(cx);
    let before = test.draws.get();
    cx.update_window(test.window, |_, window, cx| window.input("m", cx))
        .unwrap();
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    let drawn = test.draws.get() - before;
    assert!(
        (1..=9).contains(&drawn),
        "one letter was drawn {drawn} times"
    );
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

//! The languages of files in the window: their colours, the rules of editing, the commands of the
//! editor, and files that are too large for some of it.

use document::LineEnding;
use gpui_kit::component::Rope;
use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui_kit::component::input::{EditorState, ReplaceAll};
use grammars::test_support::{Answer, Server};
use language::{Comment, LANGUAGES, Language};
use workspace::Store as _;

use super::*;

impl Test<LocalParts> {
    fn editor(&self, cx: &mut TestAppContext) -> Entity<EditorState> {
        let state = self.state.clone();
        cx.update_window(self.window, |_, window, cx| {
            let file = state.read(cx).active_file(cx).unwrap();
            let document = file.document.ready().unwrap().clone();
            document.update(cx, |it, cx| it.editor(window, cx, |editor| editor))
        })
        .unwrap()
    }

    fn put_caret(&self, at: usize, cx: &mut TestAppContext) {
        self.editor(cx).update(cx, |editor, cx| {
            editor.set_selected_range(at..at, cx);
        });
    }

    /// Opens a file, gives it this text and puts the caret at its end, where the keys go.
    fn open_with(&self, name: &str, text: &str, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| state.open_file(name.into(), cx));
        self.editor(cx).update(cx, |editor, cx| {
            let end = editor.text().len();
            editor.set_selected_range(0..end, cx);
        });
        self.run(gpui_kit::component::input::Backspace, cx);
        let editor = self.editor(cx);
        cx.update_window(self.window, |_, window, cx| {
            editor.update(cx, |editor, cx| editor.insert(text, window, cx));
        })
        .unwrap();
        self.draw(cx);
    }
}

fn language(name: &str) -> &'static Language {
    Language::called(name).unwrap()
}

/// The kit makes the comments of the languages in a table of its own, and we those of the others.
/// Both do it by ours.
#[gpui_kit::test]
fn lines_of_each_language_become_comments(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    let test = open_real("languages-comments", &[&cwd], cx);
    test.open_with("a.txt", "one\n  two", cx);
    for language in LANGUAGES {
        test.act(cx, |state, cx| state.set_language(language, cx));
        test.editor(cx).update(cx, |editor, cx| {
            editor.set_selected_range(0..editor.text().len(), cx);
        });
        test.press("cmd-/", cx);
        let commented = match language.comment {
            Some(Comment::Line(token)) => format!("{token} one\n{token}   two"),
            Some(Comment::Block(open, close)) => {
                format!("{open} one\n  two {close}")
            }
            None => "one\n  two".to_string(),
        };
        assert_eq!(test.text(cx), commented, "{}", language.name);
        test.press("cmd-/", cx);
        assert_eq!(test.text(cx), "one\n  two", "{}", language.name);
        if language.comment.is_some() {
            test.press("cmd-z", cx);
            assert_eq!(test.text(cx), commented, "{}", language.name);
            test.press("cmd-z", cx);
        }
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn brackets_and_indents_follow_the_language(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let names = [
        "a.rs", "a.ts", "a.py", "a.go", "a.lua", "a.clj", "a.md", "a.yml",
        "Makefile", "a.txt", "two.rs", "tab.py",
    ];
    let cwd = disk.folder("app", &names);
    // The file says it better than the table.
    write(&cwd, "two.rs", "fn a() {\n  b();\n  c();\n}\n");
    write(&cwd, "tab.py", "if a:\n\tb\n");
    let test = open_real("languages-rules", &[&cwd], cx);
    for (name, before, keys, after) in [
        // The quote of a lifetime is not closed, the one of a string is.
        ("a.rs", "", "'", "'"),
        ("a.rs", "", "\"", "\"\""),
        ("a.rs", "fn a() ", "{ enter", "fn a() {\n    \n}"),
        ("a.ts", "let a = ", "`", "let a = ``"),
        ("a.py", "if a:", "enter", "if a:\n    "),
        ("a.py", "a = 1", "enter", "a = 1\n"),
        ("a.go", "func a() ", "{ enter", "func a() {\n\t\n}"),
        ("a.lua", "if a then", "enter", "if a then\n  "),
        ("a.clj", "", "( '", "(')"),
        ("a.md", "it", "'", "it'"),
        ("a.yml", "a:", "enter", "a:\n  "),
        ("Makefile", "all:", "enter", "all:\n\t"),
        ("a.txt", "", "(", "("),
        ("two.rs", "fn a() ", "{ enter", "fn a() {\n  \n}"),
        ("tab.py", "if a:", "enter", "if a:\n\t"),
    ] {
        test.open_with(name, before, cx);
        for key in keys.split(' ') {
            test.press(key, cx);
        }
        assert_eq!(test.text(cx), after, "{name}: {before:?} and {keys}");
    }
    test.capture.expect_errors(&[]);
}

/// Who writes in one file and opens another goes on in that one. It is loaded for a while, and the
/// editor of the first one is gone by then.
#[gpui_kit::test]
fn the_next_file_takes_the_focus_over(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt", "b.txt", "c.txt"]);
    fs::write(cwd.join("c.txt"), [0xff, 0xfe, 0x00]).unwrap();
    let test = open_real("languages-focus", &[&cwd], cx);
    for name in ["a.txt", "b.txt"] {
        test.act(cx, |state, cx| state.open_file(name.into(), cx));
        test.press("x", cx);
        assert_eq!(test.text(cx), format!("x{name}"));
    }
    // One that cannot be shown leaves the keys of the window alive, and so does the page after it.
    let steps: [fn(&mut WindowState, &mut Context<WindowState>); 2] = [
        |state, cx| state.open_file("c.txt".into(), cx),
        |state, cx| state.select_page_tab(cx),
    ];
    for step in steps {
        test.act(cx, step);
        test.press("cmd-shift-p", cx);
        assert_eq!(test.count("palette", cx), 1);
        test.press("escape", cx);
        test.press("escape", cx);
    }
    test.capture.expect_errors(&[]);
}

/// The way from a file to its colours: the file is open at once, the grammar comes from a server.
#[gpui_kit::test]
async fn a_file_gets_the_colours_that_had_to_be_downloaded(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["main.rs", "a.ron", "b.ron", "c.txt"]);
    let content = "(\n  a \"b\"\n  1\n)\n";
    write(&cwd, "a.ron", content);
    let server = Server::new(Answer::Whole);
    let grammars = Grammars::new(
        paths::Directory::grammars_directory().unwrap(),
        server.release(),
    );
    let world = LocalParts::new(open_store()).with_grammars(grammars);
    world.workspaces().add(&cwd).unwrap();
    let test = open_again(capture_all_threads("languages-colours"), world, cx);
    test.act(cx, |state, cx| state.open_file("main.rs".into(), cx));
    assert_eq!(server.asked(), 0, "the kit has the grammar of Rust");
    assert!(!document::has_grammar(language("ron")));

    test.act(cx, |state, cx| state.open_file("a.ron".into(), cx));
    test.wait_for(cx, |_, _| document::has_grammar(language("ron")))
        .await;
    test.draw(cx);
    // Only the tree of the grammar knows what can be folded.
    let folds = |cx: &mut TestAppContext| {
        let editor = test.editor(cx);
        cx.read(|cx| editor.read(cx).fold_candidates().len())
    };
    assert_eq!(folds(cx), 1);
    let mut drawn = SyntaxHighlighter::new("ron");
    drawn.update(None, &Rope::from(content), None);
    let theme = HighlightTheme::default_dark();
    let styles = drawn.styles(&(0..content.len()), &*theme);
    let colour_at = |at: usize| {
        let mut styles = styles.iter();
        let (_, style) = styles.find(|(range, _)| range.contains(&at)).unwrap();
        style.color
    };
    let syntax = &theme.style.syntax;
    for (at, name) in [("a", "property"), ("\"b", "string"), ("1", "number")] {
        let colour = syntax.style(name).unwrap().color;
        assert!(colour.is_some());
        assert_eq!(colour_at(content.find(at).unwrap()), colour, "{at}");
    }

    // The next files have it already, one whose language the user has chosen too.
    test.act(cx, |state, cx| state.open_file("b.ron".into(), cx));
    test.open_with("c.txt", content, cx);
    assert_eq!(folds(cx), 0);
    test.act(cx, |state, cx| state.set_language(language("ron"), cx));
    test.draw(cx);
    assert_eq!(folds(cx), 1);
    assert_eq!(test.count_label("RON", cx), 1);
    assert_eq!(server.asked(), 1);
    test.capture.expect_errors(&[]);
}

/// Their grammars are compiled in the application, so they need no network.
#[gpui_kit::test]
async fn tables_have_colours_without_a_download(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.csv", "a.tsv"]);
    let table = "name,price,is new\n\"one, two\",12,true\nthree,0.5,false\n";
    let texts = [
        ("csv", "a.csv", table.to_string()),
        ("tsv", "a.tsv", table.replace(',', "\t")),
    ];
    let server = Server::new(Answer::Nobody);
    let grammars = Grammars::new(
        paths::Directory::grammars_directory().unwrap(),
        server.release(),
    );
    let world = LocalParts::new(open_store()).with_grammars(grammars);
    world.workspaces().add(&cwd).unwrap();
    let test = open_again(capture_all_threads("languages-tables"), world, cx);
    let theme = HighlightTheme::default_dark();
    for (id, name, text) in texts {
        write(&cwd, name, &text);
        test.act(cx, |state, cx| state.open_file(name.into(), cx));
        test.wait_for(cx, |_, _| document::has_grammar(language(id)))
            .await;
        let mut drawn = SyntaxHighlighter::new(id);
        drawn.update(None, &Rope::from(text.as_str()), None);
        let styles = drawn.styles(&(0..text.len()), &*theme);
        for (at, name) in [
            ("name", "string"),
            ("two", "string"),
            ("12", "number"),
            ("true", "boolean"),
            ("0.5", "number"),
        ] {
            let place = text.find(at).unwrap();
            let mut styles = styles.iter();
            let style = styles.find(|(range, _)| range.contains(&place)).unwrap();
            let colour = theme.style.syntax.style(name).unwrap().color;
            assert!(colour.is_some());
            assert_eq!(style.1.color, colour, "{at} in {id}");
        }
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn without_a_network_files_open_without_colours_and_it_is_told_once(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.vue", "b.scss", "c.haxe", "d.hx"]);
    let server = Server::new(Answer::Nobody);
    let grammars = Grammars::new(
        paths::Directory::grammars_directory().unwrap(),
        server.release(),
    );
    let world = LocalParts::new(open_store()).with_grammars(grammars);
    world.workspaces().add(&cwd).unwrap();
    let test = open_again(capture_all_threads("languages-offline"), world, cx);
    for name in ["a.vue", "b.scss", "d.hx"] {
        test.act(cx, |state, cx| state.open_file(name.into(), cx));
        test.put_caret(0, cx);
        test.press("x", cx);
        assert_eq!(test.text(cx), format!("x{name}"));
    }
    let told = |test: &Test<LocalParts>| {
        let log = fs::read_to_string(test.capture.diagnostics.run_file()).unwrap();
        log.matches("has failed. The next file tries it again")
            .count()
    };
    test.wait_for(cx, |_, _| told(&test) > 0).await;
    test.draw(cx);
    // The call has written it down, and the user was told.
    assert_eq!(told(&test), 2);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_text_is_found_and_replaced_and_an_undo_takes_it_back(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    write(&cwd, "a.txt", "one two\none\nthree one\n");
    let test = open_real("languages-search", &[&cwd], cx);
    // Without a file the keys do nothing.
    test.press("cmd-f", cx);
    test.press("ctrl-g", cx);
    assert_eq!(test.count("palette", cx), 0);

    test.act(cx, |state, cx| state.open_file("a.txt".into(), cx));
    // The focus is in the tree of files, the key takes it to the editor.
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    test.press("cmd-f", cx);
    test.write("one", cx);
    let found = |cx: &mut TestAppContext| {
        let editor = test.editor(cx);
        cx.read(|cx| {
            let session = editor.read(cx).search_session();
            (session.is_active(), session.matcher.matched_ranges().len())
        })
    };
    assert_eq!(found(cx), (true, 3));
    test.press("escape", cx);
    assert!(!found(cx).0);

    test.press("cmd-alt-f", cx);
    test.press("tab", cx);
    test.write("1", cx);
    test.run(ReplaceAll, cx);
    assert_eq!(test.text(cx), "1 two\n1\nthree 1\n");
    test.press("escape", cx);
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), "one two\none\nthree one\n");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_commands_of_the_editor_have_keys_and_are_in_the_palette(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.rs", "locked.rs"]);
    write(
        &cwd,
        "a.rs",
        "fn a() {\n    b();\n}\nfn c() {\n    d();\n}\n",
    );
    let locked = cwd.join("locked.rs");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
    let test = open_real("languages-commands", &[&cwd], cx);
    let of_editor = ["Find", "Go to Line", "Toggle Comment", "Fold All"];
    let offered = |cx: &mut TestAppContext| {
        of_editor.map(|command| {
            test.run(OpenCommands, cx);
            test.write(command, cx);
            let is_there = test.count_label(command, cx) > 0;
            test.press("escape", cx);
            test.press("escape", cx);
            is_there
        })
    };
    assert_eq!(offered(cx), [false; 4]);
    test.act(cx, |state, cx| state.open_file("locked.rs".into(), cx));
    assert_eq!(offered(cx), [true, true, false, true]);
    test.act(cx, |state, cx| state.open_file("a.rs".into(), cx));
    assert_eq!(offered(cx), [true; 4]);

    // A line, and a column in it.
    let status = |text: &str, cx: &mut TestAppContext| test.count_label(text, cx);
    test.press("ctrl-g", cx);
    test.write("5:5", cx);
    test.press("enter", cx);
    assert_eq!(status("Ln 5, Col 5", cx), 1);
    test.press("alt-up", cx);
    assert!(test.text(cx).contains("    d();\nfn c() {\n}"));
    test.press("alt-down", cx);
    test.press("alt-shift-down", cx);
    assert!(test.text(cx).contains("    d();\n    d();\n}"));
    test.press("cmd-shift-k", cx);
    assert!(!test.text(cx).contains("    d();\n    d();"));

    let folded = |cx: &mut TestAppContext| {
        let editor = test.editor(cx);
        cx.read(|cx| editor.read(cx).display_map().folded_ranges().len())
    };
    test.press("cmd-alt-[", cx);
    assert_eq!((folded(cx), status("Ln 4, Col 9", cx)), (1, 1));
    test.press("cmd-alt-]", cx);
    assert_eq!(folded(cx), 0);
    test.press("cmd-k", cx);
    test.press("cmd-0", cx);
    assert_eq!(folded(cx), 2);
    // A jump to a hidden line opens the block around it only.
    test.act(cx, |state, cx| state.go_to_line(2, 1, cx));
    assert_eq!((folded(cx), status("Ln 2, Col 1", cx)), (1, 1));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_status_bar_tells_of_the_file_and_changes_it(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.go", "b.txt"]);
    write(&cwd, "a.go", "func a() {\r\n\tb()\r\n}\r\n");
    let test = open_real("languages-status", &[&cwd], cx);
    test.act(cx, |state, cx| state.open_file("a.go".into(), cx));
    for label in ["Ln 1, Col 1", "Tabs", "CRLF", "Go"] {
        assert_eq!(test.count_label(label, cx), 1, "{label}");
    }
    test.click("line-ending", cx);
    test.click_label("LF", cx);
    assert_eq!(test.text(cx), "func a() {\n\tb()\n}\n");
    test.act(cx, |state, cx| state.set_line_ending(LineEnding::Crlf, cx));
    test.act(cx, window::WindowState::save_file);
    let saved = fs::read_to_string(cwd.join("a.go")).unwrap();
    assert_eq!(saved, "func a() {\r\n\tb()\r\n}\r\n");

    test.act(cx, |state, cx| state.open_file("b.txt".into(), cx));
    assert_eq!(test.count_label("Plain Text", cx), 1);
    test.click("language", cx);
    test.click_label("Ada", cx);
    assert_eq!(test.count_label("Ada", cx), 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_large_file_has_no_colours_and_says_so(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.rs"]);
    let content = "fn a() {\n    b();\n}\n".repeat(300_000);
    write(&cwd, "a.rs", &content);
    let test = open_real("languages-large", &[&cwd], cx);
    test.act(cx, |state, cx| state.open_file("a.rs".into(), cx));
    let limit = test.read_with(cx, |state, cx| {
        state.active_file(cx).unwrap().state.too_large.unwrap()
    });
    assert_eq!((limit.megabytes, limit.is_read_only), (6, false));
    assert_eq!(test.count("file-trouble", cx), 1);
    let editor = test.editor(cx);
    assert!(cx.read(|cx| editor.read(cx).fold_candidates().is_empty()));

    test.press("cmd-f", cx);
    test.write("b()", cx);
    let is_searching = |cx: &TestAppContext| {
        cx.read(|cx| editor.read(cx).search_session().is_active())
    };
    assert!(is_searching(cx));
    // Who writes does not wait for the search.
    test.click_center_tab(1, cx);
    test.put_caret(0, cx);
    test.press("{", cx);
    assert!(!is_searching(cx));
    assert!(test.text(cx).starts_with("{fn a()"));
    test.capture.expect_errors(&[]);
}

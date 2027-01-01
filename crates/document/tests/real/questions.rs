//! The questions of the editor to a language server, through the real queue. The server is the one of
//! [`super::server`]. It answers by a script and writes down what it was asked.

use document::Wish;
use gpui_kit::component::input::{
    GoToDefinition, Rename, ShowHover, ToggleCodeActions,
};
use lsp::{Error, Relation, Utf16Position};
use serde_json::{Value, json};

use super::server::Server;
use super::*;

/// What the document has asked the window for.
#[derive(Default)]
struct Wishes(Vec<Wish>);

fn range(line: u32, columns: Range<u32>) -> Value {
    json!({
        "start": { "line": line, "character": columns.start },
        "end": { "line": line, "character": columns.end },
    })
}

/// A server with all the abilities.
fn capabilities() -> Value {
    json!({
        "completionProvider": { "triggerCharacters": ["."], "resolveProvider": true },
        "signatureHelpProvider": { "triggerCharacters": ["("] },
        "hoverProvider": true,
        "definitionProvider": true,
        "documentHighlightProvider": true,
        "codeActionProvider": { "resolveProvider": true },
        "executeCommandProvider": { "commands": ["fix"] },
        "renameProvider": { "prepareProvider": true },
        "inlayHintProvider": true,
        "referencesProvider": true,
        "implementationProvider": true,
        "typeDefinitionProvider": true,
        "documentSymbolProvider": true,
        "workspaceSymbolProvider": true,
        "documentFormattingProvider": true,
        "documentRangeFormattingProvider": true,
        "semanticTokensProvider": {
            "legend": { "tokenTypes": ["keyword", "function"], "tokenModifiers": [] },
            "full": true,
        },
    })
}

impl Test {
    /// Opens the text over a server that answers so, and waits until it is known what it can do.
    fn open_served(
        &self,
        text: &str,
        answers: &Value,
        cx: &mut TestAppContext,
    ) -> (Server, Open, Entity<Wishes>) {
        self.open_served_by(text, &capabilities(), answers, cx)
    }

    fn open_served_by(
        &self,
        text: &str,
        capabilities: &Value,
        answers: &Value,
        cx: &mut TestAppContext,
    ) -> (Server, Open, Entity<Wishes>) {
        let server = Server::install();
        server.script(capabilities, answers);
        let open = self.open(text, cx);
        // Only an active window marks the other uses of a name.
        cx.update_window(self.window.get(), |_, window, _| window.activate_window())
            .unwrap();
        let wishes = cx.new(|cx| {
            cx.subscribe(&open.document, |this: &mut Wishes, _, wish: &Wish, _| {
                this.0.push(wish.clone());
            })
            .detach();
            Wishes::default()
        });
        self.pass_until(&open, cx, "abilities", |cx| {
            cx.read(|cx| open.document.read(cx).state().servers.completes)
        });
        (server, open, wishes)
    }

    /// Waits as `wait_for`, with the time of the window going on too.
    fn pass_until(
        &self,
        open: &Open,
        cx: &mut TestAppContext,
        what: &str,
        mut is_there: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        self.wait_for(open, cx, what, |cx| {
            cx.executor().advance_clock(Duration::from_millis(20));
            self.draw(cx);
            is_there(cx)
        });
    }
}

fn is_menu_open(open: &Open, cx: &TestAppContext) -> bool {
    cx.read(|cx| open.editor.read(cx).completion_menu_state().open)
}

#[gpui_kit::test]
#[expect(
    clippy::too_many_lines,
    reason = "each question of the editor is asked once, one after another"
)]
fn each_question_of_the_editor_gets_its_answer(cx: &mut TestAppContext) {
    let test = Test::plain("questions-all", cx);
    let elsewhere = test.cwd.join("src/[b].rs");
    let elsewhere = format!("file://{}", elsewhere.display());
    let answers = json!({
        "textDocument/completion": [{ "label": "push" }, { "label": "pop" }],
        "textDocument/hover": {
            "contents": { "kind": "markdown", "value": "**one**" },
            "range": range(0, 3..6),
        },
        "textDocument/definition": [{
            "targetUri": elsewhere,
            "targetRange": range(4, 0..9),
            "targetSelectionRange": range(4, 3..6),
        }],
        "textDocument/signatureHelp": { "signatures": [{ "label": "one(a: u8)" }] },
        "textDocument/documentHighlight": [{ "range": range(0, 3..6), "kind": 3 }],
        "textDocument/codeAction": [
            { "title": "Fix it", "data": 1 },
            { "title": "Not now", "disabled": { "reason": "no" } },
        ],
        "codeAction/resolve": {
            "title": "Fix it",
            "edit": { "changes": { elsewhere.clone(): [
                { "range": range(0, 0..0), "newText": "x" },
            ]}},
            "command": { "title": "", "command": "fix" },
        },
        "textDocument/prepareRename": range(0, 3..6),
        "textDocument/rename": { "documentChanges": [{
            "textDocument": { "uri": elsewhere, "version": null },
            "edits": [{ "range": range(1, 0..3), "newText": "two" }],
        }]},
        "textDocument/inlayHint": [
            { "position": { "line": 0, "character": 6 }, "label": "hint" },
        ],
        "textDocument/semanticTokens/full": { "data": [0, 0, 2, 0, 0, 0, 3, 3, 1, 0] },
    });
    let (server, open, wishes) = test.open_served("fn one() {}\n", &answers, cx);
    let asked = |method: &str| server.asked(method).len();

    // What the whole text is asked about comes by itself, once.
    test.pass_until(&open, cx, "colours", |cx| {
        let coloured = cx.read(|cx| open.document.read(cx).coloured(cx));
        coloured == [(3..6, "function")]
    });
    test.pass_until(&open, cx, "hints", |_| asked("textDocument/inlayHint") == 1);

    test.caret(&open, 4, cx);
    test.pass_until(&open, cx, "highlights", |_| {
        asked("textDocument/documentHighlight") == 1
    });
    test.run(ShowHover, cx);
    test.pass_until(&open, cx, "hover", |cx| {
        cx.read(|cx| {
            let hover = open.editor.read(cx).hover_popover();
            hover.is_some_and(|it| it.symbol_range == (3..6))
        })
    });
    test.run(GoToDefinition, cx);
    test.pass_until(&open, cx, "definition", |cx| {
        cx.read(|cx| {
            let at = Utf16Position { line: 4, column: 3 };
            matches!(&wishes.read(cx).0[..], [Wish::Show { path, at: place }]
                if path == "src/[b].rs" && *place == at)
        })
    });

    test.run(ToggleCodeActions, cx);
    test.pass_until(&open, cx, "actions", |cx| {
        cx.read(|cx| open.editor.read(cx).code_action_menu_state().open)
    });
    test.edit(&open, cx, |editor, window, cx| {
        let items = editor.code_action_menu_state().items.clone();
        assert_eq!(items[1].action.disabled.as_ref().unwrap().reason, "no");
        editor.perform_code_action(&items[0], window, cx);
    });
    cx.run_until_parked();
    let action = cx.read(|cx| match wishes.read(cx).0.last() {
        Some(Wish::Act {
            action,
            revision: 1,
        }) => action.clone(),
        _ => panic!("no wish to act"),
    });
    let steps = test.answer(&open, cx, |document, cx| {
        document.ask("action", |it| it.resolve_action(&action), cx)
    });
    let steps = steps.unwrap();
    assert_eq!(steps.edit.unwrap().files[0].path, "src/[b].rs");
    let command = steps.command.unwrap();
    let ran = test.answer(&open, cx, |document, cx| {
        document.ask("command", |it| it.run_command(&command), cx)
    });
    assert_eq!((ran.is_ok(), asked("workspace/executeCommand")), (true, 1));

    test.run(Rename, cx);
    test.pass_until(&open, cx, "field", |cx| {
        cx.read(|cx| {
            let session = open.editor.read(cx).rename_session();
            session.is_some_and(|it| it.input().is_some())
        })
    });
    let at = Utf16Position { line: 0, column: 3 };
    let edit =
        test.answer(&open, cx, |document, cx| document.ask_rename(at, "two", cx));
    assert_eq!(edit.unwrap().files[0].changes[0].text, "two");
    test.edit(&open, cx, |editor, window, cx| {
        editor.close_rename(cx);
        editor.focus(window, cx);
    });

    test.caret(&open, 10, cx);
    test.write(&open, "one(", cx);
    test.pass_until(&open, cx, "signature", |cx| {
        cx.read(|cx| open.editor.read(cx).signature_help().is_some())
    });
    test.write(&open, "p", cx);
    test.pass_until(&open, cx, "completions", |cx| is_menu_open(&open, cx));
    // The list is whole, so the next letter needs no server.
    let completions = asked("textDocument/completion");
    test.write(&open, "u", cx);
    test.draw(cx);
    let labels = cx.read(|cx| {
        let items = &open.editor.read(cx).completion_menu_state().items;
        items.iter().map(|it| it.label.clone()).collect::<Vec<_>>()
    });
    assert_eq!(labels, ["push"]);
    assert_eq!(asked("textDocument/completion"), completions);
    test.capture.expect_errors(&[]);
}

impl Test {
    /// The answer to what the document asks.
    fn answer<T: 'static>(
        &self,
        open: &Open,
        cx: &mut TestAppContext,
        ask: impl FnOnce(
            &mut document::Document,
            &mut Context<document::Document>,
        ) -> gpui_kit::Task<T>,
    ) -> T {
        let asked = open.document.update(cx, ask);
        let answer = std::rc::Rc::new(RefCell::new(None));
        let kept = answer.clone();
        cx.spawn(async move |_| *kept.borrow_mut() = Some(asked.await))
            .detach();
        self.wait_for(open, cx, "answer", |_| answer.borrow().is_some());
        answer.take().unwrap()
    }
}

/// `rust-analyzer` says that it cannot resolve an item, and does it for each that has data.
#[gpui_kit::test]
fn an_import_comes_from_a_server_that_does_not_offer_it(cx: &mut TestAppContext) {
    let test = Test::plain("questions-import", cx);
    let answers = json!({
        "textDocument/completion": [{ "label": "HashMap", "data": 1 }],
        "completionItem/resolve": {
            "label": "HashMap",
            "additionalTextEdits": [
                { "range": range(0, 0..0), "newText": "use HashMap;\n" },
            ],
        },
    });
    let mut capabilities = capabilities();
    capabilities["completionProvider"]["resolveProvider"] = false.into();
    let (_server, open, _) =
        test.open_served_by("fn one() {}\n", &capabilities, &answers, cx);
    test.caret(&open, 11, cx);
    test.write(&open, "H", cx);
    test.pass_until(&open, cx, "completions", |cx| is_menu_open(&open, cx));
    test.run(
        input::Enter {
            secondary: false,
            shift: false,
        },
        cx,
    );
    test.pass_until(&open, cx, "import", |cx| {
        Test::text(&open, cx) == "use HashMap;\nfn one() {}HashMap\n"
    });
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

impl Test {
    /// Accepts a word whose import the server gives only after it has said so many times that the text
    /// has changed.
    fn accept_late_import(
        &self,
        outdated: u64,
        cx: &mut TestAppContext,
    ) -> (Server, Open) {
        let answers = json!({
            "textDocument/completion": [{ "label": "HashMap", "data": 1 }],
            "completionItem/resolve": { "$outdated": outdated, "$then": {
                "label": "HashMap",
                "additionalTextEdits": [
                    { "range": range(0, 0..0), "newText": "use HashMap;\n" },
                ],
            }},
        });
        let (server, open, _) = self.open_served("fn one() {}\n", &answers, cx);
        self.caret(&open, 11, cx);
        self.write(&open, "H", cx);
        self.pass_until(&open, cx, "completions", |cx| is_menu_open(&open, cx));
        let enter = input::Enter {
            secondary: false,
            shift: false,
        };
        self.run(enter, cx);
        (server, open)
    }
}

/// The accepted word is a change of the text, which a server can read only after the question.
#[gpui_kit::test]
fn an_import_comes_from_a_server_that_reads_the_word_late(cx: &mut TestAppContext) {
    let test = Test::plain("questions-import-late", cx);
    let (server, open) = test.accept_late_import(5, cx);
    test.pass_until(&open, cx, "import", |cx| {
        Test::text(&open, cx) == "use HashMap;\nfn one() {}HashMap\n"
    });
    assert_eq!(server.asked("completionItem/resolve").len(), 6);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_server_that_is_always_late_is_not_asked_for_ever(cx: &mut TestAppContext) {
    let test = Test::plain("questions-import-never", cx);
    let (server, open) = test.accept_late_import(1000, cx);
    let asked = |method: &str| server.asked(method).len();
    test.pass_until(&open, cx, "questions", |_| {
        asked("completionItem/resolve") == 6
    });
    // Far more than the pause before the next one, and another question is answered after it.
    for _ in 0..20 {
        cx.executor().advance_clock(Duration::from_millis(100));
        test.draw(cx);
    }
    test.run(ShowHover, cx);
    test.pass_until(&open, cx, "hover", |_| asked("textDocument/hover") == 1);
    assert_eq!(asked("completionItem/resolve"), 6);
    assert_eq!(Test::text(&open, cx), "fn one() {}HashMap\n");
    test.capture.expect_errors(&[]);
}

/// Only a word and the signs that the server has named bring a menu.
#[gpui_kit::test]
fn a_space_asks_the_server_for_nothing(cx: &mut TestAppContext) {
    let test = Test::plain("questions-space", cx);
    let answers = json!({
        "textDocument/completion": [{ "label": "push" }],
        "textDocument/signatureHelp": { "signatures": [{ "label": "one(a: u8)" }] },
    });
    let (server, open, _) = test.open_served("fn one() {}\n", &answers, cx);
    let asked = || {
        let methods = ["textDocument/completion", "textDocument/signatureHelp"];
        methods.map(|method| server.asked(method).len())
    };
    test.caret(&open, 11, cx);
    test.write(&open, " ", cx);
    let copy = test.copy();
    test.pass_until(&open, cx, "space", |_| server.seen() == Some(copy.clone()));
    // What was asked before the hover is written down before it.
    test.run(ShowHover, cx);
    test.pass_until(&open, cx, "hover", |_| {
        !server.asked("textDocument/hover").is_empty()
    });
    assert_eq!(asked(), [0, 0]);
    test.write(&open, ".", cx);
    test.pass_until(&open, cx, "completions", |cx| is_menu_open(&open, cx));
    assert_eq!(asked(), [1, 0]);
    test.capture.expect_errors(&[]);
}

/// Of the questions about one text and the next one only the last is left to the server.
#[gpui_kit::test]
fn a_question_about_an_older_text_is_given_up(cx: &mut TestAppContext) {
    let test = Test::plain("questions-old", cx);
    // It answers the hover only after it was told that nobody waits for it.
    let answers = json!({
        "textDocument/hover": { "$late": { "contents": "old" } },
        "textDocument/completion": { "$never": true },
    });
    let (server, open, _) = test.open_served("fn one() {}\n", &answers, cx);
    test.caret(&open, 4, cx);
    test.run(ShowHover, cx);
    test.pass_until(&open, cx, "question", |_| {
        !server.asked("textDocument/hover").is_empty()
    });
    test.write(&open, "p", cx);
    let hover = server.asked("textDocument/hover")[0]["id"].clone();
    let given_up = |id: &Value| {
        let cancelled = server.asked("$/cancelRequest");
        cancelled.iter().any(|it| it["params"]["id"] == *id)
    };
    test.pass_until(&open, cx, "end of the hover", |_| given_up(&hover));
    let first = |server: &Server| server.asked("textDocument/completion");
    test.pass_until(&open, cx, "completion", |_| first(&server).len() == 1);
    test.write(&open, "u", cx);
    test.pass_until(&open, cx, "next completion", |_| first(&server).len() == 2);
    let [one, two] = &first(&server)[..] else {
        panic!("more questions than letters");
    };
    test.pass_until(&open, cx, "end of the completion", |_| given_up(&one["id"]));
    assert!(!given_up(&two["id"]), "the last one is still waited for");
    // The late answer has come by now, and nothing shows it.
    let hover = cx.read(|cx| open.editor.read(cx).hover_popover().is_some());
    assert!(!hover);
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

/// The whole text is asked about only once the user rests, however many letters come.
#[gpui_kit::test]
fn a_word_that_is_typed_asks_once_about_the_whole_text(cx: &mut TestAppContext) {
    const WHOLE: [&str; 2] =
        ["textDocument/semanticTokens/full", "textDocument/inlayHint"];

    let test = Test::plain("questions-rest", cx);
    let (server, open, _) = test.open_served("fn one() {}\n", &json!({}), cx);
    let asked = || WHOLE.map(|method| server.asked(method).len());
    test.pass_until(&open, cx, "first look", |_| asked() == [1, 1]);
    test.caret(&open, 10, cx);
    for letter in ["a", "b", "c", "d", "e", "f"] {
        test.write(&open, letter, cx);
        cx.executor().advance_clock(Duration::from_millis(150));
        test.draw(cx);
        test.hear(&open, cx);
    }
    // The server has the last letter, so it would have written down what came before it.
    let copy = test.copy();
    test.wait_for(&open, cx, "last letter", |_| {
        server.seen().is_some_and(|it| it == copy)
    });
    assert_eq!(asked(), [1, 1]);
    test.pass_until(&open, cx, "second look", |_| asked() == [2, 2]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_server_that_never_answers_ends_with_a_limit(cx: &mut TestAppContext) {
    let test = Test::plain("questions-never", cx);
    let answers = json!({ "textDocument/rename": { "$never": true } });
    let (server, open, _) = test.open_served("fn one() {}\n", &answers, cx);
    let at = Utf16Position { line: 0, column: 3 };
    let asked = open
        .document
        .update(cx, |document, cx| document.ask_rename(at, "two", cx));
    test.pass_until(&open, cx, "question", |_| {
        !server.asked("textDocument/rename").is_empty()
    });
    cx.executor().advance_clock(Duration::from_secs(31));
    let Err(error @ Error::Late(_)) = asked.await else {
        panic!("it has answered");
    };
    assert!(error.to_string().contains("30 seconds"), "{error}");
    test.pass_until(&open, cx, "cancel", |_| {
        !server.asked("$/cancelRequest").is_empty()
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn after_a_server_has_died_the_editor_goes_on_without_it(cx: &mut TestAppContext) {
    let test = Test::plain("questions-died", cx);
    let answers = json!({ "textDocument/hover": { "$die": true } });
    let (_server, open, _) = test.open_served("fn one() {}\n", &answers, cx);
    test.caret(&open, 4, cx);
    test.run(ShowHover, cx);
    let servers = |cx: &TestAppContext| {
        cx.read(|cx| open.document.read(cx).state().servers.clone())
    };
    test.pass_until(&open, cx, "end of the abilities", |cx| {
        servers(cx) == lsp::Abilities::default()
    });
    test.write(&open, "x", cx);
    test.run(ShowHover, cx);
    test.assert_same(&open, cx);
    test.capture.expect_errors(&["stopped"]);
}

/// A command edits files by a request of the server, which waits for how it ended.
#[gpui_kit::test]
async fn a_command_asks_for_its_edit(cx: &mut TestAppContext) {
    let test = Test::plain("questions-command", cx);
    let uri = format!("file://{}", test.cwd.join(FILE).display());
    let edit = json!({ "changes": { uri: [
        { "range": range(0, 0..2), "newText": "async fn" },
    ]}});
    let answers = json!({
        "workspace/executeCommand": { "$edit": edit },
        "textDocument/completion": [{ "label": "one" }],
    });
    let (server, open, _) = test.open_served("fn one() {}\n", &answers, cx);
    let command = lsp::ServerItem {
        server: test.server_id(&open, cx),
        item: json!({ "title": "", "command": "fix" }),
    };
    let ran = open.document.update(cx, |document, cx| {
        document.ask("command", |it| it.run_command(&command), cx)
    });
    let started = std::time::Instant::now();
    let (id, edit) = loop {
        assert!(started.elapsed() < Duration::from_secs(20), "no edit");
        cx.run_until_parked();
        if let Ok(News::EditAsked { id, edit, .. }) =
            test.news.borrow_mut().try_recv()
        {
            break (id, edit);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    open.document.update(cx, |document, cx| {
        let plan = document.plan(&edit.files[0], None, cx).unwrap();
        document.change(&plan, cx);
    });
    cx.run_until_parked();
    test.servers.answer_edit(&test.cwd, id, None);
    test.wait_for(&open, cx, "end", |_| !server.asked("$applied").is_empty());
    assert_eq!(server.asked("$applied")[0]["result"]["applied"], true);
    ran.await.unwrap();
    assert_eq!(Test::text(&open, cx), "async fn one() {}\n");
    test.run(Undo, cx);
    assert_eq!(Test::text(&open, cx), "fn one() {}\n");
    test.capture.expect_errors(&[]);
}

impl Test {
    /// The number of the server, which each of its answers with an item carries.
    fn server_id(&self, open: &Open, cx: &mut TestAppContext) -> u64 {
        let at = Utf16Position::default();
        let answer = self.answer(open, cx, |document, cx| {
            document.ask("completions", |it| it.complete(at, None), cx)
        });
        answer.unwrap().items[0].item.server
    }
}

/// An edit is for the text that the server knew. It is made in the text of now, or not at all.
#[gpui_kit::test]
fn an_edit_for_an_older_text_finds_its_place_or_is_refused(cx: &mut TestAppContext) {
    let test = Test::plain("questions-edit", cx);
    let open = test.open("one two one\n", cx);
    let change = |columns: Range<u32>, text: &str| lsp::TextChange {
        range: Utf16Position {
            line: 0,
            column: columns.start,
        }..Utf16Position {
            line: 0,
            column: columns.end,
        },
        text: text.to_string(),
    };
    let edit = |revision, changes: &[lsp::TextChange]| lsp::EditOfFile {
        path: FILE.to_string(),
        revision,
        changes: changes.to_vec(),
    };
    test.write(&open, "😀 ", cx);
    let plan = |edit: &lsp::EditOfFile, asked, cx: &TestAppContext| {
        cx.read(|cx| open.document.read(cx).plan(edit, asked, cx))
    };
    let both = edit(Some(1), &[change(8..11, "ten"), change(0..3, "ten")]);
    let made = plan(&both, None, cx).unwrap();
    assert_eq!(made, [(5..8, "ten".into()), (13..16, "ten".into())]);
    // The number that was asked about counts when the server says none.
    let first = edit(None, &[change(0..3, "ten")]);
    assert_eq!(plan(&first, Some(1), cx).unwrap(), [(5..8, "ten".into())]);
    // Two insertions at one place stay in their order.
    let twice = edit(Some(1), &[change(3..3, "a"), change(3..3, "b")]);
    assert_eq!(plan(&twice, None, cx).unwrap(), [(8..8, "ab".into())]);

    open.document
        .update(cx, |document, cx| document.change(&made, cx));
    cx.run_until_parked();
    assert_eq!(Test::text(&open, cx), "😀 ten two ten\n");
    // The words were written over since.
    plan(&both, None, cx).unwrap_err();
    let over = edit(None, &[change(0..5, "a"), change(3..7, "b")]);
    plan(&over, None, cx).unwrap_err();
    plan(&edit(Some(99), &[]), None, cx).unwrap_err();
    test.run(Undo, cx);
    assert_eq!(Test::text(&open, cx), "😀 one two one\n");
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn places_and_symbols_come_as_lists(cx: &mut TestAppContext) {
    let test = Test::plain("questions-lists", cx);
    let uri = |path: &str| format!("file://{}", test.cwd.join(path).display());
    let place = |path: &str, line: u32| json!({ "uri": uri(path), "range": range(line, 3..6) });
    let symbol = |name: &str, path: &str| json!({ "name": name, "kind": 12, "location": place(path, 2) });
    let answers = json!({
        "textDocument/references": [place("b.rs", 1), place(FILE, 0)],
        "textDocument/implementation": place("c.rs", 2),
        "textDocument/typeDefinition": Value::Null,
        // Two servers can say the same, and this one says it twice.
        "textDocument/definition": [place("b.rs", 1), place("b.rs", 1), place("c.rs", 2)],
        "textDocument/documentSymbol": [symbol("one", FILE)],
        "workspace/symbol": [symbol("one", "src/d.rs")],
    });
    let (server, open, wishes) = test.open_served("fn one() {}\n", &answers, cx);
    let at = Utf16Position { line: 0, column: 4 };
    let mut related = |relation| {
        let found = test.answer(&open, cx, |document, cx| {
            document.ask("related", |it| it.related(relation, at), cx)
        });
        let found = found.unwrap().into_iter();
        found
            .map(|it| (it.path, it.range.start.line))
            .collect::<Vec<_>>()
    };
    let references = [("b.rs".to_string(), 1), (FILE.to_string(), 0)];
    assert_eq!(related(Relation::References), references);
    assert_eq!(
        related(Relation::Implementations),
        [("c.rs".to_string(), 2)]
    );
    assert_eq!(related(Relation::Types), []);

    let symbols = test.answer(&open, cx, |document, cx| {
        document.ask("symbols", |it| it.symbols(), cx)
    });
    let symbols = symbols.unwrap();
    assert_eq!(
        (symbols[0].name.as_str(), symbols[0].kind),
        ("one", "function")
    );
    let found = test.answer(&open, cx, |document, cx| {
        document.ask("project symbols", |it| it.find_symbols("on"), cx)
    });
    assert_eq!(found.unwrap()[0].path.as_deref(), Some("src/d.rs"));
    assert_eq!(server.asked("workspace/symbol")[0]["params"]["query"], "on");

    // The kit would go to the first one, here the user chooses.
    test.caret(&open, 4, cx);
    test.run(GoToDefinition, cx);
    test.pass_until(&open, cx, "choice", |cx| {
        cx.read(|cx| match &wishes.read(cx).0[..] {
            [Wish::Choose(found)] => {
                let paths: Vec<_> = found.iter().map(|it| &it.path).collect();
                paths == ["b.rs", "c.rs"]
            }
            _ => false,
        })
    });
    test.capture.expect_errors(&[]);
}

impl Test {
    /// Saves with formatting. The time of the window goes on until the end.
    fn save_formatted(&self, open: &Open, cx: &mut TestAppContext) {
        let mut end = open.document.update(cx, |document, cx| {
            document.set_formats_on_save(true);
            document.save(cx)
        });
        self.pass_until(open, cx, "end of the save", |_| {
            end.try_recv().unwrap().is_some_and(|end| {
                end.unwrap();
                true
            })
        });
    }
}

#[gpui_kit::test]
fn formatting_is_one_step_and_goes_before_the_save(cx: &mut TestAppContext) {
    let test = Test::plain("questions-format", cx);
    let whole = json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": 1, "character": 0 },
    });
    let answers = json!({
        "textDocument/formatting":
            [{ "range": whole, "newText": "fn one() { two() }\n" }],
        "textDocument/rangeFormatting": [{ "range": range(0, 2..4), "newText": " " }],
    });
    let content = "fn  one( ) {two()}\n";
    let (server, open, _) = test.open_served(content, &answers, cx);
    // Only the selection. The server says itself what of it is to change.
    test.select(&open, vec![0..7], cx);
    let formatted = test.answer(&open, cx, |document, cx| document.format(true, cx));
    assert_eq!(formatted, Ok(()));
    assert_eq!(Test::text(&open, cx), "fn one( ) {two()}\n");
    let params = &server.asked("textDocument/rangeFormatting")[0]["params"];
    assert_eq!(params["range"], range(0, 0..7));
    assert_eq!(params["options"]["insertSpaces"], true);
    test.run(Undo, cx);
    assert_eq!(Test::text(&open, cx), content);

    // A save of a file without a change formats nothing.
    test.save_formatted(&open, cx);
    assert_eq!(test.on_disk().unwrap(), content);
    // The caret stays at its letter, though the server writes the whole text anew.
    test.caret(&open, content.find("wo()").unwrap(), cx);
    let formatted =
        test.answer(&open, cx, |document, cx| document.format(false, cx));
    assert_eq!(formatted, Ok(()));
    let done = "fn one() { two() }\n";
    assert_eq!(Test::text(&open, cx), done);
    let caret = cx.read(|cx| open.editor.read(cx).cursor());
    assert_eq!(caret, done.find("wo()").unwrap());
    test.save_formatted(&open, cx);
    assert_eq!(test.on_disk().unwrap(), done);
    test.run(Undo, cx);
    assert_eq!(Test::text(&open, cx), content);
    // What is saved is what the server has made of it.
    test.save_formatted(&open, cx);
    assert_eq!(test.on_disk().unwrap(), done);
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_server_that_does_not_format_holds_up_no_save(cx: &mut TestAppContext) {
    let test = Test::plain("questions-format-late", cx);
    let answers = json!({ "textDocument/formatting": { "$never": true } });
    let (server, open, _) = test.open_served("fn one() {}\n", &answers, cx);
    test.caret(&open, 0, cx);
    test.write(&open, "// a\n", cx);
    let mut end = open.document.update(cx, |document, cx| {
        document.set_formats_on_save(true);
        document.save(cx)
    });
    test.wait_for(&open, cx, "question", |_| {
        !server.asked("textDocument/formatting").is_empty()
    });
    // What is written while it waits is not lost and is in the file too.
    test.write(&open, "// b\n", cx);
    cx.executor().advance_clock(Duration::from_millis(1400));
    cx.run_until_parked();
    assert_eq!(end.try_recv().unwrap(), None);
    cx.executor().advance_clock(Duration::from_millis(200));
    test.wait_for(&open, cx, "end of the save", |_| {
        end.try_recv().unwrap().is_some_and(|end| end.is_ok())
    });
    let content = "// a\n// b\nfn one() {}\n";
    assert_eq!(
        (
            test.on_disk().unwrap().as_str(),
            Test::text(&open, cx).as_str()
        ),
        (content, content)
    );
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

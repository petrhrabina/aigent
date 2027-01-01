//! When a language server starts and ends, and what it says of its work, with the server of
//! [`super::server`] as a process.

use std::time::Instant;

use lsp::{Abilities, ServerWork};
use plugin::test_support::end_servers_after;
use serde_json::{Value, json};

use super::server::Server;
use super::*;

/// How long a server goes on without a file in these tests.
const REST: Duration = Duration::from_millis(300);

fn install(answers: &Value) -> Server {
    let server = Server::install();
    server.script(&json!({ "hoverProvider": true }), answers);
    server
}

impl Test {
    fn abilities(open: &Open, cx: &TestAppContext) -> Abilities {
        cx.read(|cx| open.document.read(cx).state().servers.clone())
    }

    fn wait_for_hovers(&self, open: &Open, cx: &mut TestAppContext) {
        self.wait_for(open, cx, "abilities", |cx| Self::abilities(open, cx).hovers);
    }

    /// Closes the file as a tab does it.
    fn close(&self, open: Open, cx: &mut TestAppContext) {
        self.shown.update(cx, |shown, cx| {
            shown.0 = None;
            cx.notify();
        });
        drop(open);
        self.draw(cx);
    }
}

/// Waits without an open file.
fn wait_until(what: &str, mut is_there: impl FnMut() -> bool) {
    let started = Instant::now();
    while !is_there() {
        assert!(started.elapsed() < Duration::from_secs(20), "no {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn a_server_runs_from_the_first_file_until_a_while_after_the_last(
    cx: &mut TestAppContext,
) {
    end_servers_after(REST);
    let test = Test::plain("life-files", cx);
    let server = install(&json!({}));
    let asked = |method: &str| server.asked(method).len();
    let open = test.open("fn one() {}\n", cx);
    test.wait_for_hovers(&open, cx);
    // With a file open it does not end, however long it has nothing to do.
    std::thread::sleep(REST * 3);
    assert_eq!((asked("initialize"), asked("shutdown")), (1, 0));

    // One that is opened again soon has the same server.
    test.close(open, cx);
    let open = test.open("fn two() {}\n", cx);
    test.wait_for_hovers(&open, cx);
    std::thread::sleep(REST * 3);
    assert_eq!((asked("initialize"), asked("shutdown")), (1, 0));

    test.close(open, cx);
    wait_until("end of the server", || asked("exit") == 1);
    assert_eq!((asked("initialize"), asked("shutdown")), (1, 1));
    // The next file starts it again.
    let open = test.open("fn three() {}\n", cx);
    test.wait_for(&open, cx, "second start", |_| asked("initialize") == 2);
    test.wait_for_hovers(&open, cx);
    let is_failure = |it: &News| matches!(it, News::Failed { .. });
    assert!(!test.others.borrow().iter().any(is_failure));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_server_that_has_died_is_told_and_starts_only_when_it_is_asked_for(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("life-died", cx);
    let server = install(&json!({ "textDocument/hover": { "$die": true } }));
    let open = test.open("fn one() {}\n", cx);
    test.wait_for_hovers(&open, cx);
    let at = lsp::Utf16Position::default();
    let asked = open.document.update(cx, |document, cx| {
        document.ask("hover", |it| it.hover(at), cx)
    });
    let failures = || {
        let others = test.others.borrow();
        let names = others.iter().filter_map(|it| match it {
            News::Failed { cwd, name, .. } => {
                assert_eq!(*cwd, test.cwd);
                Some(name.clone())
            }
            _ => None,
        });
        names.collect::<Vec<_>>()
    };
    test.wait_for(&open, cx, "word of the end", |_| !failures().is_empty());
    // The question ends with the server.
    assert!(!matches!(asked.await, Ok(Some(_))));
    test.wait_for(&open, cx, "end of the abilities", |cx| {
        Test::abilities(&open, cx) == Abilities::default()
    });
    // Another file does not start it, or it could die with each of them.
    test.close(open, cx);
    let open = test.open("fn two() {}\n", cx);
    std::thread::sleep(REST);
    test.hear(&open, cx);
    assert_eq!(server.asked("initialize").len(), 1);

    test.servers.restart(&test.cwd);
    test.wait_for_hovers(&open, cx);
    assert_eq!(server.asked("initialize").len(), 2);
    // It tells what it can do before it is given the text.
    test.wait_for(&open, cx, "text", |_| {
        server.seen().is_some_and(|it| it.text == "fn two() {}\n")
    });
    assert_eq!(failures(), ["Volt"]);
    test.capture.expect_errors(&["stopped"]);
}

/// As when the folder is taken from the window while a file of it stays open.
#[gpui_kit::test]
fn a_server_that_starts_after_the_folder_was_closed_gets_the_whole_text(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("life-closed", cx);
    let server = install(&json!({}));
    let open = test.open("fn one() {}\n", cx);
    test.wait_for_hovers(&open, cx);
    test.folders.close(&test.cwd);
    test.wait_for(&open, cx, "end of the server", |_| {
        server.asked("exit").len() == 1
    });

    test.write(&open, "// ", cx);
    // The document can still have the abilities of the one that has ended, so they say nothing.
    test.wait_for(&open, cx, "another server", |_| {
        server.asked("initialize").len() == 2
    });
    test.wait_for_hovers(&open, cx);
    test.wait_for(&open, cx, "text", |_| {
        server
            .seen()
            .is_some_and(|it| it.text == "// fn one() {}\n")
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_end_of_the_application_ends_a_server_that_does_not_listen_too(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("life-end", cx);
    let server = install(&json!({}));
    let open = test.open("fn one() {}\n", cx);
    test.wait_for_hovers(&open, cx);
    test.folders.end(Duration::from_secs(4));
    let ended = ["shutdown", "exit"].map(|it| server.asked(it).len());
    assert_eq!(
        ended,
        [1, 1],
        "it has gone by itself before the call returned"
    );
    test.close(open, cx);

    let deaf = json!({ "shutdown": { "$never": true } });
    server.script(&json!({ "hoverProvider": true }), &deaf);
    let open = test.open("fn one() {}\n", cx);
    test.wait_for_hovers(&open, cx);
    test.folders.end(Duration::from_secs(4));
    let ended = ["shutdown", "exit"].map(|it| server.asked(it).len());
    assert_eq!(ended, [2, 1]);
    assert!(lsp::wait_for_servers(Duration::ZERO), "it was killed");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_server_says_how_far_it_is(cx: &mut TestAppContext) {
    let test = Test::plain("life-work", cx);
    let _server = install(&json!({ "$progress": [
        { "kind": "begin", "title": "Indexing", "percentage": 0 },
        { "kind": "report", "message": "1/2 (core)", "percentage": 50 },
        { "kind": "end" },
    ]}));
    let open = test.open("fn one() {}\n", cx);
    let works = || {
        let others = test.others.borrow();
        let works = others.iter().filter_map(|it| match it {
            News::Work { work, .. } => Some(work.clone()),
            _ => None,
        });
        works.collect::<Vec<_>>()
    };
    test.wait_for(&open, cx, "end of the work", |_| works().contains(&None));
    let work = |message: Option<&str>, percent| ServerWork {
        title: "Indexing".into(),
        message: message.map(Into::into),
        percent: Some(percent),
    };
    let told = [
        Some(work(None, 0)),
        Some(work(Some("1/2 (core)"), 50)),
        None,
    ];
    assert_eq!(works(), told);
    test.capture.expect_errors(&[]);
}

//! What the window sees of the language servers, over made-up ones.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::{AppContext, Entity, Task, TestAppContext};
use lsp::{
    CodeDiagnostic, Error, FileDiagnostics, Host, News, ServerWork, Servers,
    Severity, Source, Symbol, Symbols, SymbolsOf, Utf16Position,
};

/// Says what a test has it say.
#[derive(Default)]
struct Told(events::Sender<News>);

impl Host for Told {
    fn news(&self) -> UnboundedReceiver<News> {
        self.0.subscribe()
    }

    fn restart(&self, _: &Path) {}

    fn answer_edit(&self, _: &Path, _: u64, _: Option<String>) {}
}

fn diagnostics(cwd: &str, path: &str, all: &[(u32, Severity)]) -> News {
    let items = all.iter().map(|(line, severity)| {
        let at = Utf16Position {
            line: *line,
            column: 0,
        };
        CodeDiagnostic {
            range: at..at,
            severity: *severity,
            code: None,
            source: None,
            message: format!("line {line}"),
            item: serde_json::Value::Null,
        }
    });
    News::Diagnostics(FileDiagnostics {
        cwd: cwd.into(),
        path: path.into(),
        server: 1,
        revision: Some(4),
        items: items.collect(),
    })
}

fn open(cx: &mut TestAppContext) -> (Arc<Told>, Entity<Servers>) {
    let host = Arc::new(Told::default());
    let servers = cx.new(|cx| Servers::new(host.clone(), cx));
    servers.update(cx, |it, cx| it.show(Some("/w".into()), cx));
    (host, servers)
}

fn pass(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_problems_are_those_of_the_shown_folder(cx: &mut TestAppContext) {
    let (host, servers) = open(cx);
    let warnings = [(5, Severity::Warning), (2, Severity::Hint)];
    host.0.send(&diagnostics("/w", "a.rs", &warnings));
    host.0
        .send(&diagnostics("/w", "b.rs", &[(9, Severity::Error)]));
    host.0
        .send(&diagnostics("/other", "c.rs", &[(1, Severity::Error)]));
    pass(cx);
    let paths = |cx: &TestAppContext| {
        servers.read_with(cx, |it, _| {
            let files = it.problems().files.iter();
            files.map(|it| it.path.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(paths(cx), ["b.rs", "a.rs"]);
    servers.read_with(cx, |it, _| {
        let problems = it.problems();
        let counts = (problems.errors, problems.warnings, problems.notes);
        assert_eq!(counts, (1, 1, 1));
        assert_eq!(problems.files[1].items[0].message, "line 5");
        // The number was of an earlier opening of the file.
        let known = it.of_file(Path::new("/w"), "a.rs");
        assert_eq!((known.len(), known[0].revision), (1, None));
    });
    // What was said of the other folder has waited.
    servers.update(cx, |it, cx| it.show(Some(PathBuf::from("/other")), cx));
    assert_eq!(paths(cx), ["c.rs"]);
}

#[gpui_kit::test]
fn the_work_that_says_how_much_is_left_is_first(cx: &mut TestAppContext) {
    let (host, servers) = open(cx);
    let send = |id: &str, title: Option<&str>, percent| {
        host.0.send(&News::Work {
            cwd: "/w".into(),
            id: (1, id.into()),
            work: title.map(|title| ServerWork {
                title: title.into(),
                message: None,
                percent,
            }),
        });
    };
    let titles = |cx: &TestAppContext| {
        servers.read_with(cx, |it, _| {
            let works = it.works().iter();
            works.map(|it| it.title.clone()).collect::<Vec<_>>()
        })
    };
    send("a", Some("Indexing"), Some(10));
    send("b", Some("Checking"), None);
    pass(cx);
    assert_eq!(titles(cx), ["Indexing", "Checking"]);
    send("a", None, None);
    pass(cx);
    assert_eq!(titles(cx), ["Checking"]);
}

#[gpui_kit::test]
fn a_query_that_was_left_does_not_answer_the_next_one(cx: &mut TestAppContext) {
    let symbols = cx.new(|_| Symbols::default());
    let symbol = |name: &str| Symbol {
        name: name.into(),
        kind: "function",
        container: None,
        depth: 0,
        path: None,
        at: Utf16Position::default(),
    };
    let source = || {
        Some(Source {
            cwd: "/w".into(),
            path: "a.rs".into(),
            revision: 1,
        })
    };
    // Its answer comes late, when the palette asks for something else already.
    let late = vec![symbol("late")];
    symbols.update(cx, |it, cx| {
        let ask = move |cx: &mut gpui_kit::App| {
            let timer = cx.background_executor().timer(Duration::from_millis(50));
            cx.background_spawn(async move {
                timer.await;
                Ok::<_, Error>(late)
            })
        };
        it.find(SymbolsOf::File, "", source(), ask, cx);
    });
    let soon = vec![symbol("soon")];
    symbols.update(cx, |it, cx| {
        let ask = move |_: &mut gpui_kit::App| Task::ready(Ok(soon));
        it.find(SymbolsOf::Project, "s", source(), ask, cx);
    });
    pass(cx);
    symbols.read_with(cx, |it, _| {
        assert_eq!(it.found().items(), [symbol("soon")]);
        assert_eq!(it.of(), Some(SymbolsOf::Project));
    });
    symbols.update(cx, |it, cx| {
        let ask = |_: &mut gpui_kit::App| Task::ready(Err(Error::Ended));
        it.find(SymbolsOf::File, "", None, ask, cx);
    });
    pass(cx);
    symbols.read_with(cx, |it, _| assert_eq!(it.found().items(), []));
}

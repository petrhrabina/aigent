//! The edits of more files that a language server wants, done by the open files of a window, with the
//! server of [`super::server`] as a process.

use std::time::Instant;

use document::{Documents, Event, FileId, Wish};
use lsp::{ServerItem, Servers, Utf16Position};
use serde_json::{Value, json};

use super::server::Server;
use super::*;

/// The open files of a window, the first of them [`FILE`].
struct Files {
    documents: Entity<Documents>,
    events: UnboundedReceiver<Event>,
    /// The number of the server, which each of its actions carries.
    server: u64,
}

impl Files {
    /// A folder with the files `a.rs`, `b.rs` and `c.rs`, each with a function of its name.
    async fn open(test: &Test, cx: &mut TestAppContext) -> Self {
        for name in ["a", "b", "c"] {
            let content = format!("fn {name}() {{}}\n");
            fs::write(test.cwd.join(format!("{name}.rs")), content).unwrap();
        }
        let host: Arc<dyn Host> = Arc::new(LocalHost::new(test.folders.clone()));
        let servers = cx.new(|cx| Servers::new(host, cx));
        let copies = test.copies.clone();
        let documents = cx.new(|cx| Documents::new(copies, Some(servers), cx));
        let events = cx.events(&documents);
        let mut files = Self {
            documents,
            events,
            server: 0,
        };
        files.open_one(test, FILE, cx);
        // Only a file that is shown asks what its servers can do.
        let document = files.document(test, FILE, cx);
        let editor = cx.update_window(test.window.get(), |_, window, cx| {
            document.update(cx, |document, cx| {
                document.editor(window, cx, |editor| editor.language(test.language))
            })
        });
        test.shown.update(cx, |shown, cx| {
            shown.0 = Some(editor.unwrap());
            cx.notify();
        });
        files.wait_for("abilities", cx, |files, cx| {
            let document = files.document(test, FILE, cx);
            cx.read(|cx| document.read(cx).state().servers.completes)
        });
        let asked = document.update(cx, |document, cx| {
            let at = Utf16Position::default();
            document.ask("completions", |it| it.complete(at, None), cx)
        });
        files.server = asked.await.unwrap().items[0].item.server;
        files
    }

    fn open_one(&self, test: &Test, path: &str, cx: &mut TestAppContext) {
        let id = id(test, path);
        self.documents.update(cx, |it, cx| it.open(id.clone(), cx));
        self.wait_for("file", cx, |files, cx| {
            cx.read(|cx| files.documents.read(cx).document(&id).is_some())
        });
    }

    fn document(
        &self,
        test: &Test,
        path: &str,
        cx: &TestAppContext,
    ) -> Entity<Document> {
        cx.read(|cx| self.documents.read(cx).document(&id(test, path)).unwrap())
    }

    /// The text of the file in the window, `None` when it is not open.
    fn text(&self, test: &Test, path: &str, cx: &TestAppContext) -> Option<String> {
        cx.read(|cx| {
            let document = self.documents.read(cx).document(&id(test, path))?;
            Some(document.read(cx).text())
        })
    }

    /// The user chooses an action of the server in `a.rs`.
    fn choose(&self, test: &Test, item: Value, cx: &mut TestAppContext) {
        let server = self.server;
        self.document(test, FILE, cx).update(cx, |document, cx| {
            let revision = document.revision();
            let action = ServerItem { server, item };
            cx.emit(Wish::Act { action, revision });
        });
    }

    fn wait_for(
        &self,
        what: &str,
        cx: &mut TestAppContext,
        is_there: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if is_there(self, cx) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "no {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What was told since the last time.
    fn told(&mut self) -> Vec<Event> {
        std::iter::from_fn(|| self.events.try_recv().ok()).collect()
    }
}

fn id(test: &Test, path: &str) -> FileId {
    FileId {
        cwd: test.cwd.clone(),
        path: path.to_string(),
    }
}

/// The edit that writes `pub ` at the start of each of the files.
fn publish(test: &Test, paths: &[&str]) -> Value {
    let start = json!({ "line": 0, "character": 0 });
    let changes = paths.iter().map(|path| {
        let uri = format!("file://{}", test.cwd.join(path).display());
        let range = json!({ "start": start, "end": start });
        (uri, json!([{ "range": range, "newText": "pub " }]))
    });
    json!({ "changes": changes.collect::<serde_json::Map<_, _>>() })
}

fn action(edit: &Value) -> Value {
    json!({ "title": "publish", "edit": edit })
}

fn command() -> Value {
    json!({ "title": "publish", "command": "fix" })
}

/// The actions are whole at once, they are not asked about again.
fn install(answers: &Value) -> Server {
    let server = Server::install();
    let mut answers = answers.clone();
    answers["textDocument/completion"] = json!([{ "label": "one" }]);
    let capabilities = json!({
        "completionProvider": {},
        "codeActionProvider": true,
        "executeCommandProvider": { "commands": ["fix"] },
    });
    server.script(&capabilities, &answers);
    server
}

fn edited(files: usize, opened: usize) -> Event {
    Event::Edited {
        what: "Edited",
        files,
        opened,
    }
}

#[gpui_kit::test]
async fn an_edit_out_of_sight_is_told_and_nothing_is_saved(cx: &mut TestAppContext) {
    let test = Test::plain("across-edit", cx);
    let _server = install(&json!({}));
    let mut files = Files::open(&test, cx).await;

    // All of it is in sight, so there is nothing to tell.
    files.choose(&test, action(&publish(&test, &[FILE])), cx);
    files.wait_for("edit", cx, |files, cx| {
        files.text(&test, FILE, cx).unwrap() == "pub fn a() {}\n"
    });
    assert_eq!(files.told(), []);

    // One that is not open is opened, and it stays so.
    files.choose(&test, action(&publish(&test, &["b.rs"])), cx);
    files.wait_for("edit of another file", cx, |files, cx| {
        files.text(&test, "b.rs", cx).as_deref() == Some("pub fn b() {}\n")
    });
    let opened = Event::OpenedBehind(id(&test, "b.rs"));
    assert_eq!(files.told(), [opened, edited(1, 1)]);

    // Both are open now.
    files.choose(&test, action(&publish(&test, &[FILE, "b.rs"])), cx);
    files.wait_for("edit of both", cx, |files, cx| {
        files.text(&test, "b.rs", cx).as_deref() == Some("pub pub fn b() {}\n")
    });
    assert_eq!(files.text(&test, FILE, cx).unwrap(), "pub pub fn a() {}\n");
    assert_eq!(files.told(), [edited(2, 0)]);

    for (path, text) in [(FILE, "fn a() {}\n"), ("b.rs", "fn b() {}\n")] {
        let on_disk = fs::read_to_string(test.cwd.join(path)).unwrap();
        assert_eq!(on_disk, text, "{path}");
    }
    test.capture.expect_errors(&[]);
}

/// All the files are edited or none, and what was opened for nothing is closed again.
#[gpui_kit::test]
async fn an_edit_of_a_file_that_is_not_there_changes_nothing(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("across-none", cx);
    let _server = install(&json!({}));
    let mut files = Files::open(&test, cx).await;
    let edit = publish(&test, &[FILE, "b.rs", "gone.rs"]);
    files.choose(&test, action(&edit), cx);
    let mut told = Vec::new();
    let started = Instant::now();
    while !told.iter().any(|it| matches!(it, Event::NotActed(_))) {
        assert!(started.elapsed() < Duration::from_secs(20), "{told:?}");
        cx.run_until_parked();
        told.extend(files.told());
        std::thread::sleep(Duration::from_millis(5));
    }
    let why = "gone.rs cannot be opened. Nothing was changed.".to_string();
    assert!(told.contains(&Event::NotActed(why)), "{told:?}");
    assert!(
        told.contains(&Event::GivenUp(id(&test, "b.rs"))),
        "{told:?}"
    );
    assert_eq!(files.text(&test, FILE, cx).unwrap(), "fn a() {}\n");
    assert_eq!(files.text(&test, "b.rs", cx), None);
    let open = cx.read(|cx| files.documents.read(cx).files().count());
    assert_eq!(open, 1);
}

/// A command edits files by a request of the server, which is told how it ended.
#[gpui_kit::test]
async fn a_server_edits_files_only_while_the_command_of_the_user_runs(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("across-command", cx);
    let edit = publish(&test, &[FILE, "b.rs"]);
    let server = install(&json!({ "workspace/executeCommand": { "$edit": edit } }));
    let mut files = Files::open(&test, cx).await;
    let applied = |at: usize| {
        let answers = server.asked("$applied");
        answers.get(at).map(|it| it["result"]["applied"].clone())
    };

    // The files do not know of this command, so the edit is as if the server wanted it by itself.
    let item = ServerItem {
        server: files.server,
        item: command(),
    };
    let ran = files.document(&test, FILE, cx).update(cx, |it, cx| {
        it.ask("command", |it| it.run_command(&item), cx)
    });
    files.wait_for("refusal", cx, |_, _| applied(0).is_some());
    ran.await.unwrap();
    assert_eq!(applied(0).unwrap(), false);
    assert_eq!(files.text(&test, FILE, cx).unwrap(), "fn a() {}\n");
    assert_eq!(files.told(), []);

    files.choose(
        &test,
        json!({ "title": "publish", "command": command() }),
        cx,
    );
    files.wait_for("end of the edit", cx, |_, _| applied(1).is_some());
    assert_eq!(applied(1).unwrap(), true);
    assert_eq!(files.text(&test, FILE, cx).unwrap(), "pub fn a() {}\n");
    assert_eq!(
        files.text(&test, "b.rs", cx).as_deref(),
        Some("pub fn b() {}\n")
    );
    let opened = Event::OpenedBehind(id(&test, "b.rs"));
    assert_eq!(files.told(), [opened, edited(2, 1)]);
    test.capture.expect_errors(&[]);
}

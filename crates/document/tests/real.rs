//! A document in a window over the real copies: what the user writes, the thread of the file, the
//! files on the disk, and language servers as processes.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

// A list of one range is what is meant.
#[path = "real/disk.rs"]
mod disk;
#[path = "real/life.rs"]
mod life;
#[path = "real/programs.rs"]
mod programs;
#[path = "real/properties.rs"]
mod properties;
#[path = "real/questions.rs"]
mod questions;
#[path = "real/server.rs"]
mod server;

use lsp::{Host, LocalHost, LocalServes, News};
use plugin::LocalPlugins;
use process::Environment;
use root::Roots;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use buffer::OpenFiles;
use diagnostics::{Capture, capture_all_threads};
use document::{
    Copies, Document, DocumentCopy, DocumentEdit, DocumentText, Error, LocalCopies,
};
use fs::Watches;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::component::input::{self, Backspace, Editor, EditorState, Redo, Undo};
// Not `gpui_kit::*`: the star would bring the macro `test` of GPUI in place of the usual one.
use gpui_kit::{
    Action, AnyWindowHandle, AppContext as _, Context, Entity,
    EntityInputHandler as _, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, WindowOptions, div, relative,
};

const FILE: &str = "a.rs";

/// The window with the editor of one document at a time.
struct Shown(Option<Entity<EditorState>>);

impl Render for Shown {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let editor = self.0.as_ref();
        div()
            .size_full()
            .children(editor.map(|editor| Editor::new(editor).h(relative(1.))))
    }
}

fn open_window(shown: &Entity<Shown>, cx: &mut TestAppContext) -> AnyWindowHandle {
    let opening = cx.update(|cx| {
        let shown = shown.clone();
        gpui_kit::open_window(WindowOptions::default(), cx, |_, _| shown)
    });
    cx.run_until_parked();
    drop(opening);
    *cx.windows().last().unwrap()
}

/// The language servers that the installed plugins give.
fn serves() -> Arc<LocalServes> {
    let plugins = Arc::new(LocalPlugins::default());
    Arc::new(LocalServes::new(Environment::inherited(), plugins))
}

struct Test {
    _folder: tempfile::TempDir,
    cwd: PathBuf,
    capture: Capture,
    roots: Roots,
    copies: Arc<LocalCopies>,
    events: RefCell<UnboundedReceiver<document::News>>,
    servers: LocalHost,
    news: RefCell<UnboundedReceiver<News>>,
    /// What of the news is not for a document.
    others: RefCell<Vec<News>>,
    window: Cell<AnyWindowHandle>,
    shown: Entity<Shown>,
    language: &'static str,
}

/// An open document and its editor.
#[derive(Clone)]
struct Open {
    document: Entity<Document>,
    editor: Entity<EditorState>,
}

impl Test {
    /// A window over an empty folder, with a home folder of its own.
    fn new(name: &str, cx: &mut TestAppContext) -> Self {
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(&folder.path().join("home")).unwrap();
        let cwd = folder.path().join("app");
        fs::create_dir(&cwd).unwrap();
        // As the workspaces have it, and the servers say it.
        let cwd = cwd.canonicalize().unwrap();
        let roots = Roots::new(root::IDLE, serves());
        let copies = Arc::new(LocalCopies::new(
            roots.clone(),
            Watches::new().unwrap(),
            OpenFiles::default(),
        ));
        let events = RefCell::new(copies.news());
        let servers = LocalHost::new(roots.clone());
        let news = RefCell::new(servers.news());

        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let shown = cx.new(|_| Shown(None));
        Self {
            capture: capture_all_threads(name),
            window: Cell::new(open_window(&shown, cx)),
            _folder: folder,
            cwd,
            roots,
            copies,
            events,
            servers,
            news,
            others: RefCell::default(),
            shown,
            language: "rust",
        }
    }

    /// Opens the file with this text and shows it. The one before is closed.
    fn open(&self, text: &str, cx: &mut TestAppContext) -> Open {
        self.open_through(text, |copy| copy, cx)
    }

    /// The same, where `way` can come between the document and its copy.
    fn open_through(
        &self,
        text: &str,
        way: impl FnOnce(Box<dyn DocumentCopy>) -> Box<dyn DocumentCopy>,
        cx: &mut TestAppContext,
    ) -> Open {
        fs::write(self.cwd.join(FILE), text).unwrap();
        let mut opened = self.copies.open(&self.cwd, FILE).unwrap();
        assert_eq!(opened.text, text);
        opened.copy = way(opened.copy);
        // A panic in a window takes the window along. The property that has found it goes on, to
        // find the shortest way to it.
        if cx.update_window(self.window.get(), |_, _, _| ()).is_err() {
            // The editor from then cannot be drawn any more.
            self.shown.update(cx, |shown, _| shown.0 = None);
            self.window.set(open_window(&self.shown, cx));
        }
        let copies = self.copies.clone();
        let (cwd, path) = (self.cwd.clone(), FILE.to_string());
        let open = cx
            .update_window(self.window.get(), |_, window, cx| {
                let document = cx.new(|_| Document::new(copies, cwd, path, opened));
                let editor = document.update(cx, |document, cx| {
                    document
                        .editor(window, cx, |editor| editor.language(self.language))
                });
                editor.update(cx, |editor, cx| editor.focus(window, cx));
                Open { document, editor }
            })
            .unwrap();
        self.shown.update(cx, |shown, cx| {
            shown.0 = Some(open.editor.clone());
            cx.notify();
        });
        self.draw(cx);
        open
    }

    fn draw(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window.get(), |_, window, cx| {
            gpui_kit::test::TestWindowExt::render_frame(window, cx);
        })
        .unwrap();
    }

    /// What the copy has as the text now.
    fn copy(&self) -> DocumentText {
        self.copies.text(&self.cwd, FILE).unwrap()
    }

    /// Gives the document what the copies have said since the last time, and returns how many times
    /// the copy was out of step.
    fn hear(&self, open: &Open, cx: &mut TestAppContext) -> usize {
        let mut out_of_step = 0;
        while let Ok(event) = self.events.borrow_mut().try_recv() {
            open.document.update(cx, |document, cx| match event {
                document::News::OutOfStep(_) => {
                    out_of_step += 1;
                    document.resend(cx);
                }
                document::News::FileChanged(_) => document.read_disk(cx),
            });
        }
        while let Ok(news) = self.news.borrow_mut().try_recv() {
            open.document.update(cx, |document, cx| match news {
                News::Changed { .. } => document.look_for_servers(cx),
                News::KnowMore { .. } => document.servers_know_more(cx),
                News::Diagnostics(told) if told.path == FILE => {
                    document.take_diagnostics(&told, cx);
                }
                other => self.others.borrow_mut().push(other),
            });
        }
        cx.run_until_parked();
        out_of_step
    }

    /// The editor, the document and the copy have one text.
    fn assert_same(&self, open: &Open, cx: &mut TestAppContext) {
        let (document, text) = cx.update(|cx| {
            let document = open.document.read(cx);
            let of_document = DocumentText {
                text: document.text(),
                revision: document.revision(),
            };
            (of_document, open.editor.read(cx).text().to_string())
        });
        assert_eq!(document.text, text, "the document and its editor");
        assert_eq!(self.copy(), document, "the copy and the document");
    }

    fn edit(
        &self,
        open: &Open,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut EditorState, &mut Window, &mut Context<EditorState>),
    ) {
        cx.update_window(self.window.get(), |_, window, cx| {
            open.editor.update(cx, |editor, cx| act(editor, window, cx));
        })
        .unwrap();
    }

    /// Runs an action of the editor as if the user had pressed its key.
    fn run(&self, action: impl Action, cx: &mut TestAppContext) {
        cx.update_window(self.window.get(), |_, window, cx| {
            window.dispatch_action(Box::new(action), cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn text(open: &Open, cx: &TestAppContext) -> String {
        cx.read(|cx| open.editor.read(cx).text().to_string())
    }

    fn write(&self, open: &Open, text: &str, cx: &mut TestAppContext) {
        self.edit(open, cx, |editor, window, cx| {
            editor.replace_text_in_range(None, text, window, cx);
        });
    }

    fn caret(&self, open: &Open, at: usize, cx: &mut TestAppContext) {
        self.edit(open, cx, |editor, _, cx| {
            editor.set_selected_range(at..at, cx);
        });
    }

    fn select(
        &self,
        open: &Open,
        ranges: Vec<Range<usize>>,
        cx: &mut TestAppContext,
    ) {
        self.edit(open, cx, |editor, _, cx| {
            let ranges = ranges.into_iter().map(|range| (range, false));
            editor.set_selections(ranges.collect(), cx);
        });
    }
}

#[gpui_kit::test]
fn what_the_user_writes_is_in_the_copy(cx: &mut TestAppContext) {
    let test = Test::new("document-writes", cx);
    let open = test.open("fn a() {}\r\nfn b() {}", cx);
    test.assert_same(&open, cx);
    test.select(&open, vec![3..4, 14..15], cx);
    test.write(&open, "é", cx);
    test.write(&open, "😀", cx);
    assert_eq!(test.copy().text, "fn é😀() {}\r\nfn é😀() {}");
    test.assert_same(&open, cx);
    test.run(Backspace, cx);
    // More than there is to undo does nothing.
    for _ in 0..5 {
        test.run(Undo, cx);
    }
    assert_eq!(test.copy().text, "fn a() {}\r\nfn b() {}");
    test.run(Redo, cx);
    test.assert_same(&open, cx);
    assert_eq!(test.hear(&open, cx), 0);
    test.capture.expect_errors(&[]);
}

/// A dead key composes: the letter is in the editor before it is written, and the kit tells of the
/// end as if the whole text was another.
#[gpui_kit::test]
fn a_composed_letter_comes_once_it_is_written(cx: &mut TestAppContext) {
    let test = Test::new("document-composed", cx);
    let open = test.open("ab", cx);
    let compose = |text: &str, cx: &mut TestAppContext| {
        test.edit(&open, cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, text, None, window, cx);
        });
    };
    test.caret(&open, 1, cx);
    compose("´", cx);
    assert_eq!(test.copy().text, "ab", "nothing is written yet");
    test.write(&open, "é", cx);
    assert_eq!(test.copy().text, "aéb");
    test.assert_same(&open, cx);

    // Given up, and then something else is written.
    compose("ˇ", cx);
    compose("", cx);
    test.write(&open, "x", cx);
    assert_eq!(test.copy().text, "aéxb");
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

/// Far faster than the thread of the file takes them: nothing waits and nothing is lost.
#[gpui_kit::test]
fn a_fast_typist_loses_nothing(cx: &mut TestAppContext) {
    let test = Test::plain("document-fast", cx);
    let content = "value = 1\n".repeat(5_000);
    let open = test.open(&content, cx);
    let middle = content.len() / 2;
    test.caret(&open, middle, cx);
    test.edit(&open, cx, |editor, window, cx| {
        for letter in "typed".chars().cycle().take(1_000) {
            let letter = letter.to_string();
            editor.replace_text_in_range(None, &letter, window, cx);
        }
    });
    test.assert_same(&open, cx);
    assert_eq!(test.copy().revision, 1_001);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn after_the_proxy_has_ended_the_copy_is_made_again(cx: &mut TestAppContext) {
    let test = Test::new("document-ended", cx);
    let open = test.open("one", cx);
    test.write(&open, "1 ", cx);
    test.assert_same(&open, cx);
    // Another program has written since, and the proxy ends.
    fs::write(test.cwd.join(FILE), "theirs").unwrap();
    test.roots.close(&test.cwd);
    // Its thread needs a while to end, until then what is sent is lost without a word.
    test.write(&open, "2 ", cx);
    std::thread::sleep(Duration::from_millis(300));
    test.write(&open, "3 ", cx);
    // Written while it is opened again.
    test.write(&open, "4 ", cx);
    cx.run_until_parked();
    assert_eq!(test.copy().text, "1 2 3 4 one");
    test.write(&open, "5 ", cx);
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

/// The way of the data only, without the kit's own checks: what is not open has no text.
#[gpui_kit::test]
fn a_dropped_document_is_closed(cx: &mut TestAppContext) {
    let test = Test::new("document-closed", cx);
    let open = test.open("one", cx);
    assert_eq!(test.copy().revision, 1);
    drop(open);
    test.shown.update(cx, |shown, _| shown.0 = None);
    test.draw(cx);
    let gone = test.copies.text(&test.cwd, FILE).unwrap_err();
    assert_eq!(gone, Error::NotOpen(FILE.to_string()));
    test.capture.expect_errors(&[]);
}

//! An open file: the editor of the kit with its text, and the copy of the text in the backend, which
//! the language servers see.
//!
//! ```text
//! EditorState ── InputEditsEvent ──▶ Document ── edits and a number ──▶ the copy in the backend
//!      ▲                              │    ▲                               │
//!      └── diagnostics in their place ┘    └── diagnostics, "out of step" ─┘
//! ```
//!
//! The text of the editor is the only true one. The copy is told of each change in order, by calls
//! that do not wait. When it cannot follow, or is gone, it gets the whole text again.
//!
//! Not here yet, the package `rewrite/document` adds it: what is unsaved, the save, a change of the
//! file on the disk and the conflict of the two. The origin of the text ([`DocumentOrigin`]) is
//! what a save compares the disk with.

mod edits;
mod history;
mod marks;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use domain::{
    Backend, BackendError, CopyEnded, DocumentCopy, DocumentOrigin, FileDiagnostics,
    OpenedDocument,
};
use gpui_kit::component::input::{EditorState, InputEditsEvent};
use gpui_kit::*;

use edits::Span;
use history::{History, NotKnown};
use marks::Marks;

/// The way to the copy in the backend.
enum Link {
    Open(Box<dyn DocumentCopy>),
    /// The backend has lost it, and another one is being opened.
    Opening {
        _task: Task<()>,
    },
    /// It could not be opened again. The next change tries it once more.
    Gone,
}

pub struct Document {
    backend: Arc<dyn Backend>,
    /// The folder the file is of, and its path from there.
    cwd: PathBuf,
    path: String,
    history: History,
    copy: Link,
    origin: DocumentOrigin,
    marks: Marks,
    /// Made when the document is first shown, as it needs a window.
    editor: Option<Entity<EditorState>>,
    watches: Vec<Subscription>,
}

impl Document {
    /// The file as the backend has opened it. Dropping the document closes it there.
    pub fn new(
        backend: Arc<dyn Backend>,
        cwd: PathBuf,
        path: String,
        opened: OpenedDocument,
    ) -> Self {
        Self {
            backend,
            cwd,
            path,
            history: History::new(&opened.text, opened.revision),
            copy: Link::Open(opened.copy),
            origin: opened.origin,
            marks: Marks::default(),
            editor: None,
            watches: Vec::new(),
        }
    }

    /// The path from the folder.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether it is the file at `path` in the folder `cwd`.
    pub fn is_of(&self, cwd: &Path, path: &str) -> bool {
        self.cwd == cwd && self.path == path
    }

    /// The text that the backend has been told of. It is that of the editor, without a letter that is
    /// being composed.
    pub fn text(&self) -> String {
        self.history.text().to_string()
    }

    /// The number of the text, each change makes it greater.
    pub fn revision(&self) -> u64 {
        self.history.revision()
    }

    /// The editor of the document. The first time it is made, with what `configure` sets.
    pub fn editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        configure: impl FnOnce(EditorState) -> EditorState,
    ) -> Entity<EditorState> {
        if let Some(editor) = &self.editor {
            return editor.clone();
        }
        let text = self.text();
        let editor =
            cx.new(|cx| configure(EditorState::new(window, cx)).default_value(text));
        self.watches = vec![
            cx.subscribe(&editor, |this, _, event: &InputEditsEvent, cx| {
                this.edited(event, cx);
            }),
            // While a letter is composed the kit says of no edit and forgets the diagnostics too.
            cx.observe(&editor, |this, editor, cx| {
                let shown = editor.read(cx).diagnostics();
                if shown.is_some_and(|shown| shown.is_empty())
                    && !this.marks.is_empty()
                {
                    this.show_marks(cx);
                }
            }),
        ];
        self.editor = Some(editor.clone());
        self.show_marks(cx);
        editor
    }

    fn edited(&mut self, event: &InputEditsEvent, cx: &mut Context<Self>) {
        let edits = event.edits().iter().map(|(edit, after)| {
            let span = Span {
                start: edit.start_byte,
                old_end: edit.old_end_byte,
                new_end: edit.new_end_byte,
            };
            (span, after)
        });
        let Some((spans, edits)) = self.history.follow(edits) else {
            return;
        };
        self.marks.follow(&spans);
        self.show_marks(cx);
        let told = match &self.copy {
            Link::Open(copy) => copy.change(edits, self.history.revision()),
            // It gets the whole text once it is open.
            Link::Opening { .. } => Ok(()),
            Link::Gone => Err(CopyEnded),
        };
        self.after_telling(told, cx);
        cx.notify();
    }

    /// The copy has missed something, so it is given the whole text.
    pub fn resend(&mut self, cx: &mut Context<Self>) {
        let Link::Open(copy) = &self.copy else {
            return;
        };
        let revision = self.history.renumber(0);
        let told = copy.replace(self.history.text().to_string(), revision);
        self.after_telling(told, cx);
    }

    fn after_telling(
        &mut self,
        told: std::result::Result<(), CopyEnded>,
        cx: &mut Context<Self>,
    ) {
        if told.is_ok() {
            return;
        }
        tracing::warn!(path = %self.path, "the copy of a document is gone, it is opened again");
        let backend = self.backend.clone();
        let (cwd, path) = (self.cwd.clone(), self.path.clone());
        let task = cx.spawn(async move |this, cx| {
            let opened = cx
                .background_spawn(async move { backend.open_document(&cwd, &path) })
                .await;
            let taken = this.update(cx, |this, _| this.opened_again(opened));
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed while it was opened again");
            }
        });
        self.copy = Link::Opening { _task: task };
    }

    fn opened_again(
        &mut self,
        opened: std::result::Result<OpenedDocument, BackendError>,
    ) {
        let opened = match opened {
            Ok(opened) => opened,
            Err(error) => {
                tracing::error!(path = %self.path, %error, "a document cannot be opened again");
                self.copy = Link::Gone;
                return;
            }
        };
        // Its text is that of the disk, ours is the one that counts. It still comes from what was on
        // the disk at first: whoever has written there since must not be written over.
        let revision = self.history.renumber(opened.revision);
        let text = self.history.text().to_string();
        let told = opened
            .copy
            .comes_from(&self.origin)
            .and_then(|()| opened.copy.replace(text, revision));
        // Not at once again: a proxy that has fallen over this very text would do so for ever.
        self.copy = match told {
            Ok(()) => Link::Open(opened.copy),
            Err(CopyEnded) => Link::Gone,
        };
    }

    /// Takes all that a server knows about the file, in place of what it has said before.
    pub fn take_diagnostics(
        &mut self,
        told: &FileDiagnostics,
        cx: &mut Context<Self>,
    ) {
        match self.marks.replace(told, &self.history) {
            Ok(()) => self.show_marks(cx),
            // What it says of a newer text is on its way.
            Err(NotKnown) => tracing::debug!(
                path = %self.path, revision = ?told.revision,
                "diagnostics of a text that is not known any more"
            ),
        }
    }

    /// Gives the diagnostics to the editor, which forgets them at each edit.
    fn show_marks(&self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let shown = editor.text().clone();
            let difference = Span::between(self.history.text(), &shown, None);
            let Some(diagnostics) = editor.diagnostics_mut() else {
                return;
            };
            if diagnostics.is_empty() && self.marks.is_empty() {
                return;
            }
            diagnostics.reset(&shown);
            diagnostics.extend(self.marks.to_show(&shown, difference.as_ref()));
            cx.notify();
        });
    }
}

/// What the servers have said last of each file, open or not. A server says a thing only once, so
/// it waits here for the file to be opened.
#[derive(Default)]
pub struct KnownDiagnostics {
    /// By the folder and the path from it, and then by the server.
    files: HashMap<(PathBuf, String), BTreeMap<u64, FileDiagnostics>>,
}

impl KnownDiagnostics {
    /// Takes the place of what the same server has said of the same file.
    pub fn keep(&mut self, told: FileDiagnostics) {
        let file = (told.cwd.clone(), told.path.clone());
        let servers = self.files.entry(file).or_default();
        servers.insert(told.server, told);
        servers.retain(|_, it| !it.items.is_empty());
        if servers.is_empty() {
            self.files.retain(|_, servers| !servers.is_empty());
        }
    }

    /// Of a document that was just opened. Its text is that of the disk, which the lists speak of:
    /// the numbers in them are of an earlier opening.
    pub fn give_to(&self, document: &mut Document, cx: &mut Context<Document>) {
        let file = (document.cwd.clone(), document.path.clone());
        for told in self.files.get(&file).into_iter().flat_map(BTreeMap::values) {
            let told = FileDiagnostics {
                revision: None,
                ..told.clone()
            };
            document.take_diagnostics(&told, cx);
        }
    }
}

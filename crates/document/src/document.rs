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
//! How the text and the file on the disk stay together is in `disk`, what the kit has to know about
//! the language in `languages`. What the language servers answer the editor is in `servers`. The marks of what the last commit does not have are in `changes`.

mod autosave;
mod changes;
mod comments;
mod completions;
mod convert;
mod disk;
mod edits;
mod format;
mod history;
mod languages;
mod limits;
mod marks;
mod servers;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use domain::{
    Abilities, Backend, BackendError, CodeDiagnostic, CopyEnded, DocumentCopy,
    DocumentText, FileDiagnostics, OpenedDocument, Utf16Position,
};
use gpui_kit::component::input::{EditorState, InputEditsEvent};
use gpui_kit::component::{Rope, RopeExt, Theme};
use gpui_kit::{
    AnyWindowHandle, AppContext, Context, Entity, EventEmitter, Subscription, Task,
    Window,
};
use language::{Indent, Language};

use autosave::Autosave;
use changes::Changes;
use disk::Disk;
use edits::Span;
use history::{History, NotKnown};
use marks::Marks;
use servers::Servers;

pub use autosave::SaveDue;
pub use disk::{NotSaved, Trouble};
pub use edits::LineEnding;
pub use languages::{add_grammars, has_grammar};
pub use limits::TooLarge;
pub use servers::{RenameEnd, Wish, in_line};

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
    /// By the path, until the user chooses another one.
    language: &'static Language,
    history: History,
    copy: Link,
    disk: Disk,
    marks: Marks,
    changes: Changes,
    servers: Servers,
    formats_on_save: bool,
    autosave: Autosave,
    /// The text before the first edit that was made without an editor. The editor begins with it, so
    /// that the edit can be undone there.
    begins_with: Option<Rope>,
    /// Made when the document is first shown, as it needs a window.
    editor: Option<(Entity<EditorState>, AnyWindowHandle)>,
    watches: Vec<Subscription>,
    /// As it was told the last time.
    state: DocumentState,
}

/// What of a document is seen besides its text. A change of it is an event of the document.
#[derive(Clone, Debug, Default, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is shown at another place, and all of them can hold at once"
)]
pub struct DocumentState {
    /// The disk has another text than the editor.
    pub is_unsaved: bool,
    pub is_saving: bool,
    /// The file cannot be written or is too large, so the editor takes no edits.
    pub is_read_only: bool,
    /// By the text that was read from the disk, not by what was written since.
    pub too_large: Option<TooLarge>,
    pub trouble: Option<Trouble>,
    /// The last commit has another text, as far as the marks in the margin know.
    pub has_changes: bool,
    /// The text is nowhere but in the editor, so it would be lost with it.
    pub is_only_here: bool,
    /// What its language servers can do.
    pub servers: Abilities,
}

impl DocumentState {
    /// Whether a save has something to do.
    #[must_use]
    pub fn can_save(&self) -> bool {
        self.is_unsaved || self.trouble.is_some()
    }
}

impl EventEmitter<DocumentState> for Document {}

impl Document {
    /// The file as the backend has opened it. Dropping the document closes it there.
    pub fn new(
        backend: Arc<dyn Backend>,
        cwd: PathBuf,
        path: String,
        opened: OpenedDocument,
    ) -> Self {
        let history = History::new(&opened.text, opened.revision);
        let disk = Disk::new(history.text(), opened.origin, opened.is_read_only);
        let mut document = Self {
            backend,
            cwd,
            language: Language::of_path(&path),
            path,
            history,
            copy: Link::Open(opened.copy),
            disk,
            marks: Marks::default(),
            changes: Changes::default(),
            servers: Servers::default(),
            formats_on_save: false,
            autosave: Autosave::default(),
            begins_with: None,
            editor: None,
            watches: Vec::new(),
            state: DocumentState::default(),
        };
        let too_large = document.disk.too_large();
        document.state.too_large = too_large;
        document.state.is_read_only =
            opened.is_read_only || too_large.is_some_and(|it| it.is_read_only);
        document
    }

    #[must_use]
    pub fn state(&self) -> &DocumentState {
        &self.state
    }

    /// The path from the folder.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The text that the backend has been told of. It is that of the editor, without a letter that is
    /// being composed.
    #[must_use]
    pub fn text(&self) -> String {
        self.history.text().to_string()
    }

    #[must_use]
    pub fn lines(&self) -> usize {
        self.history.text().lines_len()
    }

    /// The number of the text, each change makes it greater.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.history.revision()
    }

    #[must_use]
    pub fn language(&self) -> &'static Language {
        self.language
    }

    /// The user knows better than the name of the file what is in it.
    pub fn set_language(
        &mut self,
        language: &'static Language,
        cx: &mut Context<Self>,
    ) {
        self.language = language;
        self.grammar_is_here(cx);
    }

    /// The kit has got the grammar of the language since the editor was made.
    pub fn grammar_is_here(&mut self, cx: &mut Context<Self>) {
        languages::introduce(self.language, cx);
        if let Some((editor, _)) = &self.editor {
            let name = self.language.kit_name();
            editor.update(cx, |editor, cx| editor.set_highlighter(name, cx));
        }
        cx.notify();
    }

    /// Makes comments of the selected lines, or takes them away, in a language that the kit does not
    /// know the comments of. As one step to undo.
    pub fn toggle_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((editor, _)), Some(comment)) =
            (self.editor.clone(), self.language.comment)
        else {
            return;
        };
        editor.update(cx, |editor, cx| {
            if !editor.is_editable() {
                return;
            }
            let selections = editor.selections().into_iter().map(|(it, _)| it);
            let rows = comments::rows_of(editor.text(), selections);
            let edits = comments::toggle(editor.text(), &rows, comment);
            disk::edit(editor, &edits, window, cx);
        });
    }

    /// The editor of the document. The first time it is made, with what `configure` sets.
    pub fn editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        configure: impl FnOnce(EditorState) -> EditorState,
    ) -> Entity<EditorState> {
        if let Some((editor, _)) = &self.editor {
            return editor.clone();
        }
        let text = self.text();
        let before = self.begins_with.take().map(|it| it.to_string());
        let first = before.clone().unwrap_or_else(|| text.clone());
        let is_read_only = self.state.is_read_only;
        languages::introduce(self.language, cx);
        let name = self.language.kit_name();
        let indent = Indent::of_lines(text.lines()).unwrap_or(self.language.indent);
        let has_colours = self.state.too_large.is_none();
        let editor = cx.new(|cx| {
            let editor = EditorState::new(window, cx)
                .language(name)
                .tab_size(languages::tab_size(indent));
            let mut editor = configure(editor).default_value(first);
            editor.set_readonly(is_read_only, cx);
            if !has_colours {
                editor.set_highlighter_factory(limits::no_colours(), cx);
            }
            editor
        });
        if let Some(before) = before {
            let edits = edits::changes(&before, &text);
            editor.update(cx, |editor, cx| disk::edit(editor, &edits, window, cx));
        }
        // One text in the memory in place of two, and the comparing of what is the same is quick.
        let text = editor.read(cx).text();
        self.history.share(text);
        self.disk.share(text);
        self.watches = vec![
            cx.subscribe(&editor, |this, _, event: &InputEditsEvent, cx| {
                this.edited(event, cx);
            }),
            // While a letter is composed the kit says of no edit and forgets the diagnostics too.
            cx.observe(&editor, |this, editor, cx| {
                let shown = editor.read(cx).diagnostics();
                let is_empty =
                    shown.is_some_and(|shown| shown.iter().next().is_none());
                if is_empty && !this.marks.is_empty() {
                    this.show_marks(cx);
                }
                mend_carets(&editor, cx);
                // A letter that is being composed comes and goes without an edit.
                this.refresh(cx);
            }),
            cx.observe_global::<Theme>(Self::theme_changed),
        ];
        self.editor = Some((editor.clone(), window.window_handle()));
        self.show_marks(cx);
        self.changes.begin(&editor, cx);
        self.look_at_changes(cx);
        self.look_for_servers(cx);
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
        if self.follow(edits, cx) {
            self.servers_after_edit(event, cx);
        }
        self.refresh(cx);
    }

    /// Takes the edits over and tells the copy of them. Returns whether the text is another now.
    fn follow<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (Span, &'a Rope)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((spans, edits)) = self.history.follow(edits) else {
            return false;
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
        self.text_changed(cx);
        self.save_later(cx);
        self.look_at_changes_soon(cx);
        true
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
        self.open_again(cx);
    }

    fn open_again(&mut self, cx: &mut Context<Self>) {
        let was_gone = matches!(self.copy, Link::Gone);
        let backend = self.backend.clone();
        let (cwd, path) = (self.cwd.clone(), self.path.clone());
        let (text, revision) =
            (self.history.text().clone(), self.history.revision());
        // Whoever has written to the disk since must not be written over.
        let origin = self.disk.origin().clone();
        let task = cx.spawn(async move |this, cx| {
            let opening = cx.background_spawn(async move {
                let text = DocumentText {
                    text: text.to_string(),
                    revision,
                };
                backend.reopen_document(&cwd, &path, text, &origin)
            });
            let opened = opening.await;
            let taken = this.update(cx, |this, cx| {
                this.opened_again(opened, revision, was_gone, cx);
            });
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed while it was opened again");
            }
        });
        self.copy = Link::Opening { _task: task };
    }

    /// The copy has the text with the number `revision`, which can be an older one by now.
    fn opened_again(
        &mut self,
        opened: std::result::Result<Box<dyn DocumentCopy>, BackendError>,
        revision: u64,
        was_gone: bool,
        cx: &mut Context<Self>,
    ) {
        let copy = match opened {
            Ok(copy) => copy,
            Err(error) => {
                // Each letter tries it again, once is enough to be told.
                if was_gone {
                    tracing::debug!(path = %self.path, %error, "a document cannot be opened again");
                } else {
                    tracing::error!(path = %self.path, %error, "a document cannot be opened again");
                }
                self.copy = Link::Gone;
                self.copy_is_gone(error, cx);
                return;
            }
        };
        let now = self.history.revision();
        let mut told = copy.comes_from(self.disk.origin());
        if told.is_ok() && now != revision {
            told = copy.replace(self.history.text().to_string(), now);
        }
        // Not at once again: a proxy that has fallen over this very text would do so for ever.
        self.copy = match told {
            Ok(()) => Link::Open(copy),
            Err(CopyEnded) => Link::Gone,
        };
        self.copy_is_back(cx);
        self.look_at_changes(cx);
        self.look_for_servers(cx);
    }

    /// Takes all that a server knows about the file, in place of what it has said before.
    pub fn take_diagnostics(
        &mut self,
        told: &FileDiagnostics,
        cx: &mut Context<Self>,
    ) {
        match self.marks.replace(told, &self.history) {
            Ok(true) => self.show_marks(cx),
            Ok(false) => {}
            // What it says of a newer text is on its way.
            Err(NotKnown) => tracing::debug!(
                path = %self.path, revision = ?told.revision,
                "diagnostics of a text that is not known any more"
            ),
        }
    }

    /// Where the diagnostic is in the text of now, `None` when what it was about is gone.
    #[must_use]
    pub fn place_of(&self, about: &CodeDiagnostic) -> Option<Utf16Position> {
        self.marks.place_of(about, self.history.text())
    }

    /// Gives the diagnostics to the editor, which forgets them at each edit.
    fn show_marks(&self, cx: &mut Context<Self>) {
        let Some((editor, _)) = &self.editor else {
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

/// Takes the carets out of the places where the kit 1.2.0 would fall over them.
///
/// Moving a line down with a caret between a `\r` and its `\n` puts it past the end of the text, and
/// the next edit there is a panic. No key leads between the two, but a `\r` that is written right
/// before a `\n` does.
fn mend_carets(editor: &Entity<EditorState>, cx: &mut Context<Document>) {
    let (selections, text) = {
        let editor = editor.read(cx);
        if editor.is_composing() {
            return;
        }
        (editor.selections(), editor.text().clone())
    };
    let mend = |at: usize| match at {
        at if at > text.len() => text.len(),
        at if at > 0
            && at < text.len()
            && text.byte(at - 1) == b'\r'
            && text.byte(at) == b'\n' =>
        {
            at - 1
        }
        at => at,
    };
    let mended: Vec<_> = selections
        .iter()
        .map(|(range, reversed)| (mend(range.start)..mend(range.end), *reversed))
        .collect();
    if mended != selections {
        editor.update(cx, |editor, cx| editor.set_selections(mended, cx));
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
    /// Takes the place of what the same server has said of the same file. Returns whether that was
    /// something else: servers repeat themselves with each letter.
    pub fn keep(&mut self, told: FileDiagnostics) -> bool {
        let file = (told.cwd.clone(), told.path.clone());
        let servers = self.files.entry(file).or_default();
        let known = servers.get(&told.server).map(|it| &it.items);
        let is_same = match known {
            Some(known) => *known == told.items,
            None => told.items.is_empty(),
        };
        servers.insert(told.server, told);
        servers.retain(|_, it| !it.items.is_empty());
        if servers.is_empty() {
            self.files.retain(|_, servers| !servers.is_empty());
        }
        !is_same
    }

    /// The files of a folder with what is known of each, in no order.
    pub fn in_folder(
        &self,
        cwd: &Path,
    ) -> impl Iterator<Item = (&str, impl Iterator<Item = &Arc<[CodeDiagnostic]>>)>
    {
        let files = self.files.iter().filter(move |((of, _), _)| of == cwd);
        files.map(|((_, path), servers)| {
            (path.as_str(), servers.values().map(|it| &it.items))
        })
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

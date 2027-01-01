//! The language servers of the document and the editor of the kit. The kit asks by its own traits,
//! one for each thing that it can show, and [`Provider`] answers all of them.
//!
//! ```text
//! the kit ── question ─▶ Provider ── the text is still the same? ─▶ the copy ─▶ the servers
//!    ▲                                                                            │
//!    └── the answer, in characters ◀── the text is still the same? ◀──────────────┘
//! ```
//!
//! A question is for the text of now, so one about an older text is given up: the kit drops its task
//! with each change of the text, and that tells the server too. An answer that comes for another text
//! all the same is not used.
//!
//! The colours by the meaning of names go another way than by the trait of the kit. That one keeps
//! them by their lines, so a new line would shift the colours of all that is below it until the
//! server answers. As decorations they move with the text.

use std::cell::{Cell, RefCell};
use std::ops::{Deref, Range};
use std::rc::Rc;
use std::time::Duration;

use anyhow::anyhow;
use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui_kit::component::input::{
    CodeActionProvider, CompletionProvider, DefinitionProvider,
    DocumentHighlightProvider, EditorState, HoverProvider, InlayHintProvider,
    InputEditsEvent, Lsp, RenameProvider, SignatureHelpProvider, TextDecoration,
    TextDecorationCollection, highlight_characters,
};
use gpui_kit::component::{ActiveTheme, Rope, RopeExt};
use gpui_kit::{
    App, Context, Entity, EventEmitter, SharedString, Task, WeakEntity, Window, px,
};
use lsp::{
    Abilities, Asked, CodeAction, CodeDiagnostic, Completions, CopyEnded,
    Definition, EditOfFile, Error, FilesEdit, LanguageServers, ServerItem,
    Utf16Position, in_line,
};

use crate::completions::{self, Offered};
use crate::edits::{self, Span, offset_at};
use crate::history::{In, NotKnown};
use crate::{Document, Link, convert, disk};

/// How long who has asked waits. A server that reads a large project first answers late.
pub(crate) const LIMIT: Duration = Duration::from_secs(30);

/// The rest in writing before the whole text is asked about. The kit itself waits 100 ms for what
/// is at the caret. So the servers get the questions one after another, and in the middle of a word
/// none of these.
const BEFORE_COLOURS: Duration = Duration::from_millis(300);
const BEFORE_HINTS: Duration = Duration::from_millis(600);

/// A server that reads the project says over and over that it knows more.
const BEFORE_AGAIN: Duration = Duration::from_millis(500);

const BEFORE_RETRY: Duration = Duration::from_millis(100);

/// What the document cannot do by itself, as it is about other files or for the user to be told of.
#[derive(Clone)]
pub enum Wish {
    /// Show a place of a file, whose path is as in [`lsp::Definition::path`].
    Show {
        /// The path.
        path: String,
        /// The place there.
        at: Utf16Position,
    },
    /// Let the user choose one of the places where the name is defined.
    Choose(Vec<Definition>),
    /// Rename the name at the place in all files, this one too.
    Rename {
        /// The place of the name.
        at: Utf16Position,
        /// What it is to be.
        new_name: String,
        /// Waits for how it ended.
        end: RenameEnd,
    },
    /// Do the action. It was offered for the text of this revision.
    Act {
        /// What the server has offered.
        action: ServerItem,
        /// The number of the text.
        revision: u64,
    },
    /// The user has asked for what can be done, and there is nothing.
    NoActions,
}

/// Takes the end of a rename once: why it was not done.
#[derive(Clone)]
pub struct RenameEnd(Rc<Cell<Option<Answer>>>);

type Answer = oneshot::Sender<Result<(), String>>;

impl RenameEnd {
    /// `Err` has the reason in words for the user.
    pub fn tell(&self, end: Result<(), String>) {
        if self.0.take().is_some_and(|it| it.send(end).is_err()) {
            // The field with the name closes with the change of the text.
            tracing::trace!("nobody waits for the end of a rename");
        }
    }
}

impl EventEmitter<Wish> for Document {}

/// The part of the document that is about the servers.
#[derive(Default)]
pub(crate) struct Servers {
    pub abilities: Abilities,
    provider: Option<Provider>,
    learning: Option<Task<()>>,
    asking_again: Option<Task<()>>,
    /// The rest of the completion that was chosen last.
    resolving: Option<Task<()>>,
    colours: Colours,
}

#[derive(Default)]
struct Colours {
    marks: Option<TextDecorationCollection>,
    /// The names in the theme, in the order of the marks.
    names: Vec<&'static str>,
    look: Option<Task<()>>,
}

/// The answer, or an error when it takes too long. Dropping the question gives it up at the server.
async fn within<T>(
    limit: Duration,
    timer: Task<()>,
    asked: Asked<T>,
) -> std::result::Result<T, Error> {
    match select(asked, timer).await {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => Err(Error::Late(limit)),
    }
}

/// `what` was asked for by the editor or by the user, who sees that nothing has come.
fn log(what: &str, error: &Error) {
    match error {
        // Another question about the text of now is on its way, or the document is opened again.
        Error::OutOfStep | Error::Ended => {
            tracing::debug!(what, ?error, "no answer of a language server");
        }
        error => {
            tracing::warn!(what, %error, "no answer of a language server");
        }
    }
}

impl Document {
    /// Asks the servers about the text of now.
    pub fn ask<T: 'static>(
        &self,
        what: &'static str,
        question: impl FnOnce(
            &dyn LanguageServers,
        ) -> std::result::Result<Asked<T>, CopyEnded>,
        cx: &Context<Self>,
    ) -> Task<std::result::Result<T, Error>> {
        self.ask_within(LIMIT, what, question, cx)
    }

    pub(crate) fn ask_within<T: 'static>(
        &self,
        limit: Duration,
        what: &'static str,
        question: impl FnOnce(
            &dyn LanguageServers,
        ) -> std::result::Result<Asked<T>, CopyEnded>,
        cx: &Context<Self>,
    ) -> Task<std::result::Result<T, Error>> {
        let asked = match &self.copy {
            Link::Open(copy) => question(copy.servers()),
            Link::Opening { .. } | Link::Gone => Err(CopyEnded),
        };
        let timer = cx.background_executor().timer(limit);
        cx.spawn(async move |_, _| {
            let answer = match asked {
                Ok(asked) => within(limit, timer, asked).await,
                Err(CopyEnded) => Err(Error::Ended),
            };
            answer.inspect_err(|error| log(what, error))
        })
    }

    /// The servers of the file can be others than before, or can do other things.
    pub fn look_for_servers(&mut self, cx: &mut Context<Self>) {
        // A large file has no colours and no help, for the same reason.
        if self.editor.is_none() || self.disk.too_large().is_some() {
            return;
        }
        let asked = self.ask("abilities", |it| it.abilities(), cx);
        self.servers.learning = Some(cx.spawn(async move |this, cx| {
            // Without an answer nothing is known, and the next event asks again.
            let Ok(abilities) = asked.await else {
                return;
            };
            let taken =
                this.update(cx, |this, cx| this.take_abilities(abilities, cx));
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed before its servers");
            }
        }));
    }

    /// The folder came in sight again. Its servers can have ended meanwhile, and the question starts them. While
    /// they go on, nothing is asked about the text again: others say that they have changed.
    pub fn return_to_servers(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_none() || self.disk.too_large().is_some() {
            return;
        }
        let asked = self.ask("abilities", |it| it.abilities(), cx);
        self.servers.learning = Some(cx.spawn(async move |this, cx| {
            let Ok(abilities) = asked.await else {
                return;
            };
            let taken = this.update(cx, |this, cx| {
                if this.servers.abilities != abilities {
                    this.take_abilities(abilities, cx);
                }
            });
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed before its servers");
            }
        }));
    }

    fn take_abilities(&mut self, abilities: Abilities, cx: &mut Context<Self>) {
        let Some((editor, _)) = self.editor.clone() else {
            return;
        };
        if self.servers.provider.is_none() || self.servers.abilities != abilities {
            let provider = Provider::new(abilities.clone(), cx);
            editor.update(cx, |editor, _| provider.connect(editor.lsp_mut()));
            self.servers.provider = Some(provider);
            self.servers.abilities = abilities;
            self.refresh(cx);
        }
        // Another server can have come in place of one that could do the same.
        editor.update(cx, EditorState::refresh);
        self.look_at_colours(Duration::ZERO, cx);
    }

    /// The servers have learnt more of the project, so the hints and the colours can be others.
    pub fn servers_know_more(&mut self, cx: &mut Context<Self>) {
        if self.servers.provider.is_none() || self.servers.asking_again.is_some() {
            return;
        }
        self.servers.asking_again = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BEFORE_AGAIN).await;
            let asked = this.update(cx, |this, cx| {
                this.servers.asking_again = None;
                if let Some((editor, _)) = &this.editor {
                    editor.update(cx, EditorState::refresh);
                }
                this.look_at_colours(Duration::ZERO, cx);
            });
            if let Err(error) = asked {
                tracing::debug!(%error, "a document was closed before it asked again");
            }
        }));
    }

    /// Whether the document has this text now, without a letter that is being composed.
    fn has_text(&self, text: &Rope) -> bool {
        edits::is_same(self.history.text(), text)
    }

    /// The text was edited, and the copy knows it.
    pub(crate) fn servers_after_edit(
        &mut self,
        event: &InputEditsEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(provider) = self.servers.provider.clone() else {
            return;
        };
        provider.has_edits.set(true);
        let edits = event.edits().iter().map(|(edit, _)| edit);
        let is_empty = |it: &Range<usize>| it.is_empty();
        let marks = edits
            .filter(|it| it.new_end_byte == it.start_byte)
            .map(|it| it.start_byte..it.old_end_byte);
        if let Some(place) = completions::marked(marks, is_empty) {
            // An undo makes the same edits, and must not bring the import again.
            let offered = provider.offered.take();
            let chosen = offered.as_ref().and_then(|it| it.chosen(place));
            if let Some(item) = chosen.cloned() {
                self.finish_completion(&item, cx);
            }
        }
        self.look_at_colours(BEFORE_COLOURS, cx);
    }

    /// Adds the edits that the server has not sent with the list, such as an import. The user can be
    /// writing on meanwhile.
    fn finish_completion(&mut self, item: &ServerItem, cx: &mut Context<Self>) {
        let item = item.clone();
        self.servers.resolving = Some(cx.spawn(async move |this, cx| {
            let mut left = 5;
            let (revision, changes) = loop {
                let asked = this.update(cx, |this, cx| {
                    let question = |it: &dyn LanguageServers| {
                        it.resolve_completion(&item)
                    };
                    (this.revision(), this.ask("completion", question, cx))
                });
                let Ok((revision, asked)) = asked else {
                    return;
                };
                match asked.await {
                    Ok(changes) => break (revision, changes),
                    // The accepted word is a change of the text, which some servers read first.
                    Err(Error::OutOfStep) if left > 0 => left -= 1,
                    Err(_) => return,
                }
                cx.background_executor().timer(BEFORE_RETRY).await;
            };
            let edit = EditOfFile {
                path: String::new(),
                revision: Some(revision),
                changes,
            };
            let made = this.update(cx, |this, cx| {
                match this.plan(&edit, None, cx) {
                    Ok(edits) => this.change(&edits, cx),
                    Err(why) => tracing::warn!(
                        path = %this.path, why,
                        "the import of a completion was not added"
                    ),
                }
            });
            if let Err(error) = made {
                tracing::debug!(%error, "a document was closed before its import came");
            }
        }));
    }

    // The colours

    fn look_at_colours(&mut self, pause: Duration, cx: &mut Context<Self>) {
        if !self.servers.abilities.colours {
            self.show_colours(Vec::new(), cx);
            return;
        }
        // Dropping the last look gives its question up.
        self.servers.colours.look = Some(cx.spawn(async move |this, cx| {
            if !pause.is_zero() {
                cx.background_executor().timer(pause).await;
            }
            let asked = this.update(cx, |this, cx| {
                let text = this.history.text().clone();
                (text, this.ask("colours", |it| it.colours(), cx))
            });
            let Ok((text, asked)) = asked else {
                return;
            };
            // The old ones stay. A server that was busy says when it knows more.
            let Ok(coloured) = asked.await else {
                return;
            };
            let taken = this.update(cx, |this, cx| {
                if this.has_text(&text) {
                    let marks = coloured.into_iter().filter_map(|it| {
                        Some((it.range, convert::colour_of(&it.kind)?))
                    });
                    this.show_colours(marks.collect(), cx);
                }
            });
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed before its colours came");
            }
        }));
    }

    fn show_colours(
        &mut self,
        marks: Vec<(Range<usize>, &'static str)>,
        cx: &mut Context<Self>,
    ) {
        let colours = &mut self.servers.colours;
        if marks.is_empty() && colours.names.is_empty() {
            return;
        }
        let Some((editor, _)) = &self.editor else {
            return;
        };
        // While a letter is composed, the editor has another text. The edit after it asks again.
        if editor.read(cx).is_composing() {
            return;
        }
        let collection = colours.marks.get_or_insert_with(|| {
            editor.update(cx, |editor, cx| {
                editor.create_decorations_collection(Vec::new(), cx)
            })
        });
        colours.names = marks.iter().map(|(_, name)| *name).collect();
        let theme = cx.theme().highlight_theme.clone();
        let marks = marks.into_iter().map(|(range, name)| {
            // One that the theme does not know keeps its place, so that the names stay in order.
            TextDecoration::new(range, theme.style(name).unwrap_or_default())
        });
        collection.set(marks.collect(), cx);
    }

    /// The colours are in the marks, so another theme needs others.
    pub(crate) fn theme_changed(&mut self, cx: &mut Context<Self>) {
        let colours = &self.servers.colours;
        let Some(marks) = &colours.marks else {
            return;
        };
        let ranges = marks.get_ranges(cx);
        // A mark whose text was deleted is gone, and it is not known which one it was.
        if ranges.len() != colours.names.len() {
            return self.look_at_colours(Duration::ZERO, cx);
        }
        let marks = ranges.into_iter().zip(colours.names.clone());
        self.show_colours(marks.collect(), cx);
    }

    /// The names that have a colour by their meaning now, and which one.
    pub fn coloured(&self, cx: &App) -> Vec<(Range<usize>, &'static str)> {
        let marks = self.servers.colours.marks.as_ref();
        let ranges = marks.map_or_default(|it| it.get_ranges(cx));
        let names = self.servers.colours.names.iter().copied();
        ranges.into_iter().zip(names).collect()
    }

    // Edits that the servers want

    /// What the edit does with the text of now, or why it cannot be done. It changes nothing yet, so
    /// that an edit of more files can be given up as a whole. The ranges of an edit that does not say
    /// its revision are of the text with the number `asked`, or of the text of now.
    ///
    /// # Errors
    ///
    /// Why the edit cannot be done, in words for the user.
    pub fn plan(
        &self,
        edit: &EditOfFile,
        asked: Option<u64>,
        cx: &App,
    ) -> std::result::Result<Vec<(Range<usize>, String)>, String> {
        if self.state.is_read_only {
            return Err("it cannot be written".to_string());
        }
        let editor = self.editor.as_ref();
        if editor.is_some_and(|(editor, _)| editor.read(cx).is_composing()) {
            return Err("a letter is being written in it".to_string());
        }
        let changed = || "its text has changed meanwhile".to_string();
        let places = self
            .history
            .places(In::Revision(edit.revision.or(asked)))
            .map_err(|NotKnown| changed())?;
        let mut all = Vec::with_capacity(edit.changes.len());
        for change in &edit.changes {
            let range = places.now(&change.range).ok_or_else(changed)?;
            all.push((range, change.text.clone()));
        }
        // Those at one place stay in the order that the server has sent them in.
        all.sort_by_key(|(range, _)| (range.start, range.end));
        let mut edits: Vec<(Range<usize>, String)> = Vec::with_capacity(all.len());
        for (range, text) in all {
            match edits.last_mut() {
                Some((last, _)) if last.end > range.start => {
                    return Err("two of the edits are over each other".to_string());
                }
                // The kit would write the last one of them first.
                Some((last, before))
                    if last.start == last.end && last.end == range.start =>
                {
                    last.end = range.end;
                    before.push_str(&text);
                }
                _ => edits.push((range, text)),
            }
        }
        let text = self.history.text();
        edits.retain(|(range, new)| text.slice(range.clone()) != new.as_str());
        Ok(edits)
    }

    /// Makes the edits of [`Self::plan`], as one step to undo. They are not saved.
    pub fn change(
        &mut self,
        edits: &[(Range<usize>, String)],
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() {
            return;
        }
        if let Some((editor, window)) = self.editor.clone() {
            let made = window.update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    disk::edit(editor, edits, window, cx);
                });
            });
            if let Err(error) = made {
                tracing::debug!(%error, "a file was edited after its window was closed");
            }
            return;
        }
        // The editor is made when the file is first shown, and it begins with the text from before.
        let before = self.history.text().clone();
        let mut after = before.clone();
        for (range, new) in edits.iter().rev() {
            after.replace(range.clone(), new);
        }
        self.begins_with.get_or_insert_with(|| before.clone());
        let span = Span::between(&before, &after, None);
        self.follow(span.map(|span| (span, &after)), cx);
        self.refresh(cx);
    }

    /// The byte at a place of a server.
    #[must_use]
    pub fn offset_of(&self, at: Utf16Position) -> usize {
        offset_at(self.history.text(), at)
    }

    /// The place of the caret for a server, and the word there.
    pub fn name_at_caret(&self, cx: &App) -> Option<(Utf16Position, String)> {
        let (editor, _) = self.editor.as_ref()?;
        let editor = editor.read(cx);
        let text = editor.text();
        let offset = text.position_to_offset(&editor.cursor_position());
        let word = text.word_range(offset).map(|it| text.slice(it).to_string());
        Some((convert::utf16(text, offset), word.unwrap_or_default()))
    }

    /// The part of the line `number`, from zero, that is at a place of a server, in its bytes. With
    /// the line itself.
    #[must_use]
    pub fn line_with(&self, place: &Range<Utf16Position>) -> (String, Range<usize>) {
        let text = self.history.text();
        let row = place.start.line as usize;
        let line = if row < text.lines_len() {
            text.slice_line(row).to_string()
        } else {
            String::new()
        };
        let line = line.trim_end_matches(['\r', '\n']).to_string();
        let range = in_line(&line, place);
        (line, range)
    }

    /// The line and the column of the caret, in characters and from one.
    pub fn caret(&self, cx: &App) -> Option<(usize, usize)> {
        let (editor, _) = self.editor.as_ref()?;
        let at = editor.read(cx).cursor_position();
        Some((at.line as usize + 1, at.character as usize + 1))
    }
}

/// Answers the editor for one document, as long as its servers can do the same.
/// The kit gets a copy for each of its traits.
#[derive(Clone)]
struct Provider(Rc<Inner>);

impl Deref for Provider {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

struct Inner {
    document: WeakEntity<Document>,
    abilities: Abilities,
    offered: RefCell<Option<Offered>>,
    /// The actions in the menu. The kit gives the index back.
    actions: RefCell<Vec<CodeAction>>,
    /// The last definitions. The kit goes to the first of them, whatever their number is.
    found: RefCell<Vec<Definition>>,
    /// The text was edited since the hints were asked for the last time.
    has_edits: Cell<bool>,
}

type Answered<T> = Task<gpui_kit::Result<T>>;

impl Provider {
    fn new(abilities: Abilities, cx: &Context<Document>) -> Self {
        Self(Rc::new(Inner {
            document: cx.weak_entity(),
            abilities,
            offered: RefCell::new(None),
            actions: RefCell::new(Vec::new()),
            found: RefCell::new(Vec::new()),
            has_edits: Cell::new(false),
        }))
    }

    /// Gives the editor only what a server answers. The kit asks for the rest in vain otherwise.
    fn connect(&self, lsp: &mut Lsp) {
        let it = &self.abilities;
        lsp.completion_provider = it.completes.then(|| Rc::new(self.clone()) as _);
        lsp.hover_provider = it.hovers.then(|| Rc::new(self.clone()) as _);
        lsp.definition_provider = it.defines.then(|| Rc::new(self.clone()) as _);
        lsp.signature_help_provider =
            it.explains_calls.then(|| Rc::new(self.clone()) as _);
        lsp.document_highlight_provider =
            it.highlights.then(|| Rc::new(self.clone()) as _);
        lsp.rename_provider = it.renames.then(|| Rc::new(self.clone()) as _);
        lsp.inlay_hint_provider = it.hints.then(|| Rc::new(self.clone()) as _);
        lsp.code_action_providers = if it.acts {
            vec![Rc::new(self.clone())]
        } else {
            Vec::new()
        };
        lsp.set_completion_highlighter(Rc::new(highlight_characters));
        lsp.completion_menu.max_width = px(480.);
        let (this, document) = (self.clone(), self.document.clone());
        lsp.show_document = Some(Rc::new(move |params, _, cx| {
            let Some((path, at)) = convert::target(params) else {
                return false;
            };
            let found = this.found.borrow();
            let is_of_them =
                |it: &Definition| it.path == path && it.range.start == at;
            let wish = if found.len() > 1 && found.iter().any(is_of_them) {
                Wish::Choose(found.clone())
            } else {
                Wish::Show { path, at }
            };
            // The editor is in use now, and another place in it can be the target.
            let document = document.clone();
            cx.defer(move |cx| {
                let shown = document.update(cx, |_, cx| cx.emit(wish));
                if let Err(error) = shown {
                    tracing::debug!(%error, "a document was closed before a jump");
                }
            });
            true
        }));
    }

    /// Asks about `text`, unless the document has another one by the time the question is its turn or
    /// when the answer comes. It cannot ask at once: the kit calls in the middle of an edit, which
    /// the document has not heard of yet.
    fn ask<T: 'static>(
        &self,
        what: &'static str,
        text: &Rope,
        pause: Duration,
        question: impl FnOnce(
            &dyn LanguageServers,
        ) -> std::result::Result<Asked<T>, CopyEnded>
        + 'static,
        cx: &App,
    ) -> Answered<T> {
        let (document, text) = (self.document.clone(), text.clone());
        cx.spawn(async move |cx| {
            if !pause.is_zero() {
                cx.background_executor().timer(pause).await;
            }
            let asked = document.update(cx, |document, cx| {
                let is_same = document.has_text(&text);
                is_same.then(|| document.ask(what, question, cx))
            })?;
            let changed = || anyhow!("the text has changed");
            let answer = asked.ok_or_else(changed)?.await;
            let answer = answer.map_err(|error| anyhow!(error.to_string()))?;
            let is_same = document.read_with(cx, |it, _| it.has_text(&text))?;
            is_same.then_some(answer).ok_or_else(changed)
        })
    }

    /// Tells the document of what it cannot do by itself.
    fn wish(&self, wish: Wish, cx: &App) -> Answered<()> {
        let document = self.document.clone();
        cx.spawn(async move |cx| document.update(cx, |_, cx| cx.emit(wish)))
    }
}

/// Whether what was written ends with one of the texts.
fn ends_with(written: &str, triggers: &[String]) -> bool {
    let mut triggers = triggers.iter();
    triggers.any(|it| !it.is_empty() && written.ends_with(it.as_str()))
}

impl CompletionProvider for Provider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: lsp_types::CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<lsp_types::CompletionResponse> {
        use lsp_types::{CompletionResponse, CompletionTriggerKind};
        let shown = |items| Ok(CompletionResponse::Array(items));
        let start = completions::word_before(text, offset);
        let word = text.slice(start..offset).to_string();
        let is_asked = trigger.trigger_kind == CompletionTriggerKind::INVOKED;
        let before = text.chars_at(offset).reversed().next();
        let typed = before.map(String::from).filter(|it| {
            word.is_empty() && ends_with(it, &self.abilities.completion_triggers)
        });
        // A number is no name, and an empty place offers all that there is.
        let is_number = word.starts_with(|it: char| it.is_numeric());
        if is_number || (word.is_empty() && typed.is_none() && !is_asked) {
            self.offered.take();
            return Task::ready(shown(Vec::new()));
        }

        // The word goes on, so what is known serves until the server says more. Without it the menu
        // would blink with each letter.
        let known = self.offered.take().filter(|it| it.is_for(text, offset));
        let (interim, is_whole) = match known {
            Some(mut known) => {
                let items = known.show(text, offset);
                let is_whole = !known.is_incomplete;
                self.offered.replace(Some(known));
                (items, is_whole)
            }
            None => (Vec::new(), false),
        };
        if is_whole {
            return Task::ready(shown(interim));
        }
        let at = convert::utf16(text, offset);
        // The question is asked in the order of the tasks, so after the menu is there.
        let menu = self.document.clone();
        let (this, text) = (self.clone(), text.clone());
        let asked = self.ask(
            "completions",
            &text,
            Duration::ZERO,
            move |it| it.complete(at, typed),
            cx,
        );
        cx.spawn(async move |cx| {
            if !interim.is_empty() {
                let items = interim.clone();
                menu.update(cx, |document, cx| {
                    let editor = document.editor.as_ref().map(|it| &it.0);
                    let editor = editor.filter(|_| document.has_text(&text));
                    if let Some(editor) = editor {
                        editor.update(cx, |editor, cx| {
                            editor.present_completion_items(start, word, items, cx);
                        });
                    }
                })?;
            }
            let answer: Completions = match asked.await {
                Ok(answer) => answer,
                Err(error) if interim.is_empty() => return Err(error),
                Err(_) => return shown(interim),
            };
            let can_resolve = this.abilities.resolves_completions;
            let mut offered = Offered::new(&text, offset, answer, can_resolve);
            let items = offered.show(&text, offset);
            this.offered.replace(Some(offered));
            shown(items)
        })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        let last = new_text.chars().next_back();
        last.is_some_and(|it| it.is_alphanumeric() || it == '_')
            || ends_with(new_text, &self.abilities.completion_triggers)
    }
}

impl HoverProvider for Provider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Option<lsp_types::Hover>> {
        let at = convert::utf16(text, offset);
        let asked =
            self.ask("hover", text, Duration::ZERO, move |it| it.hover(at), cx);
        let text = text.clone();
        cx.spawn(async move |_| {
            let hover = asked.await?;
            Ok(hover.map(|it| convert::hover(&text, it)))
        })
    }
}

impl DefinitionProvider for Provider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Vec<lsp_types::LocationLink>> {
        let at = convert::utf16(text, offset);
        let question = move |it: &dyn LanguageServers| it.definitions(at);
        let asked = self.ask("definitions", text, Duration::ZERO, question, cx);
        let (this, text) = (self.clone(), text.clone());
        cx.spawn(async move |_| {
            let mut found = asked.await?;
            // More servers of one file can know the same place.
            let mut known = Vec::new();
            found.retain(|it| {
                let place = (it.path.clone(), it.range.start);
                let is_new = !known.contains(&place);
                known.push(place);
                is_new
            });
            this.found.replace(found.clone());
            let links = found.iter().filter_map(|it| convert::definition(&text, it));
            Ok(links.collect())
        })
    }
}

impl SignatureHelpProvider for Provider {
    fn signature_help(
        &self,
        text: &Rope,
        offset: usize,
        context: lsp_types::SignatureHelpContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Option<lsp_types::SignatureHelp>> {
        let at = convert::utf16(text, offset);
        let typed = context.trigger_character;
        let question = move |it: &dyn LanguageServers| it.signatures(at, typed);
        let asked = self.ask("signatures", text, Duration::ZERO, question, cx);
        cx.spawn(async move |_| Ok(asked.await?.map(convert::signatures)))
    }

    fn is_signature_help_trigger(
        &self,
        _: usize,
        new_text: &str,
        _: &mut App,
    ) -> bool {
        ends_with(new_text, &self.abilities.signature_triggers)
    }
}

impl DocumentHighlightProvider for Provider {
    fn document_highlights(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Vec<lsp_types::DocumentHighlight>> {
        let at = convert::utf16(text, offset);
        let question = move |it: &dyn LanguageServers| it.highlights(at);
        let asked = self.ask("highlights", text, Duration::ZERO, question, cx);
        let text = text.clone();
        cx.spawn(async move |_| {
            let found = asked.await?;
            let all = found.iter().map(|it| convert::highlight(&text, it));
            Ok(all.collect())
        })
    }
}

impl InlayHintProvider for Provider {
    fn inlay_hints(
        &self,
        text: &Rope,
        _: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Vec<lsp_types::InlayHint>> {
        let pause = if self.has_edits.get() {
            BEFORE_HINTS
        } else {
            Duration::ZERO
        };
        let asked = self.ask("hints", text, pause, |it| it.hints(), cx);
        let (this, text) = (self.clone(), text.clone());
        cx.spawn(async move |_| {
            let hints = asked.await?;
            this.has_edits.set(false);
            let hints = hints.into_iter().map(|it| convert::hint(&text, it));
            Ok(hints.collect())
        })
    }
}

impl CodeActionProvider for Provider {
    fn id(&self) -> SharedString {
        "servers".into()
    }

    fn code_actions(
        &self,
        state: Entity<EditorState>,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Vec<lsp_types::CodeAction>> {
        let text = state.read(cx).text().clone();
        let at = convert::utf16_range(&text, &range);
        let known = self.document.read_with(cx, |document, _| {
            document.marks.at(&range, document.history.text())
        });
        let diagnostics: Vec<CodeDiagnostic> = match known {
            Ok(known) => known,
            Err(error) => return Task::ready(Err(error)),
        };
        let question = move |it: &dyn LanguageServers| it.actions(at, diagnostics);
        let asked = self.ask("actions", &text, Duration::ZERO, question, cx);
        let this = self.clone();
        cx.spawn(async move |cx| {
            let actions = asked.await?;
            if actions.is_empty() {
                this.document.update(cx, |_, cx| cx.emit(Wish::NoActions))?;
            }
            let items = actions.iter().enumerate().map(|(index, it)| {
                let disabled = it.disabled.clone();
                lsp_types::CodeAction {
                    title: it.title.clone(),
                    disabled: disabled
                        .map(|reason| lsp_types::CodeActionDisabled { reason }),
                    data: Some(index.into()),
                    ..lsp_types::CodeAction::default()
                }
            });
            let items = items.collect();
            this.actions.replace(actions);
            Ok(items)
        })
    }

    fn perform_code_action(
        &self,
        state: Entity<EditorState>,
        action: lsp_types::CodeAction,
        _: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<()> {
        let index = action.data.and_then(|it| it.as_u64());
        let actions = self.actions.borrow();
        let index = index.and_then(|it| usize::try_from(it).ok());
        let Some(action) = index.and_then(|it| actions.get(it)) else {
            tracing::error!("the chosen action is not one of the offered");
            return Task::ready(Ok(()));
        };
        let action = action.item.clone();
        let (document, editor) = (self.document.clone(), state.downgrade());
        // The menu is closed first. The kit holds the editor now.
        cx.spawn(async move |cx| {
            let text = editor.read_with(cx, |it, _| it.text().clone())?;
            document.update(cx, |document, cx| {
                if document.has_text(&text) {
                    let revision = document.history.revision();
                    cx.emit(Wish::Act { action, revision });
                }
            })
        })
    }
}

impl RenameProvider for Provider {
    fn rename(
        &self,
        text: &Rope,
        offset: usize,
        new_name: &str,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Vec<lsp_types::TextEdit>> {
        let (sender, end) = oneshot::channel();
        let wish = Wish::Rename {
            at: convert::utf16(text, offset),
            new_name: new_name.to_string(),
            end: RenameEnd(Rc::new(Cell::new(Some(sender)))),
        };
        let told = self.wish(wish, cx);
        cx.spawn(async move |_| {
            told.await?;
            match end.await {
                // The document was edited with the others, which has closed the field.
                Ok(Ok(())) => Ok(Vec::new()),
                Ok(Err(why)) => Err(anyhow!(why)),
                Err(oneshot::Canceled) => Err(anyhow!("The rename was given up")),
            }
        })
    }

    fn prepare_rename(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Answered<Option<lsp_types::PrepareRenameResponse>> {
        if !self.abilities.prepares_rename {
            let word = lsp::RenameTarget::default();
            let target = convert::rename_target(text, word);
            return Task::ready(Ok(Some(target)));
        }
        let at = convert::utf16(text, offset);
        let question = move |it: &dyn LanguageServers| it.prepare_rename(at);
        let asked = self.ask("rename", text, Duration::ZERO, question, cx);
        let text = text.clone();
        cx.spawn(async move |_| {
            let target = asked.await?;
            Ok(target.map(|it| convert::rename_target(&text, it)))
        })
    }
}

impl Document {
    /// Asks for the edits of all files that a rename makes. The answer is for the text of now.
    pub fn ask_rename(
        &self,
        at: Utf16Position,
        new_name: &str,
        cx: &Context<Self>,
    ) -> Task<std::result::Result<FilesEdit, Error>> {
        self.ask("rename", |it| it.rename(at, new_name), cx)
    }
}

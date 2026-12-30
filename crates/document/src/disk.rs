//! The text of a document and the file on the disk: the save, and what other programs do to the file.
//!
//! ```text
//!  edits ─▶ unsaved ── save ─▶ written: the disk has what was sent, what came since is unsaved
//!                        ├──▶ refused: the disk has something else ─▶ in conflict
//!                        └──▶ broken off: the disk has a part of it
//!
//!  the file has changed ─▶ it is read again ─┬─ nothing is unsaved ─▶ the text takes it as an edit
//!                                            └─ something is ─▶ in conflict, the user decides
//! ```
//!
//! What a save may write over is the state of the disk that the text comes from, its origin. The
//! backend compares it right before the write. Neither text gives way to the other without an answer
//! of the user.

use domain::{BackendError, CopyError, DocumentOrigin, OnDisk, Saved};
use futures::channel::oneshot;
use gpui_kit::component::input::EditorState;
use gpui_kit::component::{Rope, RopeExt};
use gpui_kit::{
    App, AppContext, Context, EntityInputHandler, Task, WeakEntity, Window,
};
use lsp::CopyEnded;

use crate::edits::{self, LineEnding, Span};
use crate::limits::{self, TooLarge};
use crate::{Document, DocumentState, Link};

/// What is wrong between the text and the disk. The user has to know of it, and mostly to decide.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// Another program has written the file, and the text has what was not saved.
    Changed,
    /// Another program has put there something that cannot be shown.
    Unreadable(String),
    Gone,
    /// A save has failed after it had begun to write.
    Broken(String),
}

/// Why a text was not saved.
#[derive(Clone, Debug, PartialEq)]
pub enum NotSaved {
    /// Another program has written the file, see [`Trouble::Changed`].
    Refused,
    /// What the disk has now is only a part of the text.
    Broken(String),
    /// Nothing was written.
    Failed(BackendError),
}

type End = oneshot::Sender<std::result::Result<(), NotSaved>>;

/// The file as it is known here.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the text, the rights and the reads change apart from each other"
)]
pub(crate) struct Disk {
    /// What the text comes from.
    origin: DocumentOrigin,
    /// The text on the disk, `None` when it is not known, as after a save that broke off.
    text: Option<Rope>,
    /// Whether the text is another than that. Asked at each key, so it is kept.
    differs: bool,
    /// The length of the text as it was read the last time.
    read: usize,
    /// What the save makes of all line breaks.
    ending: LineEnding,
    is_read_only: bool,
    against: Option<Against>,
    save: Option<Save>,
    /// Those who asked for a save while another one was under way: it writes an older text.
    next_save: Vec<End>,
    reading: Option<Task<()>>,
    /// The file has to be read again once the save has ended.
    read_later: bool,
    /// The user has given up the text with this number for that of the disk.
    given_up: Option<u64>,
    /// The text is on its way from the disk to the editor, and the copy is to be told then.
    is_reloading: bool,
}

/// What is on the disk in place of what the text comes from.
enum Against {
    Text {
        text: Rope,
        origin: DocumentOrigin,
    },
    Unreadable {
        reason: String,
        origin: DocumentOrigin,
    },
    Gone,
    Broken(String),
}

/// The save under way.
struct Save {
    ends: Vec<End>,
    /// It was sent again already, after the copy had to be mended.
    is_second: bool,
    task: Option<Task<()>>,
}

/// What was read from the disk, with what the text has to do to be the same.
enum Found {
    Text {
        text: Rope,
        edits: Vec<(std::ops::Range<usize>, String)>,
        origin: DocumentOrigin,
        is_read_only: bool,
    },
    Unreadable {
        reason: String,
        origin: DocumentOrigin,
    },
    Gone,
}

impl Disk {
    pub fn new(text: &Rope, origin: DocumentOrigin, is_read_only: bool) -> Self {
        Self {
            origin,
            text: Some(text.clone()),
            differs: false,
            read: text.len(),
            ending: LineEnding::of(text),
            is_read_only,
            against: None,
            save: None,
            next_save: Vec::new(),
            reading: None,
            read_later: false,
            given_up: None,
            is_reloading: false,
        }
    }

    pub(crate) fn share(&mut self, text: &Rope) {
        if !self.differs {
            self.text = Some(text.clone());
        }
    }

    /// What the editor does not do with the text that was read.
    pub(crate) fn too_large(&self) -> Option<TooLarge> {
        TooLarge::of(self.read)
    }

    pub fn origin(&self) -> &DocumentOrigin {
        &self.origin
    }

    pub(crate) fn ending(&self) -> LineEnding {
        self.ending
    }

    /// Whether a save would write something, as far as it is known.
    pub(crate) fn takes_save(&self) -> bool {
        self.differs && self.against.is_none()
    }

    /// The save under way goes on with the end of the task.
    pub(crate) fn save_waits_for(&mut self, task: Task<()>) {
        if let Some(save) = &mut self.save {
            save.task = Some(task);
        }
    }

    fn compare(&mut self, text: &Rope) {
        let known = self.text.as_ref();
        self.differs = known.is_none_or(|known| !edits::is_same(known, text));
    }
}

impl Document {
    /// Looks whether the text is that of the disk now.
    pub(crate) fn text_changed(&mut self, cx: &mut Context<Self>) {
        self.disk.compare(self.history.text());
        if self.disk.differs {
            return;
        }
        let revision = self.history.revision();
        let text = self.history.text().clone();
        self.history.is_on_disk(&text, revision);
        if std::mem::take(&mut self.disk.is_reloading) {
            let told = match &self.copy {
                Link::Open(copy) => copy.took_disk_text(),
                Link::Opening { .. } | Link::Gone => Ok(()),
            };
            self.after_telling(told, cx);
        }
    }

    #[must_use]
    pub fn line_ending(&self) -> LineEnding {
        self.disk.ending
    }

    /// Ends all lines so, from now on. It is one step to undo, and the next save puts right what was
    /// undone.
    pub fn set_line_ending(&mut self, ending: LineEnding, cx: &mut Context<Self>) {
        self.disk.ending = ending;
        // The window is in use just now, as by the menu that was clicked.
        let this = cx.weak_entity();
        cx.defer(move |cx| settle(&this, cx));
        cx.notify();
    }

    /// Tells of the state when it is another one than the last time.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let is_unsaved = self.disk.differs || self.is_composing(cx);
        let trouble = self.disk.against.as_ref().map(|against| match against {
            Against::Text { .. } => Trouble::Changed,
            Against::Unreadable { reason, .. } => {
                Trouble::Unreadable(reason.clone())
            }
            Against::Gone => Trouble::Gone,
            Against::Broken(message) => Trouble::Broken(message.clone()),
        });
        let has_text = self.history.text().len() > 0;
        let too_large = self.disk.too_large();
        let state = DocumentState {
            is_unsaved,
            is_saving: self.disk.save.is_some(),
            is_read_only: self.disk.is_read_only
                || too_large.is_some_and(|it| it.is_read_only),
            too_large,
            is_only_here: is_unsaved || (trouble.is_some() && has_text),
            trouble,
            has_changes: self.has_changes(),
            servers: self.servers.abilities.clone(),
        };
        if state == self.state {
            return;
        }
        if let Some((editor, _)) = &self.editor {
            let is_read_only = state.is_read_only;
            let loses_colours =
                too_large.is_some() && self.state.too_large.is_none();
            editor.update(cx, |editor, cx| {
                editor.set_readonly(is_read_only, cx);
                if loses_colours {
                    editor.set_highlighter_factory(limits::no_colours(), cx);
                }
            });
        }
        self.state = state.clone();
        cx.emit(state);
        cx.notify();
    }

    pub(crate) fn is_composing(&self, cx: &App) -> bool {
        let editor = self.editor.as_ref();
        editor.is_some_and(|(editor, _)| editor.read(cx).is_composing())
    }

    /// The text comes from another state of the disk now.
    fn tell_origin(&mut self, cx: &mut Context<Self>) {
        // One that is being opened again gets it then.
        if let Link::Open(copy) = &self.copy {
            let told = copy.comes_from(&self.disk.origin);
            self.after_telling(told, cx);
        }
    }

    // The save

    /// Writes the text to the file. The answer comes once it is there, or says why it is not. What
    /// is written meanwhile stays unsaved. A letter that is being composed is taken as written.
    pub fn save(
        &mut self,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<std::result::Result<(), NotSaved>> {
        let (end, ended) = oneshot::channel();
        self.disk.next_save.push(end);
        if self.disk.save.is_none() {
            self.begin_save(cx);
        }
        ended
    }

    /// The end of the save under way, if there is one.
    pub fn wait_for_save(
        &mut self,
    ) -> Option<oneshot::Receiver<std::result::Result<(), NotSaved>>> {
        let save = self.disk.save.as_mut()?;
        let (end, ended) = oneshot::channel();
        save.ends.push(end);
        Some(ended)
    }

    fn begin_save(&mut self, cx: &mut Context<Self>) {
        self.disk.save = Some(Save {
            ends: std::mem::take(&mut self.disk.next_save),
            is_second: false,
            task: None,
        });
        // What is read now can be older than what is about to be written.
        if self.disk.reading.take().is_some() {
            self.disk.read_later = true;
        }
        self.refresh(cx);
        // The window can be in use just now, as by the button that has been clicked. The edits of
        // the first step are heard of before the second one.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            settle(&this, cx);
            cx.defer(move |cx| {
                let sent = this.update(cx, Document::format_and_save);
                if let Err(error) = sent {
                    tracing::debug!(%error, "a document was closed before its save");
                }
            });
        });
    }

    pub(crate) fn send_save(&mut self, cx: &mut Context<Self>) {
        if !self.disk.differs && self.disk.against.is_none() {
            return self.end_save(&Ok(()), cx);
        }
        let copy = match &self.copy {
            Link::Open(copy) => copy,
            // It goes on from `copy_is_back`.
            Link::Opening { .. } => return,
            Link::Gone => return self.open_again(cx),
        };
        let (text, revision) =
            (self.history.text().clone(), self.history.revision());
        let Ok(answer) = copy.save(revision) else {
            return self.after_telling(Err(CopyEnded), cx);
        };
        let task = cx.spawn(async move |this, cx| {
            let end = cx.background_spawn(async move { answer() }).await;
            let taken = this.update(cx, |this, cx| {
                this.save_answered(&text, revision, end, cx);
            });
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed while it was saved");
            }
        });
        if let Some(save) = &mut self.disk.save {
            save.task = Some(task);
        }
    }

    fn save_answered(
        &mut self,
        text: &Rope,
        revision: u64,
        end: std::result::Result<Saved, CopyError>,
        cx: &mut Context<Self>,
    ) {
        let save = self.disk.save.as_mut();
        let is_first =
            save.is_some_and(|it| !std::mem::replace(&mut it.is_second, true));
        let end = match end {
            Ok(Saved::Written(origin)) => {
                self.disk.origin = origin;
                self.disk.text = Some(text.clone());
                self.disk.against = None;
                self.history.is_on_disk(text, revision);
                self.disk.compare(self.history.text());
                Ok(())
            }
            Ok(Saved::Refused) => {
                tracing::warn!(path = %self.path, "a save was refused, the file has changed");
                self.disk.read_later = true;
                Err(NotSaved::Refused)
            }
            Ok(Saved::Broken { message, left }) => {
                tracing::error!(path = %self.path, reason = message, "a save broke off");
                self.disk.origin = left;
                self.disk.text = None;
                self.disk.differs = true;
                self.disk.against = Some(Against::Broken(message.clone()));
                Err(NotSaved::Broken(message))
            }
            // The last change was lost, which nothing has told until now.
            Err(CopyError::OutOfStep) if is_first => {
                self.resend(cx);
                return self.send_save(cx);
            }
            // It could have been written before the end. The second save finds its own text then.
            Err(CopyError::Ended) if is_first => {
                return self.after_telling(Err(CopyEnded), cx);
            }
            Err(error) => {
                let error = match error {
                    CopyError::Failed(error) => error,
                    CopyError::Ended | CopyError::OutOfStep => {
                        BackendError::refused(format!(
                            "{} cannot be saved now",
                            self.path
                        ))
                    }
                };
                self.save_failed(&error);
                Err(NotSaved::Failed(error))
            }
        };
        self.end_save(&end, cx);
    }

    fn save_failed(&mut self, error: &BackendError) {
        let cause = error as &(dyn std::error::Error + 'static);
        tracing::error!(path = %self.path, error = cause, "a document was not saved");
        // It can have been written all the same, when the answer did not come in time.
        self.disk.read_later = true;
    }

    fn end_save(
        &mut self,
        end: &std::result::Result<(), NotSaved>,
        cx: &mut Context<Self>,
    ) {
        let ends = self.disk.save.take().map_or_default(|it| it.ends);
        for waiting in ends {
            if waiting.send(end.clone()).is_err() {
                tracing::trace!("nobody waits for the end of a save");
            }
        }
        if !self.disk.next_save.is_empty() {
            return self.begin_save(cx);
        }
        self.refresh(cx);
        if std::mem::take(&mut self.disk.read_later) {
            self.read_disk(cx);
        }
    }

    /// The copy was lost and there is another one now, or [`Link::Gone`] after all.
    pub(crate) fn copy_is_back(&mut self, cx: &mut Context<Self>) {
        // Who has written while nobody watched is not known.
        self.disk.read_later = true;
        match (&self.copy, &self.disk.save) {
            (Link::Gone, _) => {
                let error = BackendError::refused(format!(
                    "{} cannot be saved now",
                    self.path
                ));
                self.copy_is_gone(error, cx);
            }
            (_, Some(_)) => self.send_save(cx),
            (_, None) => {
                self.disk.read_later = false;
                self.read_disk(cx);
            }
        }
    }

    pub(crate) fn copy_is_gone(
        &mut self,
        error: BackendError,
        cx: &mut Context<Self>,
    ) {
        if self.disk.save.is_some() {
            self.save_failed(&error);
            // Nobody is there to read the file either.
            self.disk.read_later = false;
            self.end_save(&Err(NotSaved::Failed(error)), cx);
        }
    }

    // What other programs do

    /// Reads the file again: another program has changed it, or could have.
    pub fn read_disk(&mut self, cx: &mut Context<Self>) {
        if self.disk.save.is_some() {
            self.disk.read_later = true;
            return;
        }
        let copy = match &self.copy {
            Link::Open(copy) => copy,
            // `copy_is_back` reads it.
            Link::Opening { .. } => return,
            Link::Gone => return self.open_again(cx),
        };
        let Ok(answer) = copy.read_disk() else {
            return self.after_telling(Err(CopyEnded), cx);
        };
        let (text, revision) =
            (self.history.text().clone(), self.history.revision());
        // One that was asked for before takes the end of the older one, which could be out of date.
        self.disk.reading = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move {
                answer().map(|on_disk| compared(&text, on_disk))
            });
            let found = found.await;
            let taken = this.update(cx, |this, cx| {
                this.disk.reading = None;
                match found {
                    Ok(found) => this.take_found(found, revision, cx),
                    Err(CopyError::Ended) => this.after_telling(Err(CopyEnded), cx),
                    Err(error) => {
                        this.disk.given_up = None;
                        tracing::warn!(path = %this.path, ?error, "a file cannot be read again");
                    }
                }
                this.refresh(cx);
            });
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed while its file was read");
            }
        }));
    }

    /// `found` was compared with the text of the number `revision`.
    fn take_found(&mut self, found: Found, revision: u64, cx: &mut Context<Self>) {
        let is_broken = matches!(self.disk.against, Some(Against::Broken(_)));
        // What was written after the answer of the user was not given up.
        let given_up = self.disk.given_up.take();
        let is_given_up = given_up == Some(self.history.revision());
        // Who has something unsaved has to be able to go on with it.
        if let Found::Text { is_read_only, .. } = &found {
            self.disk.is_read_only = *is_read_only && !self.disk.differs;
        }
        match found {
            Found::Gone => self.disk.against = Some(Against::Gone),
            // It is as it was, or again so.
            Found::Unreadable { origin, .. } | Found::Text { origin, .. }
                if origin == self.disk.origin && !is_given_up =>
            {
                if !is_broken {
                    self.disk.against = None;
                }
                // A copy that thinks otherwise would refuse each save.
                self.tell_origin(cx);
            }
            Found::Unreadable { reason, origin } => {
                self.disk.against = Some(Against::Unreadable { reason, origin });
            }
            Found::Text {
                text,
                edits,
                origin,
                ..
            } => {
                let is_composing = self.is_composing(cx);
                let is_same = edits::is_same(&text, self.history.text());
                let may_take = is_same || is_given_up || !self.disk.differs;
                if is_composing || !may_take {
                    self.disk.against = Some(Against::Text { text, origin });
                } else if revision != self.history.revision() {
                    // The edits are for a text from before.
                    self.disk.given_up = given_up;
                    self.read_disk(cx);
                } else {
                    self.disk.origin = origin;
                    self.disk.ending = LineEnding::of(&text);
                    self.disk.text = Some(text.clone());
                    self.disk.read = text.len();
                    self.disk.against = None;
                    self.disk.is_reloading = true;
                    self.tell_origin(cx);
                    self.take_text(&text, &edits, cx);
                }
            }
        }
    }

    /// Changes the text to `text` by the edits. In the editor it is one step to undo.
    fn take_text(
        &mut self,
        text: &Rope,
        edits: &[(std::ops::Range<usize>, String)],
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() {
            return self.text_changed(cx);
        }
        let Some((editor, window)) = self.editor.clone() else {
            let whole = Span::between(self.history.text(), text, None);
            self.follow(whole.map(|span| (span, text)), cx);
            return;
        };
        // The document hears of the edits right after this.
        let made = window.update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| edit(editor, edits, window, cx));
        });
        if let Err(error) = made {
            tracing::debug!(%error, "a file has changed after its window was closed");
        }
    }

    /// The answer of the user to a trouble: the text of the disk in place of the one here. An undo
    /// brings it back.
    pub fn take_disk(&mut self, cx: &mut Context<Self>) {
        self.disk.given_up = Some(self.history.revision());
        self.read_disk(cx);
    }

    /// The answer of the user to a trouble: the text here is the right one, and the next save writes
    /// it over what the user knows to be on the disk now.
    pub fn keep_mine(&mut self, cx: &mut Context<Self>) {
        match self.disk.against.take() {
            Some(Against::Text { text, origin }) => {
                self.disk.origin = origin;
                self.history.is_against(&text);
                self.disk.text = Some(text);
            }
            Some(Against::Unreadable { origin, .. }) => {
                self.disk.origin = origin;
                self.disk.text = None;
            }
            // A save needs no answer for these.
            against => {
                self.disk.against = against;
                return;
            }
        }
        self.disk.compare(self.history.text());
        self.tell_origin(cx);
        self.refresh(cx);
    }
}

fn compared(mine: &Rope, on_disk: OnDisk) -> Found {
    match on_disk {
        OnDisk::Text {
            text,
            origin,
            is_read_only,
        } => {
            let edits = edits::changes(&mine.to_string(), &text);
            Found::Text {
                edits,
                text: Rope::from(text),
                origin,
                is_read_only,
            }
        }
        OnDisk::Unreadable { reason, origin } => {
            Found::Unreadable { reason, origin }
        }
        OnDisk::NoFile => Found::Gone,
    }
}

/// Makes what the editor shows the text to be saved: ends the composing of a letter, and puts right
/// the line breaks of a file that has the same on all its lines. The kit writes `\n` for each Enter,
/// and what is pasted has its own.
///
/// Before the save and not at the edit: there it would be a step to undo of its own after each Enter,
/// and each undo of it would be put right again. This is one step, and it takes what was pasted too.
fn settle(document: &WeakEntity<Document>, cx: &mut App) {
    let Some(document) = document.upgrade() else {
        return;
    };
    let it = document.read(cx);
    let ending = it.disk.ending;
    let Some((editor, window)) = it.editor.clone() else {
        return;
    };
    let settled = window.update(cx, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            if editor.is_composing() {
                editor.unmark_text(window, cx);
            }
            let breaks = ending.put_right(editor.text());
            edit(editor, &breaks, window, cx);
        });
    });
    if let Err(error) = settled {
        tracing::debug!(%error, "a document is saved after its window was closed");
    }
}

/// Makes the edits as one step to undo. The carets and what is in sight stay at their text.
pub(crate) fn edit(
    editor: &mut EditorState,
    edits: &[(std::ops::Range<usize>, String)],
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    if edits.is_empty() {
        return;
    }
    let (ranges, reversed): (Vec<_>, Vec<_>) =
        editor.selections().into_iter().unzip();
    let carets = edits::follow(ranges, edits);
    let carets = carets.into_iter().zip(reversed).collect();

    let mut offset = editor.scroll_offset();
    let first = editor.visible_row_range().map(|rows| rows.start);
    if let (Some(first), Some(height)) = (first, editor.line_height()) {
        let text = editor.text();
        let top = if first < text.lines_len() {
            text.line_start_offset(first)
        } else {
            text.len()
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "a text of eight million lines is not opened"
        )]
        let lines = |count: usize| count as f32;
        let above = edits.iter().take_while(|(range, _)| range.end <= top);
        let added = above.map(|(range, new)| {
            let removed = text.slice(range.clone());
            let removed = removed.bytes().filter(|it| *it == b'\n').count();
            lines(new.matches('\n').count()) - lines(removed)
        });
        offset.y -= height * added.sum::<f32>();
    }

    // The kit leaves a caret at the end of each edit, and a redo would bring those back.
    editor.begin_undo_group();
    editor.replace_ranges(edits.iter().cloned(), window, cx);
    editor.set_selections(carets, cx);
    editor.end_undo_group();
    editor.set_scroll_offset(offset, cx);
}

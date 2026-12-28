//! Writing a message: its completion, its images, the messages sent before, and what is kept of
//! it when the editor ends.

use std::{path::Path, rc::Rc, time::Duration};

use floem::{
    prelude::Timer,
    reactive::{Effect, SignalGet, SignalTrack, SignalUpdate, SignalWith},
};

use super::AgentPanelData;
use crate::{
    compose::{self, Draft, ListFiles, Queued, Suggestions},
    mention::{self, Typed},
    message::{MAX_IMAGES, Message, PromptImage},
    thread::ThreadData,
    transcript::EntryKind,
};

/// What is written is kept at most this long after the last letter.
const KEEP_AFTER: Duration = Duration::from_millis(500);

impl AgentPanelData {
    /// Gives the panel what lists the files of the project, for the completion of `@`.
    pub fn set_files(&self, list: ListFiles) {
        self.inner.borrow_mut().list_files = Some(list);
    }

    /// Follows what is written in the input that was just installed.
    pub(super) fn follow_input(&self) {
        let Some(input) = self.input() else {
            return;
        };
        let draft = self.thread().unsent.draft.get_untracked();
        if !draft.is_empty() && Effect::untrack(|| (input.text)()).is_empty() {
            (input.set)(&draft);
        }
        let this = self.clone();
        let written = input.clone();
        self.scope.enter(|| {
            Effect::new(move |_| {
                let text = (written.text)();
                let caret = (written.caret)();
                this.suggest(mention::typed(&text, caret));
            });
            let this = self.clone();
            Effect::new(move |_| {
                let _text = (input.text)();
                this.active.get().unsent.queue.track();
                this.keep_soon();
            });
        });
    }

    // -- the completion ------------------------------------------------------

    /// Shows what `typed` can be completed to. Reactive.
    fn suggest(&self, typed: Option<Typed>) {
        let compose = self.compose;
        let start = match &typed {
            Some(Typed::File(range, _) | Typed::Command(range, _)) => {
                Some(range.start)
            }
            Some(Typed::Arguments(_)) | None => None,
        };
        let dismissed = compose.dismissed.get();
        if dismissed.is_some() && dismissed != start {
            compose.dismissed.set(None);
        }
        let suggestions = match typed {
            _ if start.is_some() && dismissed == start => None,
            None => None,
            Some(Typed::File(range, query)) => {
                let before = compose.suggestions.with_untracked(|before| {
                    let before = before.as_ref()?;
                    Some((before.title, before.range.start))
                });
                if before != Some(("Files", range.start)) {
                    self.find_files();
                }
                let files = compose.files.get();
                let files = files.as_ref().map(|files| files.as_slice());
                Some(compose::files(range, &query, files))
            }
            Some(typed) => {
                let options = self.offered(&self.active.get());
                let commands = options.as_ref().map(|of| of.commands.as_slice());
                compose::commands(typed, commands)
            }
        };
        if compose.suggestions.with_untracked(|of| *of != suggestions) {
            compose.at.set(0);
            compose.suggestions.set(suggestions);
        }
    }

    /// Lists the files of the project again.
    fn find_files(&self) {
        let list = {
            let mut inner = self.inner.borrow_mut();
            if std::mem::replace(&mut inner.is_listing, true) {
                return;
            }
            inner.list_files.clone()
        };
        let Some(list) = list else {
            self.inner.borrow_mut().is_listing = false;
            return self.compose.files.set(Some(Rc::default()));
        };
        let this = self.clone();
        list(Box::new(move |files| {
            this.inner.borrow_mut().is_listing = false;
            let files = compose::mentionable(&files, this.cwd());
            let is_new = this.compose.files.with_untracked(|known| {
                known.as_ref().is_none_or(|known| **known != files)
            });
            if is_new {
                this.compose.files.set(Some(Rc::new(files)));
            }
        }));
    }

    /// The number of suggestions Enter can take.
    fn suggested(&self) -> usize {
        self.compose.suggestions.with_untracked(|suggestions| {
            suggestions.as_ref().map_or(0, |of| of.items.len())
        })
    }

    /// Writes the suggestion at `at` in place of the word that is written.
    pub(crate) fn accept(&self, at: usize) {
        let chosen = self.compose.suggestions.with_untracked(|suggestions| {
            let Suggestions { range, items, .. } = suggestions.as_ref()?;
            Some((range.clone(), items.get(at)?.insert.clone()))
        });
        if let (Some((range, insert)), Some(input)) = (chosen, self.input()) {
            (input.replace)(range, &insert);
            (input.focus)();
        }
    }

    /// Enter writes the suggestion that is marked. Returns `false` when there is none, and when
    /// it is what the user has written already: then the message is sent.
    pub(super) fn accept_other(&self) -> bool {
        let at = self.compose.at.get_untracked();
        let marked = self.compose.suggestions.with_untracked(|suggestions| {
            let Suggestions { range, items, .. } = suggestions.as_ref()?;
            Some((range.clone(), items.get(at)?.insert.clone()))
        });
        let text = self.input().map(|input| Effect::untrack(|| (input.text)()));
        let is_written = marked.zip(text).is_some_and(|((range, insert), text)| {
            text.get(range)
                .is_some_and(|word| word == insert.trim_end())
        });
        !is_written && self.accept_marked()
    }

    /// Writes the suggestion that is marked. Returns whether there was one.
    fn accept_marked(&self) -> bool {
        let there_are = self.suggested() > 0;
        if there_are {
            self.accept(self.compose.at.get_untracked());
        }
        there_are
    }

    /// Key handling for Tab in the input: takes the suggestion that is marked. Returns `true`
    /// when there was one.
    pub fn on_tab(&self) -> bool {
        self.accept_marked()
    }

    /// Hides the suggestions for this word. Returns whether there were some.
    pub(super) fn dismiss_suggestions(&self) -> bool {
        let start = self.compose.suggestions.with_untracked(|suggestions| {
            suggestions
                .as_ref()
                .map(|suggestions| suggestions.range.start)
        });
        let has_word = start.is_some() && self.has_word();
        if has_word {
            self.compose.dismissed.set(start);
        }
        has_word
    }

    /// Whether the suggestions are for a word; the hint of a command is not.
    fn has_word(&self) -> bool {
        self.compose.suggestions.with_untracked(|suggestions| {
            suggestions
                .as_ref()
                .is_some_and(|suggestions| !suggestions.range.is_empty())
        })
    }

    /// Moves the mark in the suggestions. Returns whether there are some.
    pub(super) fn move_in_suggestions(&self, down: bool) -> bool {
        let count = self.suggested();
        if count == 0 {
            return false;
        }
        let at = self.compose.at.get_untracked().min(count - 1);
        let step = if down { 1 } else { count - 1 };
        self.compose.at.set((at + step) % count);
        true
    }

    // -- what was sent before ------------------------------------------------

    /// Brings back the message sent before the one that is shown, or the one after it. Returns
    /// whether the arrow is used for that: only in an empty message and in one that was brought
    /// back and not changed.
    pub(super) fn recall(&self, down: bool) -> bool {
        let Some(input) = self.input() else {
            return false;
        };
        let text = Effect::untrack(|| (input.text)());
        let recalled = self.compose.recalled.get_untracked();
        let recalled = recalled.filter(|(_, of)| *of == text);
        let after = match (&recalled, down) {
            (None, true) => return false,
            (None, false) if !text.is_empty() => return false,
            (None, false) => 0,
            (Some((0, _)), true) => {
                self.compose.recalled.set(None);
                (input.set)("");
                return true;
            }
            (Some((after, _)), true) => after - 1,
            (Some((after, _)), false) => after + 1,
        };
        let sent = self.thread().sent_text(after);
        let is_recalling = recalled.is_some();
        if let Some(sent) = sent {
            (input.set)(&sent);
            self.compose.recalled.set(Some((after, sent)));
            return true;
        }
        is_recalling
    }

    // -- what goes with the message ------------------------------------------

    /// Adds an image to the message of the shown thread.
    pub fn attach_image(&self, image: PromptImage) {
        let images = self.thread().unsent.images;
        if images.with_untracked(Vec::len) >= MAX_IMAGES {
            return self.report_problem(format!(
                "A message can have {MAX_IMAGES} images at most"
            ));
        }
        self.compose.problem.set(None);
        images.update(|images| images.push(image));
    }

    /// Tells above the message why something was not added to it, until something else is.
    pub fn report_problem(&self, problem: String) {
        self.compose.problem.set(Some(problem));
    }

    pub(crate) fn remove_image(&self, at: usize) {
        self.thread().unsent.images.update(|images| {
            if at < images.len() {
                images.remove(at);
            }
        });
    }

    /// Writes the file or folder at `path` in the message at the caret, with its first and last
    /// line, which count from one.
    pub fn mention(&self, path: &Path, is_folder: bool, lines: Option<(u32, u32)>) {
        let Some(input) = self.input() else {
            return;
        };
        let mut name = mention::short_path(path, self.cwd(), is_folder);
        match lines {
            Some((first, last)) if first == last => {
                name.push_str(&format!("#L{first}"));
            }
            Some((first, last)) => name.push_str(&format!("#L{first}-{last}")),
            None => {}
        }
        let (text, caret) = Effect::untrack(|| ((input.text)(), (input.caret)()));
        let caret = caret.min(text.len());
        let is_after_word = text
            .get(..caret)
            .and_then(|before| before.chars().next_back())
            .is_some_and(|before| !before.is_whitespace());
        let space = if is_after_word { " " } else { "" };
        let insert = format!("{space}{} ", mention::written(&name));
        (input.replace)(caret..caret, &insert);
        (input.focus)();
    }

    // -- what is kept --------------------------------------------------------

    /// Keeps what is written a moment later: a store is not written for each letter.
    fn keep_soon(&self) {
        if self.options.store.is_none() {
            return;
        }
        if self.options.coalesce.is_none() {
            return self.keep(&self.thread());
        }
        if std::mem::replace(&mut self.inner.borrow_mut().keeps_soon, true) {
            return;
        }
        let this = self.clone();
        Timer::after(KEEP_AFTER, move || {
            this.inner.borrow_mut().keeps_soon = false;
            if let Some(thread) = this.active.try_get_untracked() {
                this.keep(&thread);
            }
        });
    }

    /// Keeps what is written in `thread` for the next start of the editor.
    pub(super) fn keep(&self, thread: &ThreadData) {
        let Some(store) = &self.options.store else {
            return;
        };
        let is_shown = self.thread().key == thread.key;
        let input = self.input().filter(|_| is_shown);
        let mut text = match input {
            Some(input) => Effect::untrack(|| (input.text)()),
            None => thread.unsent.draft.get_untracked(),
        };
        if let Some(editing) = thread.editing.get_untracked() {
            text = editing.draft.text;
        }
        let mut queue: Vec<_> = thread.unsent.queue.with_untracked(|queue| {
            queue.iter().map(|of| of.message.text.clone()).collect()
        });
        if let Some(editing) = thread.unsent.editing.get_untracked() {
            queue.insert(editing.at.min(queue.len()), text);
            text = editing.before.text;
        }
        // Of one with images only there is nothing to keep.
        queue.retain(|text| !text.trim().is_empty());
        // One in which nothing was said is not there after a restart; its draft is the next
        // new one's.
        let id = thread.id.get_untracked().filter(|_| !thread.is_blank());
        if id.is_none() && !thread.is_blank() {
            // It is kept once the bridge has named the thread.
            return;
        }
        store.save_draft(id.as_ref().map(|id| id.as_str()), Draft { text, queue });
    }

    /// Gives `thread` what was kept of it. Its queue waits for the user.
    pub(super) fn restore_draft(&self, thread: &ThreadData) {
        let Some(store) = &self.options.store else {
            return;
        };
        let id = thread.id.get_untracked();
        let Draft { text, queue } = store.draft(id.as_ref().map(|id| id.as_str()));
        thread.unsent.draft.set(text);
        let queue: Vec<_> = queue
            .into_iter()
            .map(|text| {
                self.queued(Message {
                    text,
                    images: Vec::new(),
                })
            })
            .collect();
        thread.unsent.held.set(!queue.is_empty());
        thread.unsent.queue.set(queue);
    }

    pub(super) fn queued(&self, message: Message) -> Queued {
        let mut inner = self.inner.borrow_mut();
        inner.last_queued += 1;
        Queued {
            id: inner.last_queued,
            message,
        }
    }
}

impl ThreadData {
    /// The text of the message of the user that has `after` others after it, as it was written.
    fn sent_text(&self, after: usize) -> Option<String> {
        self.log.entries.with_untracked(|entries| {
            let sent = entries.iter().rev().filter_map(|entry| match &entry.kind {
                EntryKind::User(user) => {
                    let text = user.content.text.get_untracked();
                    (!text.trim().is_empty()).then_some(text)
                }
                _ => None,
            });
            sent.map(|text| mention::as_written(&text)).nth(after)
        })
    }
}

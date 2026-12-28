//! Writing an older message anew. The agent forgets that message and all that came after it, and
//! goes on from the new one. The files stay as they are.

use bridge::{RpcError, agent::Rewind};
use floem::reactive::{Effect, SignalGet, SignalUpdate, SignalWith};

use super::{AgentPanelData, NOT_OPEN};
use crate::{
    backend::request,
    thread::{Editing, ThreadData, ThreadPhase},
    transcript::{EntryId, EntryKind, UserEntry},
};

impl AgentPanelData {
    /// Lets the user write the message `user` anew. The message that was being written comes back
    /// later. Nothing happens while the agent works.
    pub(crate) fn edit_message(&self, entry: EntryId, user: &UserEntry) {
        let thread = self.thread();
        let Some(message) = user.message_id.get_untracked() else {
            return;
        };
        if Effect::untrack(|| thread.is_working()) {
            return;
        }
        let Some(input) = self.input() else {
            return;
        };
        let written = || Effect::untrack(|| (input.text)());
        let before = thread.editing.get_untracked();
        if before.as_ref().is_some_and(|editing| editing.is_sent) {
            return;
        }
        let draft = before.map_or_else(written, |editing| editing.draft);
        thread.editing.set(Some(Editing {
            entry,
            message,
            draft,
            is_sent: false,
            problem: None,
        }));
        (input.set)(&user.content.text.get_untracked());
        (input.focus)();
        // The bridge goes back only in a thread it has open.
        self.ensure_open(&thread);
    }

    /// Lets the user write the last message of the shown thread anew.
    pub fn edit_last_message(&self) {
        let last = self.thread().log.entries.with_untracked(|entries| {
            entries.iter().rev().find_map(|entry| match entry.kind {
                EntryKind::User(user) => Some((entry.id, user)),
                _ => None,
            })
        });
        if let Some((id, user)) = last {
            self.edit_message(id, &user);
        }
    }

    /// The older message stays as it was. Returns whether one was being edited.
    pub(crate) fn cancel_edit(&self) -> bool {
        let thread = self.thread();
        let editing = thread.editing.get_untracked();
        let Some(editing) = editing.filter(|editing| !editing.is_sent) else {
            return false;
        };
        self.end_edit(&thread, &editing);
        true
    }

    /// Gives the input what was in it before the edit.
    fn end_edit(&self, thread: &ThreadData, editing: &Editing) {
        thread.editing.set(None);
        if self.thread().key != thread.key {
            thread.draft.set(editing.draft.clone());
        } else if let Some(input) = self.input() {
            (input.set)(&editing.draft);
            (input.focus)();
        }
    }

    /// Sends `text` in place of the message that is edited: the agent goes back first.
    pub(super) fn send_edit(&self, editing: Editing, text: &str) {
        let thread = self.thread();
        if text.trim().is_empty() || editing.is_sent {
            return;
        }
        let id = thread.id.get_untracked();
        let is_open = thread.phase.get_untracked() == ThreadPhase::Open;
        let Some(id) = id.filter(|_| is_open) else {
            self.ensure_open(&thread);
            return thread.edit_failed("The thread is being opened. Send it again.");
        };
        if Effect::untrack(|| thread.is_working()) {
            return thread
                .edit_failed("The agent works. Send it when it has ended.");
        }
        let rewind = Rewind {
            thread: id,
            message: editing.message.clone(),
        };
        thread.editing.set(Some(Editing {
            is_sent: true,
            problem: None,
            ..editing.clone()
        }));
        let this = self.clone();
        let text = text.to_string();
        request(&*self.backend, &rewind, move |rewound| {
            if !this.all().iter().any(|open| open.key == thread.key) {
                return;
            }
            match rewound {
                Ok(rewound) => {
                    let is_new = !thread.is(&rewound.thread);
                    thread.id.set(Some(rewound.thread));
                    thread.forget_from(editing.entry);
                    this.end_edit(&thread, &editing);
                    this.send_to(&thread, &text);
                    if is_new {
                        // The one it was is not in the list any more.
                        this.list_threads(&thread.cwd, false);
                    }
                }
                Err(err) => this.rewind_refused(&thread, &err),
            }
        });
    }

    fn rewind_refused(&self, thread: &ThreadData, err: &RpcError) {
        if err.code == NOT_OPEN {
            // The bridge was started again since.
            thread.phase.set(ThreadPhase::Stored);
            self.ensure_open(thread);
            return thread
                .edit_failed("The thread had to be opened. Send it again.");
        }
        thread.edit_failed(&err.message);
    }
}

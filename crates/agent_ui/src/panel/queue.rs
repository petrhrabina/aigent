//! Sending messages, and those that wait until the turn before them has ended.

use bridge::RpcError;
use bridge::session::{PromptResponse, StopReason};
use floem::reactive::{Effect, SignalGet, SignalUpdate, SignalWith};

use super::AgentPanelData;
use crate::{
    compose::{Draft, Editing},
    message::Message,
    thread::{Asked, ThreadData, ThreadPhase, TurnState},
};

impl AgentPanelData {
    /// Sends what is written and clears it. While a turn runs the message waits in the queue;
    /// while the agent has a question the text is the answer. Returns whether it was used.
    pub(crate) fn submit(&self) -> bool {
        let Some(input) = self.input() else {
            tracing::debug!("agent_ui: submit without an input");
            return false;
        };
        let thread = self.thread();
        let message = Message {
            text: Effect::untrack(|| (input.text)()),
            images: thread.unsent.images.get_untracked(),
        };
        if let Some(editing) = thread.editing.get_untracked() {
            // The input is cleared when the agent has gone back.
            self.send_edit(editing, message);
            return false;
        }
        if thread.unsent.editing.with_untracked(Option::is_some) {
            self.end_queued_edit(Some(message));
            return true;
        }
        let asked = Effect::untrack(|| thread.first_asked());
        let sent = match asked {
            Some((_, Asked::Question(question))) => {
                let used = self.answer_in_words(&question, &message.text);
                if used {
                    (input.set)("");
                    (input.focus)();
                }
                return used;
            }
            _ if message.is_empty() => false,
            _ if thread.turn.get_untracked() == TurnState::Idle => {
                self.send_message(&thread, message)
            }
            _ => {
                let queued = self.queued(message);
                thread.unsent.queue.update(|queue| queue.push(queued));
                true
            }
        };
        if sent {
            thread.unsent.images.set(Vec::new());
            self.compose.problem.set(None);
            self.compose.recalled.set(None);
            (input.set)("");
            (input.focus)();
        }
        sent
    }

    /// Sends `message` in `thread`, which is opened for it if it is not open. Returns `false`,
    /// doing nothing, when it is empty, a turn runs or there is no bridge.
    pub(super) fn send_message(
        &self,
        thread: &ThreadData,
        message: Message,
    ) -> bool {
        if message.is_empty()
            || thread.turn.get_untracked() != TurnState::Idle
            || !self.can_start()
        {
            return false;
        }
        if let Some(store) =
            self.options.store.as_ref().filter(|_| thread.is_blank())
        {
            // From now on the thread has a draft of its own.
            store.save_draft(None, Draft::default());
        }
        let content = message.blocks(&thread.cwd);
        thread.unsent.held.set(false);
        thread.unsent.hurries.set(false);
        thread.sent(&content, message.images);
        if thread.phase.get_untracked() == ThreadPhase::Open {
            self.prompt(thread, content);
        } else {
            thread.wait_for_open(content);
            self.ensure_open(thread);
        }
        true
    }

    /// The turn of `thread` has ended. The next message of its queue is sent, unless the turn
    /// failed or was cancelled: then the queue waits for the user.
    pub(super) fn turn_ended(
        &self,
        thread: &ThreadData,
        result: Result<PromptResponse, RpcError>,
    ) {
        let ended_well =
            matches!(&result, Ok(end) if end.stop_reason == StopReason::EndTurn);
        let has_failed = result.is_err();
        thread.turn_ended(result);
        self.quota_used(thread);
        let hurries = thread.unsent.hurries.get_untracked() && !has_failed;
        thread.unsent.hurries.set(false);
        if !ended_well && !hurries {
            thread.unsent.held.set(true);
        }
        if hurries || !thread.unsent.held.get_untracked() {
            self.send_next(thread);
        }
    }

    /// Sends the first message of the queue, unless one is being written again: it may be before
    /// the others.
    fn send_next(&self, thread: &ThreadData) {
        if thread.unsent.editing.with_untracked(Option::is_some)
            || thread.editing.with_untracked(Option::is_some)
            || thread.unsent.queue.with_untracked(Vec::is_empty)
            || thread.turn.get_untracked() != TurnState::Idle
            || !self.can_start()
        {
            return;
        }
        let next = thread.unsent.queue.try_update(|queue| queue.remove(0));
        if let Some(next) = next {
            self.send_message(thread, next.message);
        }
    }

    /// Goes on with the queue that waits for the user.
    pub(crate) fn resume_queue(&self) {
        let thread = self.thread();
        thread.unsent.held.set(false);
        self.send_next(&thread);
    }

    /// The place of a message in the queue.
    fn place(thread: &ThreadData, id: u64) -> Option<usize> {
        thread
            .unsent
            .queue
            .with_untracked(|queue| queue.iter().position(|of| of.id == id))
    }

    pub(crate) fn remove_queued(&self, id: u64) {
        let queue = self.thread().unsent.queue;
        queue.update(|queue| queue.retain(|of| of.id != id));
    }

    /// Changes places of a message and the one before or after it.
    pub(crate) fn move_queued(&self, id: u64, down: bool) {
        let thread = self.thread();
        let Some(at) = Self::place(&thread, id) else {
            return;
        };
        let to = if down {
            Some(at + 1)
        } else {
            at.checked_sub(1)
        };
        let count = thread.unsent.queue.with_untracked(Vec::len);
        if let Some(to) = to.filter(|to| *to < count) {
            thread.unsent.queue.update(|queue| queue.swap(at, to));
        }
    }

    /// Sends a message of the queue before the others and now: the turn that runs is cancelled
    /// for it.
    pub(crate) fn send_queued_now(&self, id: u64) {
        let thread = self.thread();
        let Some(at) = Self::place(&thread, id) else {
            return;
        };
        if at > 0 {
            thread.unsent.queue.update(|queue| {
                let message = queue.remove(at);
                queue.insert(0, message);
            });
        }
        if thread.turn.get_untracked() == TurnState::Idle {
            return self.send_next(&thread);
        }
        thread.unsent.hurries.set(true);
        self.cancel();
    }

    /// Sends the first message of the queue now, see [`AgentPanelData::on_escape`] for stopping
    /// without that.
    pub fn send_first_queued_now(&self) {
        let queue = self.thread().unsent.queue;
        if let Some(id) = queue.with_untracked(|queue| Some(queue.first()?.id)) {
            self.send_queued_now(id);
        }
    }

    /// Lets the user write the message of the queue again. What was written comes back after.
    pub(crate) fn edit_queued(&self, id: u64) {
        self.end_queued_edit(None);
        let thread = self.thread();
        // An older message that is written anew is left as it was.
        self.cancel_edit();
        if thread.editing.with_untracked(Option::is_some) {
            return;
        }
        let (Some(at), Some(input)) = (Self::place(&thread, id), self.input())
        else {
            return;
        };
        let queued = thread.unsent.queue.try_update(|queue| queue.remove(at));
        let Some(queued) = queued else {
            return;
        };
        let before = Message {
            text: Effect::untrack(|| (input.text)()),
            images: thread.unsent.images.get_untracked(),
        };
        let Message { text, images } = queued.message.clone();
        thread
            .unsent
            .editing
            .set(Some(Editing { queued, at, before }));
        thread.unsent.images.set(images);
        (input.set)(&text);
        (input.focus)();
    }

    /// Lets the user write the last message of the queue again.
    pub fn edit_last_queued(&self) -> bool {
        let queue = self.thread().unsent.queue;
        let last = queue.with_untracked(|queue| Some(queue.last()?.id));
        if let Some(id) = last {
            self.edit_queued(id);
        }
        last.is_some()
    }

    /// The arrow up in an empty message, and those after it.
    pub(super) fn recall_or_edit(&self, down: bool) -> bool {
        let is_empty = self
            .input()
            .is_some_and(|input| Effect::untrack(|| (input.text)()).is_empty());
        let thread = self.thread();
        let is_editing = thread.unsent.editing.with_untracked(Option::is_some)
            || thread.editing.with_untracked(Option::is_some);
        if is_empty && !down && !is_editing && self.edit_last_queued() {
            return true;
        }
        self.recall(down)
    }

    /// Puts the message that is written again to its place in the queue: as it is now, or as it
    /// was without `message`. An empty one is removed. Returns whether there was one.
    pub(crate) fn end_queued_edit(&self, message: Option<Message>) -> bool {
        let thread = self.thread();
        let Some(editing) = thread.unsent.editing.get_untracked() else {
            return false;
        };
        let is_done = message.is_some();
        let Editing {
            mut queued,
            at,
            before,
        } = editing;
        if let Some(message) = message {
            queued.message = message;
        }
        thread.unsent.editing.set(None);
        if !queued.message.is_empty() {
            thread.unsent.queue.update(|queue| {
                queue.insert(at.min(queue.len()), queued);
            });
        }
        thread.unsent.images.set(before.images);
        if let Some(input) = self.input() {
            (input.set)(&before.text);
            (input.focus)();
        }
        // The turn may have ended meanwhile.
        if is_done || !thread.unsent.held.get_untracked() {
            thread.unsent.held.set(false);
            self.send_next(&thread);
        }
        true
    }
}

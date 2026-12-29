//! Closes the Claude of a thread that nobody looks at and that does nothing: each is a process of
//! hundreds of megabytes. At rest its own thread only waits.

use std::io;
use std::sync::Weak;
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, RecvTimeoutError};
use domain::ClaudeState;

use super::Shared;
use super::talk::State;

/// Ends with the threads.
pub(super) fn start(shared: Weak<Shared>, woken: Receiver<()>) -> io::Result<()> {
    let run = move || {
        let mut next = None;
        loop {
            let has_ended = match next {
                Some(time) => {
                    woken.recv_deadline(time) == Err(RecvTimeoutError::Disconnected)
                }
                None => woken.recv().is_err(),
            };
            let Some(shared) = shared.upgrade().filter(|_| !has_ended) else {
                return;
            };
            // What came at once needs only one look.
            while woken.try_recv().is_ok() {}
            next = shared.tidy();
        }
    };
    thread::Builder::new()
        .name("idle threads of Claude".into())
        .spawn(run)
        .map(drop)
}

impl Shared {
    /// Marks the thread in sight as read and closes what has been idle for long enough. Returns when to
    /// look again.
    fn tidy(&self) -> Option<Instant> {
        let watched = self.watched.lock().clone();
        let talks: Vec<_> = self.talks.lock().values().cloned().collect();
        let (now, mut next) = (Instant::now(), None);
        for talk in talks {
            let mut state = talk.state.lock();
            if watched.as_ref() == Some(&talk.id) {
                state.quiet_since = None;
                let is_unread = state.thread.unread;
                drop(state);
                if is_unread {
                    self.change(&talk, |state| {
                        state.thread.unread = false;
                        state.is_unsaved = true;
                    });
                }
                continue;
            }
            if !is_idle(&state) {
                state.quiet_since = None;
                continue;
            }
            let since = *state.quiet_since.get_or_insert(now);
            // It was only looked at, so there is nothing to come back to.
            let is_unused = state.session.is_some() && !state.is_used;
            let end = since + self.account.settings.idle;
            drop(state);
            if is_unused || end <= now {
                let session = self.change(&talk, |state| {
                    is_idle(state).then(|| state.put_away()).flatten()
                });
                if session.is_some() {
                    tracing::debug!(
                        thread = talk.id.as_str(),
                        "an idle Claude is closed"
                    );
                }
            } else {
                next = Some(next.map_or(end, |next: Instant| next.min(end)));
            }
        }
        next
    }
}

/// Whether there is something to put away and nothing that needs it.
fn is_idle(state: &State) -> bool {
    !state.has_work()
        && state.claude != ClaudeState::Starting
        && (state.session.is_some() || state.is_only_read())
}

//! What the backend says by itself, without being asked.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use crate::{
    BackendError, FileDiagnostics, FileMatches, FilesEdit, PageScope, RunId,
    SearchEnd, SearchId, Thread, ThreadId, ThreadStatus, WorkspaceId,
};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// Mostly it says only what changed. Who shows the thing asks for it again, so what nobody shows is
/// not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendEvent {
    /// The list of workspaces: one came, went, moved or has another name.
    WorkspacesChanged,
    /// [`crate::Backend::configuration`] has another answer: the user has changed the settings or the
    /// keys, here or in their files.
    ConfigurationChanged,
    /// [`crate::Backend::worktrees`] of the repository that `cwd` is in has another answer: one was made,
    /// removed, locked or has another branch, here or by another program.
    WorktreesChanged { cwd: PathBuf },
    /// Files or folders came, went or were renamed under `cwd`. A change inside of a file is none.
    FilesChanged { cwd: PathBuf },
    /// [`crate::Backend::git_status`] of `cwd` has another answer.
    GitChanged { cwd: PathBuf },
    /// [`crate::Backend::diff`] and [`crate::DocumentCopy::changes`] can have another answer for the
    /// files of `cwd`: something was written there, or committed. It comes also when the list of the
    /// changes is the same.
    PatchesChanged { cwd: PathBuf },
    /// A language server has looked at a file, open or not. This carries the data, as they are of one
    /// text of the file, which can have another one by the time somebody asked.
    Diagnostics(FileDiagnostics),
    /// The copy of an open document could not follow its changes and needs the whole text.
    DocumentOutOfStep { cwd: PathBuf, path: String },
    /// A language server of `cwd` has started or ended, so [`crate::LanguageServers::abilities`] of
    /// its documents can be others.
    ServersChanged { cwd: PathBuf },
    /// A language server knows more than before, so the hints and the colours are to be asked for
    /// again.
    ServersKnowMore { cwd: PathBuf },
    /// How far a language server of `cwd` is with a longer work, such as reading the project. It can
    /// come hundreds of times in a second.
    ServerWork {
        cwd: PathBuf,
        /// Which work of which server it is.
        id: (u64, String),
        /// `None` once it is done.
        work: Option<ServerWork>,
    },
    /// A language server of `cwd` has ended by itself or could not start. It does not start again
    /// before [`crate::Backend::restart_servers`].
    ServerFailed {
        cwd: PathBuf,
        /// Of the plugin that starts it.
        name: String,
        /// In a sentence without its full stop.
        why: String,
    },
    /// A language server wants files to be edited, as a part of the command that it carries out. It
    /// waits for [`crate::Backend::answer_edit`] with this number.
    EditAsked {
        cwd: PathBuf,
        id: u64,
        edit: FilesEdit,
    },
    /// [`crate::Backend::thread`] of `thread` has another answer. It may come as often as Claude says
    /// a word, the window gathers them.
    ThreadChanged { thread: ThreadId },
    /// A thread in the list is another now: it is new, or has another state, name or time. `was` is its
    /// state before. It carries the thread, reading the whole list for it would be slow.
    ThreadListed {
        workspace: WorkspaceId,
        thread: Thread,
        was: ThreadStatus,
    },
    /// [`crate::Backend::run`] of `run` has another answer: a step has begun or ended, or its agent has
    /// said something. It may come many times in a second.
    RunChanged { workspace: WorkspaceId, run: RunId },
    /// The run is over, in whatever way. It comes once, after the last [`Self::RunChanged`].
    RunEnded { workspace: WorkspaceId, run: RunId },
    /// Claude has ended before it took the message. The user gets its text back.
    MessageReturned { thread: ThreadId, text: String },
    /// Another program has written, removed or brought back the file of an open document. What is
    /// there says [`crate::DocumentCopy::read_disk`]: an answer in the order of the saves cannot be
    /// older than one of them, as an event could.
    DocumentFileChanged { cwd: PathBuf, path: String },
    /// [`crate::Backend::pages`] can have another answer, also for the projects.
    PagesChanged {
        /// The only workspace whose pages those are, `None` when it can be more of them.
        workspace: Option<WorkspaceId>,
    },
    /// [`crate::Backend::page`] can have another answer than the last time. It comes once, until the page is
    /// asked for again.
    PageChanged { scope: PageScope, id: String },
    /// Something is wrong with the files of pages as a whole: a schema that cannot be used, records that
    /// do not fit it. Each problem comes once, until it is gone. A mistake in a template is on its page.
    PageProblems(Vec<BackendError>),
    /// What [`crate::Backend::search_text`] has found since the last time. `end` comes once, with the
    /// last files. A search that was stopped says nothing more.
    TextFound {
        search: SearchId,
        files: Vec<FileMatches>,
        end: Option<SearchEnd>,
    },
}

/// A longer work of a language server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerWork {
    pub title: String,
    /// What it is at, such as `12/48 (serde)`.
    pub message: Option<String>,
    pub percent: Option<u32>,
}

/// The side of the backend: hands each event to all who listen. Copies share the listeners.
#[derive(Clone, Default)]
pub struct EventSender {
    listeners: Arc<Mutex<Vec<UnboundedSender<BackendEvent>>>>,
}

impl EventSender {
    /// The events from now on. Dropping the receiver ends it.
    pub fn subscribe(&self) -> UnboundedReceiver<BackendEvent> {
        let (sender, receiver) = unbounded();
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(sender);
        receiver
    }

    /// Can be called from any thread and does not wait. Who has stopped listening, such as a closed
    /// window, is forgotten.
    pub fn send(&self, event: &BackendEvent) {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|listener| listener.unbounded_send(event.clone()).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_listener_hears_what_came_after_it() {
        let git = || BackendEvent::GitChanged { cwd: "/a".into() };
        let files = || BackendEvent::FilesChanged { cwd: "/a".into() };
        let sender = EventSender::default();
        let mut first = sender.subscribe();
        sender.send(&git());
        let mut second = sender.subscribe();
        #[expect(
            clippy::redundant_clone,
            reason = "a copy tells the same listeners, which is what is tried"
        )]
        sender.clone().send(&files());
        assert_eq!(first.try_recv().ok(), Some(git()));
        assert_eq!(first.try_recv().ok(), Some(files()));
        assert_eq!(second.try_recv().ok(), Some(files()));

        // A listener that is gone is no error, and the others go on.
        drop(first);
        sender.send(&git());
        assert_eq!(second.try_recv().ok(), Some(git()));
        assert_eq!(sender.listeners.lock().unwrap().len(), 1);
    }
}

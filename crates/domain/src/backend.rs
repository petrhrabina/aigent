//! The interface that all the data are behind. TS: `interface Backend`.

use serde_json::Value;
use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;
use language::{Grammar, Language};

use crate::{
    BackendError, BackendEvent, ChatOption, Decision, DocumentCopy, DocumentOrigin,
    DocumentText, FileEdit, OpenedDocument, Profile, ProfileId, ProjectId, Result,
    Thread, ThreadDetail, ThreadId, Workspace, WorkspaceId, WorktreeId,
};
use git::Patch;

pub type Listing<T> = loadable::Listing<T, BackendError>;

#[derive(Clone, Debug)]
pub struct NewThread {
    pub workspace: WorkspaceId,
    pub profile: ProfileId,
}

/// A part of what the window can do, by the calls it needs. A backend need not have all of them, see
/// [`Backend::offers`]; every one has the state of the window and events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    Profiles,
    /// Threads and the conversations in them.
    Threads,
    /// The tree of files and the text of a file.
    Files,
    /// Language servers: what is wrong in the code, and what they know of it.
    LanguageServers,
}

/// The methods can take long, so they are called in the background.
pub trait Backend: Send + Sync {
    /// The name for the log.
    fn name(&self) -> &'static str;

    /// Whether the calls of `feature` work. The window hides what is not offered. A call that is
    /// made all the same ends with [`ErrorKind::NotOffered`].
    fn offers(&self, feature: Feature) -> bool;

    /// What the backend says by itself, from now on. It also tells so of a change that one of the
    /// calls below has made, if there is an event for it.
    fn events(&self) -> UnboundedReceiver<BackendEvent>;

    /// The workspace is no longer in the list, so what works for it ends: its workflows, its threads and its
    /// folder. It can wait for them.
    fn forget_workspace(&self, workspace: &Workspace);

    /// What the window keeps under `key` between two runs, its shape is up to the window.
    ///
    /// # Errors
    ///
    /// Fails when it cannot be read. A key that was never written is `None`.
    fn ui_state(&self, key: &str) -> Result<Option<Value>>;
    /// Keeps `value` under `key`, in place of what was there.
    ///
    /// # Errors
    ///
    /// Fails when it cannot be written, what was there before stays.
    fn set_ui_state(&self, key: &str, value: &Value) -> Result<()>;

    /// The profiles of Claude that threads run under.
    ///
    /// # Errors
    ///
    /// Fails when the profiles cannot be read.
    fn profiles(&self) -> Result<Listing<Profile>>;

    /// Says over which folders the window works. The others need not be watched, and what serves them
    /// can end after a while. It does not wait.
    fn watch_folders(&self, folders: &[PathBuf]);

    /// The archived ones too, the last used first.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workspace. Fails when Claude Code cannot be
    /// asked for them.
    fn threads(
        &self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
    ) -> Result<Listing<Thread>>;
    /// The thread with its conversation.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such thread. Fails when its conversation cannot be
    /// read.
    fn thread(&self, thread: &ThreadId) -> Result<ThreadDetail>;
    /// A new thread in the main folder of the workspace. It cannot be made directly elsewhere.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workspace.
    fn create_thread(&self, thread: &NewThread) -> Result<Thread>;
    /// The main thread of a worktree. Makes it when there is none under this profile.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such worktree, [`ErrorKind::Refused`] when it has
    /// no thread and its folder is missing.
    fn worktree_thread(
        &self,
        workspace: &WorkspaceId,
        worktree: &WorktreeId,
        profile: &ProfileId,
    ) -> Result<Thread>;
    /// Gives the thread another title.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] for an empty name, [`ErrorKind::NotFound`] when there is no such
    /// thread.
    fn rename_thread(&self, thread: &ThreadId, title: &str) -> Result<()>;
    /// Hides the thread from the list, or takes it back.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] while Claude works in the thread, [`ErrorKind::NotFound`] when there
    /// is no such thread.
    fn set_thread_archived(
        &self,
        thread: &ThreadId,
        is_archived: bool,
    ) -> Result<()>;
    /// Puts the thread in a project, `None` takes it out of its own.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such thread or project, [`ErrorKind::Refused`] when
    /// they are in two workspaces.
    fn assign_thread(
        &self,
        thread: &ThreadId,
        project: Option<&ProjectId>,
    ) -> Result<()>;

    /// Says which thread is in sight, `None` is none. That one is read, and its Claude keeps running;
    /// the Claude of another thread that does nothing is closed after a while. It does not wait, so it is
    /// called on the thread of the window and in the order of what the user does.
    fn watch_thread(&self, thread: Option<&ThreadId>);
    /// Starts Claude for the thread and waits until it runs, so that the first message need not. Nothing
    /// is said to it. How it ended is in [`Chat::claude`](crate::Chat::claude) too.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such thread, [`ErrorKind::Refused`] when its folder
    /// is not on the disk. Fails when Claude does not start.
    fn start_thread(&self, thread: &ThreadId) -> Result<()>;
    /// Keeps the message that is being written, an empty one forgets it.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such thread.
    fn set_draft(&self, thread: &ThreadId, text: &str) -> Result<()>;
    /// The threads that lose something when the application ends now: Claude works in them, waits for the
    /// user, or has something running in the background. It does not wait.
    fn busy_threads(&self) -> Vec<(WorkspaceId, Thread)>;

    /// Sends a message. Puts it into the queue when Claude is answering just now. After an error nothing was
    /// sent. A message that [`begins_anew`](crate::begins_anew) is refused.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] for an empty message, for one that begins anew and for one that was
    /// stopped before it was sent, [`ErrorKind::NotFound`] when there is no such thread. Fails when
    /// Claude does not start.
    fn send_message(&self, thread: &ThreadId, text: &str) -> Result<()>;
    /// Stops the answer. The queue stays and waits for the user.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when there is no answer to stop, [`ErrorKind::NotFound`] when there
    /// is no such thread.
    fn stop_thread(&self, thread: &ThreadId) -> Result<()>;
    /// `request` is the id of the [`Request`](crate::Request).
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the request does not wait any more or the decision does not fit
    /// it, [`ErrorKind::NotFound`] when there is no such thread.
    fn answer_request(
        &self,
        thread: &ThreadId,
        request: &str,
        decision: &Decision,
    ) -> Result<()>;
    /// Changes how Claude works in the thread, at once and also after a restart. The model and the effort are
    /// those of the next new threads too. When Claude refuses it, nothing has changed.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when Claude or this account does not have the option,
    /// [`ErrorKind::NotFound`] when there is no such thread.
    fn set_chat_option(&self, thread: &ThreadId, option: &ChatOption) -> Result<()>;
    /// Takes a message out of the queue and returns its text. `message` is the id of the
    /// [`Queued`](crate::Queued).
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the message is not in the queue any more,
    /// [`ErrorKind::NotFound`] when there is no such thread.
    fn take_queued(&self, thread: &ThreadId, message: u64) -> Result<String>;
    /// Moves a message of the queue before the one that is ahead of it.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the message is not in the queue any more,
    /// [`ErrorKind::NotFound`] when there is no such thread.
    fn raise_queued(&self, thread: &ThreadId, message: u64) -> Result<()>;
    /// Sends a message of the queue at once, which ends the answer that is being written. The rest of the
    /// queue goes on after it.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the message is not in the queue any more or another one is just
    /// being sent, [`ErrorKind::NotFound`] when there is no such thread. Fails when Claude does not
    /// take it.
    fn send_queued(&self, thread: &ThreadId, message: u64) -> Result<()>;

    /// Opens a file for the window and for the language servers. One that is no text or is too big
    /// is refused.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such file, [`ErrorKind::Refused`] when it is no
    /// text, no file or too big.
    fn open_document(&self, cwd: &Path, path: &str) -> Result<OpenedDocument>;
    /// Goes on with a document whose copy has ended, with its text of now. The file is not read and
    /// need not be there.
    ///
    /// # Errors
    ///
    /// Fails when what holds the copies does not start for the folder.
    fn reopen_document(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>>;
    /// What the backend has as the text of an open document, once it has taken all that came before
    /// this call.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when the document is not open.
    fn document_text(&self, cwd: &Path, path: &str) -> Result<DocumentText>;
    /// The grammar for the colours of a language, after those that are used inside of its files. Can
    /// download it. None when there is none for now and it is no news, an error tells the user why.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the grammar cannot be downloaded or used, once for each try.
    fn grammars(&self, language: &'static Language) -> Result<Vec<Grammar>>;

    /// What Claude has changed by the edit of the file at `path`, from the texts in the conversation, so
    /// it stays the same after a commit and after later edits. [`Patch::files`] is empty when the file
    /// is not in the folder now, so that it cannot be opened.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the conversation does not have the texts of the edit.
    fn diff_of_edit(&self, cwd: &Path, path: &str, edit: &FileEdit)
    -> Result<Patch>;

    /// Ends the language servers of the folder and starts those that its open documents need, also
    /// one that has failed.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotOffered`] without language servers. A folder where none runs is no error.
    fn restart_servers(&self, cwd: &Path) -> Result<()>;

    /// The application ends. Ends the programs that would go on without it, and waits for them for a
    /// moment.
    fn end(&self) {}

    /// The end of the edit that [`BackendEvent::EditAsked`] has asked for, and why it was not done.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotOffered`] without language servers. A server that has ended meanwhile is no
    /// error.
    fn answer_edit(
        &self,
        cwd: &Path,
        id: u64,
        failure: Option<String>,
    ) -> Result<()>;
}

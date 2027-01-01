//! Threads. One is a conversation with Claude Code in some folder, and has its id. Claude Code keeps what
//! was said, its name and its archive, the application keeps what it does not know: the project, whether
//! the user has seen it, the message that is being written and those that wait.
//!
//! [`Threads`] has the threads of the workspaces, one of which is in sight, and the conversation that is
//! open. What those of a workspace want the user to know says [`attention`]. It asks
//! [`Conversations`], which are [`LocalConversations`] over the Claude Code of the person: the list and the
//! stored conversations are read from its files, and an open thread has a session of its own. [`place`]
//! says where a thread belongs.
//!
//! What was said, a name of a thread and what Claude asks are private, so they are in no log.

#![deny(missing_docs)]

mod chat;
mod choices;
mod claude;
mod error;
mod local;
mod model;
mod page_tools;
mod presets;
mod queue;
mod request;
mod shared;
mod state;
mod table;
mod talk;

use std::path::Path;

use futures::channel::mpsc::UnboundedReceiver;
use git::Patch;
use loadable::Listing;
use project::ProjectId;
use transcript::FileEdit;
use workspace::WorkspaceId;
use worktree::WorktreeId;

pub use chat::{
    Chat, ChatOption, ChatOptions, Choice, ClaudeState, ContextUse, Decision, Grant,
    Mode, Model, Permission, Question, Request, RequestKind, begins_anew,
};
pub use claude::ClaudeSettings;
pub use error::Error;
pub use local::{LocalConversations, Setup};
pub use model::{
    Attention, Place, Profile, ProfileId, Thread, ThreadDetail, ThreadId,
    ThreadStatus, attention, checked_title, main_thread, place,
};
pub use presets::{choices_of, mode_of, selected_preset};
pub use queue::{
    Hold, Moment, Next, Queue, Queued, SendMode, ends_with_question, joined,
};
pub use settings::{Preset, SystemText};
pub use state::{Event, Threads};

/// What the conversations say by themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// [`Conversations::read`] of this thread has another answer. It can come as often as Claude says a
    /// word.
    Changed(ThreadId),
    /// A thread in the list is another now: it is new, or has another state, name or time.
    Listed {
        /// That of the thread.
        workspace: WorkspaceId,
        /// As it is now. Reading the whole list for it would be slow.
        thread: Thread,
        /// Its state before.
        was: ThreadStatus,
    },
    /// Claude has ended before it took the message. The user gets its text back.
    Returned {
        /// The thread it was written in.
        thread: ThreadId,
        /// The message.
        text: String,
    },
}

/// The conversations with Claude, and Claude itself in those that are open. Its calls wait for the disk and
/// for Claude, so they belong to a background thread, but for those that say otherwise.
pub trait Conversations: Send + Sync {
    /// The news from now on, also of what the calls below have changed.
    fn changed(&self) -> UnboundedReceiver<News>;

    /// The profiles of Claude Code that threads run under.
    ///
    /// # Errors
    ///
    /// Fails when they cannot be read.
    fn profiles(&self) -> Result<Vec<Profile>, Error>;

    /// The threads of the workspace, the archived ones too, the last used first.
    ///
    /// # Errors
    ///
    /// Fails when there is no such workspace, or when Claude Code cannot be asked. One thread that cannot
    /// be read is a problem of the listing.
    fn threads(
        &self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
    ) -> Result<Listing<Thread, Error>, Error>;

    /// The thread with its conversation. Claude does not start by it.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] or [`Error::Gone`] when there is none. Fails when it cannot be read.
    fn read(&self, thread: &ThreadId) -> Result<ThreadDetail, Error>;

    /// A new thread in the main folder of the workspace. It cannot be made directly elsewhere. It starts with
    /// the preset, without one with the last model and effort and in the mode that asks.
    ///
    /// # Errors
    ///
    /// Fails when there is no such workspace.
    fn add(
        &self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error>;

    /// The main thread of a worktree. Makes it when there is none under this profile, and only then it starts
    /// with the preset.
    ///
    /// # Errors
    ///
    /// [`Error::NoWorktreeFolder`] when there is no thread and nowhere to make one, and when there is no
    /// such worktree.
    fn of_worktree(
        &self,
        workspace: &WorkspaceId,
        worktree: &WorktreeId,
        profile: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error>;

    /// Gives the thread another title.
    ///
    /// # Errors
    ///
    /// [`Error::NoName`] for an empty one, [`Error::Unknown`] when there is no such thread.
    fn retitle(&self, thread: &ThreadId, title: &str) -> Result<(), Error>;

    /// Hides the thread from the list, or takes it back. Its Claude is closed.
    ///
    /// # Errors
    ///
    /// [`Error::Working`] while Claude works in it, [`Error::Unknown`] when there is no such thread.
    fn put_away(&self, thread: &ThreadId, is_archived: bool) -> Result<(), Error>;

    /// Puts the thread in a project, `None` takes it out of its own.
    ///
    /// # Errors
    ///
    /// [`Error::Elsewhere`] when they are in two workspaces, and when one of them does not exist.
    fn move_to(
        &self,
        thread: &ThreadId,
        project: Option<&ProjectId>,
    ) -> Result<(), Error>;

    /// Says which thread is in sight, `None` is none. That one is read, and its Claude keeps running; the
    /// Claude of another thread that does nothing is closed after a while. It does not wait, so it is called
    /// in the order of what the user does.
    fn watch(&self, thread: Option<&ThreadId>);

    /// Starts Claude for the thread and waits until it runs, so that the first message need not. Nothing is
    /// said to it. How it ended is in [`Chat::claude`] too.
    ///
    /// # Errors
    ///
    /// [`Error::NoFolder`] when there is nowhere to work, [`Error::Unknown`] when there is no such thread.
    /// Fails when Claude does not start.
    fn start(&self, thread: &ThreadId) -> Result<(), Error>;

    /// Keeps the message that is being written, an empty one forgets it.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such thread.
    fn keep_draft(&self, thread: &ThreadId, text: &str) -> Result<(), Error>;

    /// The threads that lose something when the application ends now: Claude works in them, waits for the
    /// user, or has something running in the background. It does not wait.
    fn busy(&self) -> Vec<(WorkspaceId, Thread)>;

    /// Sends a message, `mode` says when Claude gets it if it works just now. One that cannot leave at once
    /// waits in the queue. After an error nothing was sent.
    ///
    /// # Errors
    ///
    /// [`Error::Empty`], [`Error::BeginsAnew`] for one that [`begins_anew`], [`Error::Stopped`] when it was
    /// stopped before it was sent, [`Error::Unknown`] when there is no such thread. Fails when Claude does
    /// not start.
    fn send(
        &self,
        thread: &ThreadId,
        text: &str,
        mode: SendMode,
    ) -> Result<(), Error>;

    /// Stops the answer. The queue stays and waits for the user.
    ///
    /// # Errors
    ///
    /// [`Error::Finished`] when there is no answer to stop, [`Error::Unknown`] when there is no such thread.
    fn stop(&self, thread: &ThreadId) -> Result<(), Error>;

    /// `request` is the id of the [`Request`].
    ///
    /// # Errors
    ///
    /// [`Error::NotAsked`] when the request does not wait any more, [`Error::WrongAnswer`] when the decision
    /// does not fit it, [`Error::Unknown`] when there is no such thread.
    fn answer(
        &self,
        thread: &ThreadId,
        request: &str,
        decision: &Decision,
    ) -> Result<(), Error>;

    /// Changes how Claude works in the thread, at once and also after a restart. The model and the effort are
    /// those of the next new threads too. When Claude refuses it, nothing has changed.
    ///
    /// # Errors
    ///
    /// [`Error::Mode`] or [`Error::NotTaken`] when Claude or this account does not have the option,
    /// [`Error::Unknown`] when there is no such thread.
    fn choose(&self, thread: &ThreadId, option: &ChatOption) -> Result<(), Error>;

    /// Chooses all that the preset names, the rest stays. What Claude does not offer is told by [`Chat::note`],
    /// while Claude does not run once it starts. The text for the system prompt is taken over only by a thread
    /// that nothing was said in yet, Claude Code cannot change that of a conversation.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such thread. Fails when Claude does not answer.
    fn apply(&self, thread: &ThreadId, preset: &Preset) -> Result<(), Error>;

    /// Takes a message out of the queue and returns its text. `message` is the id of the [`Queued`].
    ///
    /// # Errors
    ///
    /// [`Error::NotQueued`] when it is not there any more, [`Error::AlreadyRead`] when Claude was handed it
    /// and does not give it back, [`Error::Unknown`] when there is no such thread.
    fn take_queued(&self, thread: &ThreadId, message: u64) -> Result<String, Error>;

    /// Takes all messages out of the queue, but for those that Claude does not give back.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such thread.
    fn clear_queue(&self, thread: &ThreadId) -> Result<(), Error>;

    /// Moves a message of the queue before the one that is ahead of it and waits for the same.
    ///
    /// # Errors
    ///
    /// [`Error::NotQueued`] when it is not there any more, [`Error::Unknown`] when there is no such thread.
    fn raise_queued(&self, thread: &ThreadId, message: u64) -> Result<(), Error>;

    /// Sends a message of the queue as [`SendMode::Now`]. The rest of the queue goes on after it.
    ///
    /// # Errors
    ///
    /// [`Error::NotQueued`] when it is not there any more or is on its way already, [`Error::Unknown`] when
    /// there is no such thread. One that Claude does not take is in the queue again.
    fn send_queued(&self, thread: &ThreadId, message: u64) -> Result<(), Error>;

    /// What Claude has changed by the edit of the file at `path`, from the texts in the conversation, so it
    /// stays the same after a commit and after later edits. [`Patch::files`] is empty when the file is not in
    /// the folder now, so that it cannot be opened.
    ///
    /// # Errors
    ///
    /// Fails when the conversation does not have the texts of the edit.
    fn patch(
        &self,
        cwd: &Path,
        path: &str,
        edit: &FileEdit,
    ) -> Result<Patch, transcript::Error>;

    /// The workspace was removed, so every Claude in it ends. It can wait for them. The conversations stay on
    /// the disk.
    fn forget(&self, workspace: &WorkspaceId);
}

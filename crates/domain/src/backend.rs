//! The interface that all the data are behind. TS: `interface Backend`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::channel::mpsc::UnboundedReceiver;
use language::{Grammar, Language};
use serde_json::Value;
use settings::Configuration;

use crate::{
    BackendError, BackendEvent, BrickInfo, BusyRun, ChatOption, ContextPage,
    Decision, DocumentCopy, DocumentOrigin, DocumentText, ErrorKind, FileEdit,
    FileEntry, GitStatus, Joint, NewTerminal, OpenedDocument, OpenedTerminal, Page,
    PageContent, PageScope, Patch, Profile, ProfileId, Project, ProjectId, Result,
    Run, RunId, SchemaInfo, SearchId, SearchQuery, TaskInfo, Thread, ThreadDetail,
    ThreadId, Trial, Workflow, WorkflowId, WorkflowProblem, Workspace, WorkspaceId,
    Worktree, WorktreeId, WorktreeLoss,
};

/// A list and what failed while it was read. So one folder that cannot be read does not hide the
/// rest, and is not lost either.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing<T> {
    pub items: Vec<T>,
    pub problems: Vec<BackendError>,
}

impl<T> Default for Listing<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            problems: Vec::new(),
        }
    }
}

impl<T> From<Vec<T>> for Listing<T> {
    fn from(items: Vec<T>) -> Self {
        Self {
            items,
            problems: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct NewProject {
    pub workspace: WorkspaceId,
    pub name: String,
    pub description: String,
}

/// A branch that exists is checked out as it is, another one is made.
#[derive(Clone, Debug)]
pub struct NewWorktree {
    pub project: ProjectId,
    pub branch: String,
    /// The commit or the branch at which a new branch begins, `None` is the last commit of the main
    /// folder.
    pub from: Option<String>,
    /// `None` is the usual place, inside of the main folder. A path that is not full is from there.
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct NewThread {
    pub workspace: WorkspaceId,
    pub profile: ProfileId,
}

#[derive(Clone, Debug)]
pub struct NewRun {
    pub workflow: WorkflowId,
    pub project: ProjectId,
    pub worktree: Option<WorktreeId>,
    /// What the workflow is given at the start, when it takes something.
    pub input: Option<Value>,
    /// The most that the user has agreed to pay. When the workflow can cost more by now, it is refused.
    pub max_cost_usd: f64,
}

/// A part of what the window can do, by the calls it needs. A backend need not have all of them, see
/// [`Backend::offers`]; every one has workspaces, the state of the window and events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    Profiles,
    /// Projects and their worktrees.
    Projects,
    /// Threads and the conversations in them.
    Threads,
    Pages,
    /// Workflows and their runs.
    Workflows,
    /// The tree of files and the text of a file.
    Files,
    /// Finding files by their names.
    FileSearch,
    /// Finding text in files.
    TextSearch,
    /// The branch, and which files are changed.
    Git,
    /// What is changed in a file, staging, a commit and throwing the changes away.
    Changes,
    Tasks,
    /// Language servers: what is wrong in the code, and what they know of it.
    LanguageServers,
    Terminals,
    /// The settings and the keys of the user.
    Settings,
}

/// A file in which the user writes by hand what the window is like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigurationFile {
    Settings,
    Keys,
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

    /// In the order of the user.
    ///
    /// # Errors
    ///
    /// Fails when the list cannot be read.
    fn workspaces(&self) -> Result<Listing<Workspace>>;
    /// Adds a folder to the end of the list, with the name of the folder. One that is a workspace
    /// already is refused.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when the folder is not on the disk, [`ErrorKind::Refused`] when it
    /// is no folder or is a workspace already.
    fn add_workspace(&self, folder: &Path) -> Result<Workspace>;
    /// Gives the workspace another name.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workspace, [`ErrorKind::Refused`] for an empty
    /// name.
    fn rename_workspace(&self, workspace: &WorkspaceId, name: &str) -> Result<()>;
    /// Forgets the workspace. Its folder stays on the disk as it is.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workspace.
    fn remove_workspace(&self, workspace: &WorkspaceId) -> Result<()>;
    /// Moves the workspace so that it is at the index `to` of the list. The others keep their
    /// order.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workspace.
    fn move_workspace(&self, workspace: &WorkspaceId, to: usize) -> Result<()>;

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

    /// The settings and the keys as their files were read the last time, with what is wrong in them.
    /// [`BackendEvent::ConfigurationChanged`] says that they are others. It does not wait.
    fn configuration(&self) -> Arc<Configuration> {
        Arc::default()
    }
    /// Writes one setting to its file, `None` takes it out so that the default one holds. The rest of
    /// the file stays as it is, and one that is broken is not written at all.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] for a value that the setting cannot have and for a file that is
    /// broken. Fails when the file cannot be written.
    fn set_setting(&self, _key: &str, _value: Option<&Value>) -> Result<()> {
        Err(BackendError::not_offered("change a setting"))
    }
    /// The full path of the file. One that is not there is made, with how to write it.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be made.
    fn configuration_file(&self, _file: ConfigurationFile) -> Result<PathBuf> {
        Err(BackendError::not_offered("file of settings"))
    }

    /// The profiles of Claude that threads run under.
    ///
    /// # Errors
    ///
    /// Fails when the profiles cannot be read.
    fn profiles(&self) -> Result<Listing<Profile>>;

    /// The archived ones too.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workspace.
    fn projects(&self, workspace: &WorkspaceId) -> Result<Listing<Project>>;
    /// Adds a project to the workspace.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] for an empty name and for one that the workspace has already,
    /// [`ErrorKind::NotFound`] when there is no such workspace.
    fn create_project(&self, project: &NewProject) -> Result<Project>;
    /// Gives the project another name.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] for an empty name and for one that the workspace has already,
    /// [`ErrorKind::NotFound`] when there is no such project.
    fn rename_project(&self, project: &ProjectId, name: &str) -> Result<()>;
    /// Gives the project another description.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such project.
    fn describe_project(&self, project: &ProjectId, description: &str)
    -> Result<()>;
    /// Puts the project away, or takes it back.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such project.
    fn set_project_archived(
        &self,
        project: &ProjectId,
        is_archived: bool,
    ) -> Result<()>;

    /// The worktrees of all projects, and those in none.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workspace. Fails when git cannot list them.
    fn worktrees(&self, workspace: &WorkspaceId) -> Result<Listing<Worktree>>;
    /// Makes a worktree with its folder. The hooks of the repository run and it takes as long as they
    /// do.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the place is taken, `from` is no commit, or the branch exists
    /// and is to begin elsewhere. Fails with what git and the hooks have said.
    fn add_worktree(&self, worktree: &NewWorktree) -> Result<Worktree>;
    /// Puts the worktree and its threads in a project, `None` takes it out of its own.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such worktree or project, [`ErrorKind::Refused`]
    /// when they are in two workspaces.
    fn assign_worktree(
        &self,
        worktree: &WorktreeId,
        project: Option<&ProjectId>,
    ) -> Result<()>;
    /// What would be lost with the worktree now. One that cannot be removed is refused, and why.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when it cannot be removed: it is locked, a workflow runs in it, or
    /// its folder holds another worktree or a workspace. [`ErrorKind::NotFound`] when there is no
    /// such worktree.
    fn worktree_loss(&self, worktree: &WorktreeId) -> Result<WorktreeLoss>;
    /// Ends every Claude in the worktree and removes it with its folder, and the branch too when
    /// `with_branch`. `agreed` is what the user knows would be lost: when it is something else by now,
    /// nothing is removed. What was in the changed files is in the trash. The threads of a removed
    /// worktree stay with the project.
    ///
    /// # Errors
    ///
    /// Those of [`Backend::worktree_loss`], and [`ErrorKind::Refused`] when something else than
    /// `agreed` would be lost.
    fn remove_worktree(
        &self,
        worktree: &WorktreeId,
        agreed: &WorktreeLoss,
        with_branch: bool,
    ) -> Result<()>;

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

    /// The contents of one folder, the root has an empty id. Pages that have nothing to show are left
    /// out, and so are folders of only such pages.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such folder. Fails when the data cannot be read.
    fn pages(&self, scope: &PageScope, folder: &str) -> Result<Listing<Page>>;
    /// The pages of all folders that have all the words in their titles.
    ///
    /// # Errors
    ///
    /// Fails when the data cannot be read.
    fn search_pages(&self, scope: &PageScope, query: &str) -> Result<Listing<Page>>;
    /// The page with the data of now. When it may be another one, [`BackendEvent::PageChanged`] says so,
    /// once for each call of this.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such page. Fails when its template or the data
    /// cannot be read.
    fn page(&self, scope: &PageScope, id: &str) -> Result<PageContent>;

    /// The workflows of the workspace and of its projects.
    ///
    /// # Errors
    ///
    /// Fails when they cannot be read.
    fn workflows(&self, workspace: &WorkspaceId) -> Result<Listing<Arc<Workflow>>>;
    /// The bricks that steps are made of.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotOffered`] without workflows.
    fn bricks(&self) -> Result<Vec<BrickInfo>> {
        Err(BackendError::not_offered("bricks of workflows"))
    }
    /// The schemas that a workflow can name, by their names.
    ///
    /// # Errors
    ///
    /// Fails when the folder of the schemas cannot be read.
    fn schemas(&self) -> Result<Vec<SchemaInfo>> {
        Err(BackendError::not_offered("schemas of workflows"))
    }
    /// The workflow as JSON, the way it is written: `docs/workflows.md`.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workflow.
    fn workflow_definition(&self, _workflow: &WorkflowId) -> Result<Value> {
        Err(BackendError::not_offered("definition of a workflow"))
    }
    /// All that is wrong with a definition. Without `project`, the workflow is of all projects.
    ///
    /// # Errors
    ///
    /// Fails when the check could not be made. What is wrong with the definition is no error.
    fn check_workflow(
        &self,
        _workspace: &WorkspaceId,
        _project: Option<&ProjectId>,
        _definition: &Value,
    ) -> Result<Vec<WorkflowProblem>> {
        Err(BackendError::not_offered("check a workflow"))
    }
    /// For each step, which of the others it can take its input from besides those it takes from already.
    /// Empty for a definition that cannot be read.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotOffered`] without workflows.
    fn workflow_joints(&self, _definition: &Value) -> Result<Vec<Joint>> {
        Err(BackendError::not_offered("joints of a workflow"))
    }
    /// Keeps a workflow, a new one or in place of `workflow`. One that cannot run is refused.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when it cannot run, [`ErrorKind::NotFound`] when there is no such
    /// workspace or `workflow`.
    fn save_workflow(
        &self,
        _workspace: &WorkspaceId,
        _project: Option<&ProjectId>,
        _workflow: Option<&WorkflowId>,
        _definition: &Value,
    ) -> Result<WorkflowId> {
        Err(BackendError::not_offered("save a workflow"))
    }
    /// Its runs stay.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such workflow.
    fn remove_workflow(&self, _workflow: &WorkflowId) -> Result<()> {
        Err(BackendError::not_offered("remove a workflow"))
    }
    /// Carries out one step of a definition that need not be saved, with this input, and waits for it.
    /// A brick that is paid for is refused. What the step does to a server, it really does.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] for a brick that is paid for and for settings or an input that are
    /// not right, [`ErrorKind::NotFound`] when there is no such brick or schema. A step that fails
    /// is a [`Trial`] too.
    fn try_step(
        &self,
        _workspace: &WorkspaceId,
        _project: Option<&ProjectId>,
        _step: &Value,
        _input: Option<&Value>,
    ) -> Result<Trial> {
        Err(BackendError::not_offered("try a step"))
    }

    /// The runs of all projects, the newest first, the archived ones too. A call of an agent has its
    /// time and its price here, [`Backend::run`] knows the rest.
    ///
    /// # Errors
    ///
    /// Fails when they cannot be read.
    fn runs(&self, workspace: &WorkspaceId) -> Result<Listing<Run>>;
    /// One run with all that is known of it: the outputs, the tokens and the tools.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such run.
    fn run(&self, run: &RunId) -> Result<Run>;
    /// The runs that go on now, of all workspaces. It does not wait, so it can be asked before the window
    /// closes.
    fn busy_runs(&self) -> Vec<BusyRun> {
        Vec::new()
    }
    /// Starts a run and does not wait for it.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the workflow runs in the project already, can cost more than was
    /// agreed, does not fit the project or its input, or cannot run at all. [`ErrorKind::NotFound`]
    /// when the workflow, the project, the worktree or its folder is gone.
    fn start_run(&self, run: &NewRun) -> Result<RunId>;
    /// It does not wait for the end.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when it has ended already, [`ErrorKind::NotFound`] when there is no
    /// such run.
    fn stop_run(&self, run: &RunId) -> Result<()>;
    /// Puts a run away from the list.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when it has not ended yet, [`ErrorKind::NotFound`] when there is no
    /// such run.
    fn archive_run(&self, run: &RunId) -> Result<()>;

    /// The contents of one folder, `folder` is the path from `cwd`, an empty one is `cwd` itself.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such folder. Fails when it cannot be read; an entry
    /// that cannot be read is only a problem of the listing.
    fn files(&self, cwd: &Path, folder: &str) -> Result<Listing<FileEntry>>;
    /// The paths of all files under `cwd` from there, in the order of their names. Those that git
    /// ignores are left out.
    ///
    /// # Errors
    ///
    /// Fails when the folder cannot be read.
    fn file_paths(&self, cwd: &Path) -> Result<Listing<String>>;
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
    /// Starts a search in the contents of the files of [`Backend::file_paths`], for an open one in
    /// its text of now. What it finds comes as [`BackendEvent::TextFound`] with the number `search`.
    /// It ends the search in this folder that was started before it.
    ///
    /// # Errors
    ///
    /// Fails when the search could not begin, such as for a pattern that is no regular expression.
    fn search_text(
        &self,
        cwd: &Path,
        query: &SearchQuery,
        search: SearchId,
    ) -> Result<()>;
    /// Ends the search, also one whose start is still on its way. It does not wait.
    fn stop_search(&self, cwd: &Path, search: SearchId);

    /// The branch and the files that differ from the last commit.
    ///
    /// # Errors
    ///
    /// Fails when git cannot be asked. A folder in no repository has an empty status.
    fn git_status(&self, cwd: &Path) -> Result<GitStatus>;
    /// What a file has against the last commit, `None` is all the changed ones. The text of an open
    /// document goes before that of the disk. The patch has the whole file around the changes, if it
    /// is not a large one.
    ///
    /// # Errors
    ///
    /// Fails when git or the files cannot be read.
    fn diff(&self, cwd: &Path, path: Option<&str>) -> Result<Patch>;
    /// What Claude has changed by the edit of the file at `path`, from the texts in the conversation, so
    /// it stays the same after a commit and after later edits. [`Patch::files`] is empty when the file
    /// is not in the folder now, so that it cannot be opened.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the conversation does not have the texts of the edit.
    fn diff_of_edit(&self, cwd: &Path, path: &str, edit: &FileEdit)
    -> Result<Patch>;
    /// Puts the files into the index of git as they are on the disk, or takes them back out of it.
    /// A renamed file needs both its paths.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] with what git has said when it did not do it.
    fn set_staged(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<()>;
    /// Commits what is staged, all of it: what was staged in a terminal too. The hooks of the
    /// repository run and it takes as long as they do. When git refuses it, the cause of the error is
    /// all that git and the hooks have said.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when git or a hook did not let it through.
    fn commit(&self, cwd: &Path, message: &str) -> Result<()>;
    /// Brings the files back to the last commit, on the disk and in the index. A file that is not in
    /// it is gone then. What they are now is in the trash.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] with what git has said. Fails when a file cannot be put in the trash,
    /// and it stays as it is then.
    fn throw_away(&self, cwd: &Path, paths: &[String]) -> Result<()>;

    /// The tasks of the Taskfile in the folder.
    ///
    /// # Errors
    ///
    /// Fails when the Taskfile cannot be read. A folder without one has no tasks.
    fn tasks(&self, cwd: &Path) -> Result<Listing<TaskInfo>>;
    /// Starts a shell, or a task when one is given. The terminal is the caller's, the backend keeps no
    /// list of them.
    ///
    /// # Errors
    ///
    /// Fails when the shell does not start.
    fn open_terminal(&self, terminal: &NewTerminal) -> Result<OpenedTerminal>;

    /// The lines with these numbers, from one, of a file that need not be open. One that is not there
    /// is empty.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read.
    fn lines(
        &self,
        cwd: &Path,
        path: &str,
        numbers: &[usize],
    ) -> Result<Vec<String>>;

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

    /// What an agent working on a project gets: the documentation of the workspace and then of the
    /// project.
    ///
    /// # Errors
    ///
    /// Fails when the pages of the workspace or of the project cannot be read. A subfolder that
    /// cannot be is a problem of the listing.
    fn agent_context(
        &self,
        workspace: &WorkspaceId,
        project: &ProjectId,
    ) -> Result<Listing<ContextPage>> {
        let mut context = Listing::default();
        for scope in [
            PageScope::Workspace(workspace.clone()),
            PageScope::Project(project.clone()),
        ] {
            let mut folders = vec![String::new()];
            while let Some(folder) = folders.pop() {
                let pages = match self.pages(&scope, &folder) {
                    Ok(pages) => pages,
                    // A subfolder that cannot be read must not hide the rest of the context.
                    Err(error)
                        if error.kind != ErrorKind::NotFound
                            && !folder.is_empty() =>
                    {
                        context.problems.push(error);
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                context.problems.extend(pages.problems);
                let mut inner = Vec::new();
                for page in pages.items {
                    if page.is_folder {
                        inner.push(page.id);
                    } else {
                        context.items.push(ContextPage {
                            scope: scope.clone(),
                            page,
                        });
                    }
                }
                // The stack is taken from its end, reversing keeps the order of the tree.
                folders.extend(inner.into_iter().rev());
            }
        }
        Ok(context)
    }
}

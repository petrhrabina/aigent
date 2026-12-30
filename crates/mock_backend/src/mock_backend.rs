//! A backend that has everything in memory only. It neither reads nor writes the disk and starts no
//! processes. After a restart it always begins the same, so that an error from the log can be
//! repeated.

mod chat;
mod code;
mod configuration;
mod conversation;
mod documents;
mod files;
mod pages;
mod samples;
mod servers;
mod simulation;
mod tracked;
mod world;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use app_state::Parts;
use domain::{
    Backend, BackendError, BackendEvent, BrickInfo, BusyRun, ChatOption, CopyError,
    Decision, DocumentCopy, DocumentOrigin, DocumentText, EventSender, Feature,
    FileEdit, FileEntry, Item, Joint, Listing, LostFile, NewProject, NewRun,
    NewThread, NewWorktree, OpenedDocument, Page, PageContent, PageScope, Profile,
    ProfileId, Project, ProjectId, Result, Rows, Run, RunId, Saved, SchemaInfo,
    State, TaskInfo, Thread, ThreadDetail, ThreadId, ThreadStatus, Trial, Workflow,
    WorkflowId, WorkflowProblem, Workspace, WorkspaceId, Worktree, WorktreeId,
    WorktreeLoss, checked_name, folder_name, main_thread, parse_taskfile,
};
use futures::channel::mpsc::UnboundedReceiver;
use git::{Change, ChangeKind, Changed, Patch, Repositories, Status};
use language::{Grammar, Language};
use search::{Found, Id, Query, Searcher};
use serde_json::Value;
use settings::Configuration;
use simulation::{Simulation, written};
use terminal::{FakeShell, Opened, Shells, Start};
use workflow::Checker;

use crate::pages::{MockPage, Pages};
use chat::{Chat, Clock};
use documents::Documents;
use files::Files;

pub use samples::{edited_turn, every_item, long_answer, long_conversation};

/// How long the world existed before the start. Even the oldest run has to fit into it.
const HISTORY: Duration = Duration::from_hours(168);

/// What a server says when a step is tried.
const ANSWER: &str = r#"{
  "author": { "name": "Jana" },
  "description": "The discount is taken twice.",
  "labels": ["bug", "orders"],
  "title": "The total is wrong"
}"#;

struct RunRecord {
    id: RunId,
    simulation: Simulation,
    workspace: WorkspaceId,
    project: ProjectId,
    worktree: Option<WorktreeId>,
    /// The time from the beginning of the world.
    started: Duration,
    stopped_after: Option<Duration>,
    archived: bool,
    input: Option<Value>,
    /// The window knows that it is over.
    is_end_told: bool,
}

#[derive(Default)]
struct Data {
    workspaces: Vec<(Workspace, Vec<Simulation>)>,
    profiles: Vec<Profile>,
    projects: Vec<Project>,
    worktrees: Vec<Worktree>,
    threads: Vec<(WorkspaceId, Thread)>,
    chats: HashMap<ThreadId, Chat>,
    drafts: HashMap<ThreadId, String>,
    /// The thread in sight, another one that finishes is unread.
    watched: Option<ThreadId>,
    /// The files by the main folder of a workspace, its worktrees have the same ones.
    files: Vec<(PathBuf, &'static Files)>,
    /// The branch by the folder, of the main one and of each worktree.
    branches: HashMap<PathBuf, String>,
    terminals: Vec<FakeShell>,
    /// Diagnostics by the main folder of a workspace.
    diagnostics: Vec<(PathBuf, Vec<code::Mark>)>,
    /// The folders whose language servers were started again, in that order.
    restarts: Vec<PathBuf>,
    runs: Vec<RunRecord>,
    ui_state: HashMap<String, Value>,
    damaged_threads: HashMap<WorkspaceId, String>,
    next_commit: Option<BackendError>,
    /// The workspaces whose next load of threads fails.
    failing_threads: HashSet<WorkspaceId>,
    next_id: usize,
}

pub struct MockBackend {
    data: Mutex<Data>,
    /// The delay of each answer, so that loading is seen.
    delay: Duration,
    created: Instant,
    /// When the world began. A fixed time, or the times of messages would differ at each read.
    origin: SystemTime,
    /// How far tests and previews have moved the time forward.
    skipped: Mutex<Duration>,
    events: EventSender,
    found: events::Sender<Found>,
    documents: Documents,
    pages: Pages,
    checker: Checker,
    configuration: configuration::Files,
}

impl MockBackend {
    /// All parts of the window over this world.
    #[must_use]
    pub fn parts(self: &Arc<Self>) -> Parts {
        Parts {
            backend: self.clone(),
            shells: Some(self.clone()),
            repositories: Some(self.clone()),
            searcher: Some(self.clone()),
        }
    }

    /// Without workspaces and projects, the caller fills it.
    #[must_use]
    pub fn empty(delay: Duration) -> Self {
        Self {
            data: Mutex::default(),
            delay,
            created: Instant::now(),
            origin: SystemTime::now() - HISTORY,
            skipped: Mutex::default(),
            events: EventSender::default(),
            found: events::Sender::default(),
            documents: Documents::default(),
            pages: Pages::default(),
            checker: Checker::default(),
            configuration: configuration::Files::default(),
        }
    }

    #[must_use]
    pub fn new(delay: Duration) -> Self {
        let backend = Self::empty(delay);
        world::fill(&backend);
        backend
    }

    /// Moves the time, so that runs finish without waiting, and tells of the threads that went on.
    pub fn skip(&self, time: Duration) {
        *self
            .skipped
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += time;
        self.change_threads(|_, _| {});
        self.tell_runs();
    }

    /// Tells of the runs that go on, and once of the end of each.
    fn tell_runs(&self) {
        let mut data = self.data();
        for run in data.runs.iter_mut().filter(|run| !run.is_end_told) {
            run.is_end_told = self.state(run) != State::Running;
            let (workspace, id) = (run.workspace.clone(), run.id.clone());
            self.send(&BackendEvent::RunChanged {
                workspace: workspace.clone(),
                run: id.clone(),
            });
            if run.is_end_told {
                self.send(&BackendEvent::RunEnded { workspace, run: id });
            }
        }
    }

    /// Says that something has changed outside of the application, which the world does not do by
    /// itself.
    pub fn send(&self, event: &BackendEvent) {
        self.events.send(event);
    }

    /// Gives a thread any items and a state, and says that it has changed. So a test can stream an
    /// answer in its own steps.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such thread.
    pub fn give_items(
        &self,
        thread: &ThreadId,
        items: Vec<Arc<Item>>,
        status: ThreadStatus,
    ) -> Result<()> {
        self.data().chat_mut(thread)?.give(items, status);
        self.send(&BackendEvent::ThreadChanged {
            thread: thread.clone(),
        });
        Ok(())
    }

    /// Writes the template of a page as another program does, such as `prices.mdx`. `None` removes it.
    ///
    /// # Errors
    ///
    /// Fails when there is no such workspace or project.
    pub fn write_template(
        &self,
        scope: &PageScope,
        id: &str,
        source: Option<&str>,
    ) -> Result<()> {
        let events = self.pages.write_template(scope, id, source)?;
        for event in &events {
            self.send(event);
        }
        Ok(())
    }

    /// Puts records of one kind there in place of those before. A template reads them by `select <columns>
    /// from <kind>`.
    ///
    /// # Errors
    ///
    /// Fails when there is no such workspace or project.
    pub fn write_records(
        &self,
        scope: &PageScope,
        kind: &str,
        rows: Rows,
    ) -> Result<()> {
        let events = self.pages.write_rows(scope, kind, rows)?;
        for event in &events {
            self.send(event);
        }
        Ok(())
    }

    /// Writes `settings.toml` as the user does in another program.
    pub fn write_settings(&self, text: &str) {
        if self.configuration.write(Some(text), None) {
            self.send(&BackendEvent::ConfigurationChanged);
        }
    }

    /// Writes `keymap.toml` as the user does in another program.
    pub fn write_keys(&self, text: &str) {
        if self.configuration.write(None, Some(text)) {
            self.send(&BackendEvent::ConfigurationChanged);
        }
    }

    /// The text of `settings.toml`.
    pub fn settings_file(&self) -> String {
        self.configuration.settings()
    }

    /// Writes a file as another program does, `None` removes it. An open document is told of it.
    pub fn write_file(&self, cwd: &Path, path: &str, text: Option<&str>) {
        // The world does not know all files, one it does not know is new.
        let files = self.data().files_in(cwd);
        let committed = files.and_then(|files| files.text(path)).ok();
        self.documents.write(cwd, path, text, committed);
        self.file_changed(cwd, path);
        self.git_changed(cwd);
    }

    fn file_changed(&self, cwd: &Path, path: &str) {
        self.send(&BackendEvent::DocumentFileChanged {
            cwd: cwd.to_path_buf(),
            path: path.to_string(),
        });
    }

    /// Makes the next commit fail, as a hook of the repository can.
    pub fn refuse_next_commit(&self, refusal: BackendError) {
        self.data().next_commit = Some(refusal);
    }

    /// The text of a file that was opened or written.
    pub fn file_on_disk(&self, cwd: &Path, path: &str) -> Option<String> {
        self.documents.on_disk(cwd, path)
    }

    /// Makes the next save end this way, whatever it would do.
    pub fn end_next_save(&self, end: std::result::Result<Saved, CopyError>) {
        self.documents.end_next_save(end);
    }

    fn has_folder(&self, cwd: &Path) -> std::result::Result<(), git::Error> {
        let known = self.answer().check_folder(cwd);
        known.map_err(|_| git::Error::NoFolder(cwd.to_path_buf()))
    }

    /// Says that a search has found something.
    pub fn send_found(&self, found: &Found) {
        self.found.send(found);
    }

    /// Says that something is another in git.
    pub fn send_git(&self, changed: &Changed) {
        self.documents.changed.send(changed);
    }

    fn git_changed(&self, cwd: &Path) {
        let cwd = cwd.to_path_buf();
        self.send_git(&Changed::Status(cwd.clone()));
        self.send_git(&Changed::Patches(cwd));
    }

    /// A panic in one call must not break all the others.
    fn data(&self) -> MutexGuard<'_, Data> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The data for one call of the backend, with the delay.
    fn answer(&self) -> MutexGuard<'_, Data> {
        std::thread::sleep(self.delay);
        self.data()
    }

    fn now(&self) -> Duration {
        let skipped = *self
            .skipped
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        HISTORY + self.created.elapsed() + skipped
    }

    fn clock(&self) -> Clock {
        Clock {
            now: self.now(),
            origin: self.origin,
        }
    }

    /// Changes the threads, lets them go on and tells of those that are another now.
    fn change_threads<T>(&self, change: impl FnOnce(&mut Data, Clock) -> T) -> T {
        let mut data = self.answer();
        let before = data.threads.clone();
        let clock = self.clock();
        let result = change(&mut data, clock);
        data.advance_chats(clock);
        let after = data.threads.clone();
        drop(data);
        for (workspace, thread) in after {
            let known = before.iter().find(|(_, it)| it.id == thread.id);
            let Some((_, known)) = known else { continue };
            if known.status == ThreadStatus::Working || *known != thread {
                let thread = thread.id.clone();
                self.send(&BackendEvent::ThreadChanged { thread });
            }
            if *known != thread {
                self.send(&BackendEvent::ThreadListed {
                    workspace,
                    thread,
                    was: known.status,
                });
            }
        }
        result
    }

    /// The data in which the conversations got as far as they should have.
    fn threads_now(&self) -> (MutexGuard<'_, Data>, Clock) {
        let mut data = self.answer();
        let clock = self.clock();
        data.advance_chats(clock);
        (data, clock)
    }

    /// Changes a conversation and by it the thread in the list too.
    fn change_chat<T>(
        &self,
        id: &ThreadId,
        change: impl FnOnce(&mut Chat, Clock) -> Result<T>,
    ) -> Result<T> {
        self.change_threads(|data, clock| {
            data.advance_chats(clock);
            change(data.chat_mut(id)?, clock)
        })
    }

    pub(crate) fn add_workspace_of_world(
        &self,
        workspace: Workspace,
        workflows: &[&str],
    ) {
        let simulations = workflows
            .iter()
            .filter_map(|id| Simulation::find(id))
            .collect();
        self.set_pages(PageScope::Workspace(workspace.id.clone()), Vec::new());
        self.data().workspaces.push((workspace, simulations));
    }

    pub(crate) fn add_project(
        &self,
        workspace: &WorkspaceId,
        name: &str,
        description: &str,
    ) -> ProjectId {
        let mut data = self.data();
        let project = Project {
            id: ProjectId::new(data.new_id("project")),
            workspace: workspace.clone(),
            name: name.to_string(),
            description: description.to_string(),
            archived: false,
        };
        let id = project.id.clone();
        data.projects.push(project);
        drop(data);
        self.set_pages(PageScope::Project(id.clone()), Vec::new());
        id
    }

    fn add_profile(&self, profile: Profile) {
        self.data().profiles.push(profile);
    }

    fn set_pages(&self, scope: PageScope, pages: Vec<MockPage>) {
        self.pages.set(scope, pages);
    }

    fn set_files(&self, workspace: &Path, files: &'static Files) {
        self.data().files.push((workspace.to_path_buf(), files));
    }

    fn set_branch(&self, cwd: &Path, branch: &str) {
        let mut data = self.data();
        data.branches.insert(cwd.to_path_buf(), branch.to_string());
    }

    /// A file whose text is `now` and was `committed` in the last commit.
    fn add_change(
        &self,
        cwd: &Path,
        path: &str,
        committed: Option<String>,
        now: Option<&str>,
    ) {
        self.documents.write(cwd, path, now, committed);
    }

    fn set_diagnostics(&self, cwd: &Path, diagnostics: Vec<code::Mark>) {
        self.data()
            .diagnostics
            .push((cwd.to_path_buf(), diagnostics));
    }

    /// The folders whose language servers the user has started again.
    pub fn restarts(&self) -> Vec<PathBuf> {
        self.data().restarts.clone()
    }

    /// From now on the language server never answers how a text is to be formatted.
    pub fn never_format(&self) {
        self.documents.never_format();
    }

    /// The terminals in the order they were opened, the closed ones too.
    pub fn terminals(&self) -> Vec<FakeShell> {
        self.data().terminals.clone()
    }

    fn archive_project_of_world(&self, project: &ProjectId) {
        for known in &mut self.data().projects {
            known.archived |= known.id == *project;
        }
    }

    /// Returns the folder of a worktree, threads belong to it by that.
    fn add_worktree_of_world(
        &self,
        project: &ProjectId,
        branch: &str,
        missing: bool,
    ) -> String {
        let mut data = self.data();
        let main = data
            .project(project)
            .and_then(|project| data.workspace(&project.workspace))
            .map(|(workspace, _)| workspace.cwd.display().to_string());
        let main =
            main.unwrap_or_else(|error| panic!("the worktree {branch}: {error}"));
        let cwd = format!("{main}/.claude/worktrees/{branch}");
        data.branches
            .insert(PathBuf::from(&cwd), branch.to_string());
        let id = WorktreeId::new(data.new_id("worktree"));
        data.worktrees.push(Worktree {
            id,
            project: Some(project.clone()),
            name: branch.to_string(),
            branch: branch.to_string(),
            cwd: cwd.clone().into(),
            missing,
            locked: None,
        });
        cwd
    }

    /// As one that was made in a terminal: nobody has put it in a project.
    fn take_from_project(&self, cwd: &str) {
        for worktree in &mut self.data().worktrees {
            if worktree.cwd == Path::new(cwd) {
                worktree.project = None;
            }
        }
    }

    /// Locks the worktree over the folder, as Claude Code does while its agent works there.
    pub fn lock_worktree(&self, cwd: &Path, reason: &str) {
        for worktree in &mut self.data().worktrees {
            if worktree.cwd == cwd {
                worktree.locked = Some(reason.to_string());
            }
        }
        self.send(&BackendEvent::WorktreesChanged { cwd: cwd.into() });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn add_thread(
        &self,
        workspace: &WorkspaceId,
        profile: &str,
        cwd: &str,
        project: Option<&ProjectId>,
        title: &str,
        status: ThreadStatus,
        age: Duration,
        archived: bool,
    ) {
        let modified = SystemTime::now() - age;
        let chat = Chat::seeded(title, status, modified, self.now());
        let mut data = self.data();
        let thread = Thread {
            id: ThreadId::new(data.new_id("thread")),
            profile: ProfileId::new(profile),
            title: title.to_string(),
            cwd: cwd.into(),
            project: project.cloned(),
            status,
            created: modified,
            modified,
            archived,
            unread: false,
        };
        data.chats.insert(thread.id.clone(), chat);
        data.threads.push((workspace.clone(), thread));
    }

    fn damage_thread(&self, workspace: &WorkspaceId, file: &str) {
        self.data()
            .damaged_threads
            .insert(workspace.clone(), file.to_string());
    }

    fn fail_threads_once(&self, workspace: &WorkspaceId) {
        self.data().failing_threads.insert(workspace.clone());
    }

    fn add_run(
        &self,
        workflow: &str,
        project: &ProjectId,
        cwd: Option<&str>,
        age: Duration,
        stopped_after: Option<Duration>,
        archived: bool,
    ) {
        let started = self.now().saturating_sub(age);
        let mut data = self.data();
        let workspace = data
            .project(project)
            .map(|project| project.workspace.clone());
        let (Ok(workspace), Some(simulation)) =
            (workspace, Simulation::find(workflow))
        else {
            panic!(
                "the mock world has a run of the unknown {workflow} or {project}"
            );
        };
        let worktree = data
            .worktrees
            .iter()
            .find(|worktree| cwd.is_some_and(|cwd| worktree.cwd == Path::new(cwd)))
            .map(|worktree| worktree.id.clone());
        let mut run = RunRecord {
            id: RunId::new(data.new_id("run")),
            simulation,
            workspace,
            project: project.clone(),
            worktree,
            started,
            stopped_after,
            archived,
            input: None,
            is_end_told: false,
        };
        run.is_end_told = self.state(&run) != State::Running;
        data.runs.push(run);
    }

    fn snapshot(&self, record: &RunRecord) -> Run {
        let elapsed = self.now().saturating_sub(record.started);
        let snapshot = record.simulation.snapshot(elapsed, record.stopped_after);
        Run {
            id: record.id.clone(),
            workflow: record.simulation.workflow.clone(),
            project: record.project.clone(),
            worktree: record.worktree.clone(),
            started: SystemTime::now() - elapsed,
            elapsed: snapshot.elapsed,
            expected: Some(snapshot.expected),
            state: snapshot.state,
            input: None,
            steps: snapshot.steps,
            archived: record.archived,
        }
    }

    fn state(&self, record: &RunRecord) -> State {
        let elapsed = self.now().saturating_sub(record.started);
        record
            .simulation
            .snapshot(elapsed, record.stopped_after)
            .state
    }
}

impl Data {
    fn new_id(&mut self, kind: &str) -> String {
        self.next_id += 1;
        format!("{kind}-{}", self.next_id)
    }

    fn workspace(&self, id: &WorkspaceId) -> Result<&(Workspace, Vec<Simulation>)> {
        Ok(&self.workspaces[self.workspace_index(id)?])
    }

    fn simulations(&self) -> impl Iterator<Item = &Simulation> {
        self.workspaces.iter().flat_map(|(_, it)| it)
    }

    fn workspace_index(&self, id: &WorkspaceId) -> Result<usize> {
        self.workspaces
            .iter()
            .position(|(workspace, _)| workspace.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The workspace {id}")))
    }

    fn project(&self, id: &ProjectId) -> Result<&Project> {
        self.projects
            .iter()
            .find(|project| project.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The project {id}")))
    }

    fn project_mut(&mut self, id: &ProjectId) -> Result<&mut Project> {
        self.projects
            .iter_mut()
            .find(|project| project.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The project {id}")))
    }

    fn worktree_mut(&mut self, id: &WorktreeId) -> Result<&mut Worktree> {
        self.worktrees
            .iter_mut()
            .find(|worktree| worktree.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The worktree {id}")))
    }

    /// By the folder, as it need not be in a project.
    fn workspace_of_worktree(&mut self, id: &WorktreeId) -> Result<&Workspace> {
        let cwd = self.worktree_mut(id)?.cwd.clone();
        let mut workspaces = self.workspaces.iter().map(|(workspace, _)| workspace);
        workspaces
            .find(|workspace| cwd.starts_with(&workspace.cwd))
            .ok_or_else(|| BackendError::not_found(format!("The workspace of {id}")))
    }

    fn thread_mut(&mut self, id: &ThreadId) -> Result<&mut (WorkspaceId, Thread)> {
        self.threads
            .iter_mut()
            .find(|(_, thread)| thread.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The thread {id}")))
    }

    fn chat_mut(&mut self, id: &ThreadId) -> Result<&mut Chat> {
        self.chats
            .get_mut(id)
            .ok_or_else(|| BackendError::not_found(format!("The thread {id}")))
    }

    fn advance_chats(&mut self, clock: Clock) {
        for (_, thread) in &mut self.threads {
            let Some(chat) = self.chats.get_mut(&thread.id) else {
                continue;
            };
            chat.advance(clock);
            let was_busy = matches!(
                thread.status,
                ThreadStatus::Working | ThreadStatus::Waiting
            );
            thread.status = chat.status();
            if was_busy
                && matches!(thread.status, ThreadStatus::Idle | ThreadStatus::Failed)
                && self.watched.as_ref() != Some(&thread.id)
            {
                thread.unread = true;
            }
            thread.modified = chat.modified().unwrap_or(thread.modified);
            // A new thread is named by its first message.
            if thread.title == NEW_THREAD
                && let Some(title) = chat.title()
            {
                thread.title = title;
            }
        }
    }

    fn new_thread(
        &mut self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
        cwd: &Path,
    ) -> Thread {
        let thread = Thread {
            id: ThreadId::new(self.new_id("thread")),
            profile: profile.clone(),
            title: NEW_THREAD.to_string(),
            cwd: cwd.to_path_buf(),
            project: None,
            status: ThreadStatus::Idle,
            created: SystemTime::now(),
            modified: SystemTime::now(),
            archived: false,
            unread: false,
        };
        self.chats.insert(thread.id.clone(), Chat::empty());
        self.threads.push((workspace.clone(), thread.clone()));
        thread
    }

    fn run_mut(&mut self, id: &RunId) -> Result<&mut RunRecord> {
        self.runs
            .iter_mut()
            .find(|run| run.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The run {id}")))
    }

    fn files_in(&self, cwd: &Path) -> Result<&'static Files> {
        self.check_folder(cwd)?;
        code::main_folder(&self.files, cwd)
            .map(|(_, files)| *files)
            .ok_or_else(|| {
                BackendError::not_found(format!("The folder {}", cwd.display()))
            })
    }

    /// A folder the world knows nothing about is on `main`.
    fn branch(&self, cwd: &Path) -> String {
        let branch = self.branches.get(cwd);
        branch.cloned().unwrap_or_else(|| "main".to_string())
    }

    /// A folder that is gone cannot be read.
    fn check_folder(&self, cwd: &Path) -> Result<()> {
        let missing = self
            .worktrees
            .iter()
            .any(|worktree| worktree.cwd == cwd && worktree.missing);
        if missing {
            return Err(BackendError::failed(
                format!("The folder {} cannot be read", cwd.display()),
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "no such file or directory (os error 2)",
                ),
            ));
        }
        Ok(())
    }
}

/// Its shells run nothing, see [`FakeShell`].
impl Shells for MockBackend {
    fn open(&self, start: &Start) -> std::result::Result<Opened, terminal::Error> {
        let mut data = self.answer();
        if data.check_folder(&start.cwd).is_err() {
            return Err(terminal::Error::NoFolder(start.cwd.clone()));
        }
        let branch = data.branch(&start.cwd);
        let status = git_status(&branch, &self.documents.changes(&start.cwd));
        let (shell, opened) = FakeShell::open(start, branch, status);
        data.terminals.push(shell);
        Ok(opened)
    }
}

/// Over the texts in `Documents`, nothing is on the disk.
impl Repositories for MockBackend {
    fn changed(&self) -> UnboundedReceiver<Changed> {
        self.documents.changed.subscribe()
    }

    fn status(&self, cwd: &Path) -> std::result::Result<Status, git::Error> {
        self.has_folder(cwd)?;
        Ok(Status {
            branch: Some(self.data().branch(cwd)),
            changes: self.documents.changes(cwd),
            ..Status::default()
        })
    }

    fn diff(
        &self,
        cwd: &Path,
        path: Option<&str>,
    ) -> std::result::Result<Patch, git::Error> {
        self.has_folder(cwd)?;
        Ok(self.documents.patch(cwd, path))
    }

    fn set_staged(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> std::result::Result<(), git::Error> {
        self.has_folder(cwd)?;
        self.documents.stage(cwd, paths, is_staged)?;
        self.git_changed(cwd);
        Ok(())
    }

    fn commit(
        &self,
        cwd: &Path,
        message: &str,
    ) -> std::result::Result<(), git::Error> {
        if message.trim().is_empty() {
            return Err(git::Error::refused("A commit needs a message"));
        }
        self.has_folder(cwd)?;
        if let Some(refusal) = self.data().next_commit.take() {
            return Err(refusal.into());
        }
        self.documents.commit(cwd)?;
        self.git_changed(cwd);
        Ok(())
    }

    fn throw_away(
        &self,
        cwd: &Path,
        paths: &[String],
    ) -> std::result::Result<(), git::Error> {
        self.has_folder(cwd)?;
        self.documents.throw_away(cwd, paths)?;
        for path in paths {
            self.file_changed(cwd, path);
        }
        self.git_changed(cwd);
        Ok(())
    }
}

/// Each search is at its end once it was started.
impl Searcher for MockBackend {
    fn found(&self) -> UnboundedReceiver<Found> {
        self.found.subscribe()
    }

    fn paths(
        &self,
        cwd: &Path,
        _: &[String],
    ) -> std::result::Result<loadable::Listing<String, search::Error>, search::Error>
    {
        let data = self.answer();
        let files = data.files_in(cwd);
        let files = files.map_err(|_| search::Error::NoFolder(cwd.to_path_buf()))?;
        let paths = files.paths().map(str::to_string);
        Ok(paths.collect::<Vec<_>>().into())
    }

    fn start(
        &self,
        cwd: &Path,
        query: &Query,
        _: &[String],
        search: Id,
    ) -> std::result::Result<(), search::Error> {
        let data = self.answer();
        let files = data.files_in(cwd);
        let files = files.map_err(|_| search::Error::NoFolder(cwd.to_path_buf()))?;
        let (files, end) = files.search_text(query);
        self.found.send(&Found {
            search,
            files,
            end: Some(end),
        });
        Ok(())
    }

    fn stop(&self, _: &Path, _: Id) {}
}

/// What `git status` prints in a terminal.
fn git_status(branch: &str, changes: &[Change]) -> String {
    let mut text = format!("On branch {branch}\r\n");
    if changes.is_empty() {
        text += "nothing to commit, working tree clean\r\n";
    }
    for change in changes {
        let color = if change.is_staged() { 32 } else { 31 };
        let word = match change.kind {
            ChangeKind::Modified => "modified:   ",
            ChangeKind::Added if change.is_staged() => "new file:   ",
            ChangeKind::Added => "untracked:  ",
            ChangeKind::Deleted => "deleted:    ",
            ChangeKind::Renamed => "renamed:    ",
            ChangeKind::Conflicted => "both modified:   ",
        };
        let path = &change.path;
        text = format!("{text}        \x1b[{color}m{word}{path}\x1b[0m\r\n");
    }
    text
}

impl Backend for MockBackend {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn offers(&self, _: Feature) -> bool {
        true
    }

    fn events(&self) -> UnboundedReceiver<BackendEvent> {
        self.events.subscribe()
    }

    fn workspaces(&self) -> Result<Listing<Workspace>> {
        let data = self.answer();
        let workspaces = data.workspaces.iter();
        Ok(workspaces
            .map(|(workspace, _)| workspace.clone())
            .collect::<Vec<_>>()
            .into())
    }

    fn add_workspace(&self, folder: &Path) -> Result<Workspace> {
        let mut data = self.answer();
        if data.workspaces.iter().any(|(it, _)| it.cwd == folder) {
            return Err(BackendError::refused(format!(
                "The folder {} is a workspace already",
                folder.display()
            )));
        }
        let workspace = Workspace {
            id: WorkspaceId::new(data.new_id("workspace")),
            name: folder_name(folder),
            label: folder.display().to_string(),
            cwd: folder.to_path_buf(),
            missing: false,
        };
        data.files.push((folder.to_path_buf(), &files::UNKNOWN));
        drop(data);
        self.add_workspace_of_world(workspace.clone(), &[]);
        self.send(&BackendEvent::WorkspacesChanged);
        Ok(workspace)
    }

    fn rename_workspace(&self, id: &WorkspaceId, name: &str) -> Result<()> {
        let name = checked_name(name, "A workspace")?;
        let mut data = self.answer();
        let index = data.workspace_index(id)?;
        data.workspaces[index].0.name = name.to_string();
        drop(data);
        self.send(&BackendEvent::WorkspacesChanged);
        Ok(())
    }

    fn remove_workspace(&self, id: &WorkspaceId) -> Result<()> {
        let mut data = self.answer();
        let index = data.workspace_index(id)?;
        data.workspaces.remove(index);
        drop(data);
        self.send(&BackendEvent::WorkspacesChanged);
        Ok(())
    }

    fn move_workspace(&self, id: &WorkspaceId, to: usize) -> Result<()> {
        let mut data = self.answer();
        let index = data.workspace_index(id)?;
        let count = data.workspaces.len();
        if to >= count {
            return Err(BackendError::refused(format!(
                "The workspace cannot be at the index {to}, there are {count}"
            )));
        }
        let moved = data.workspaces.remove(index);
        data.workspaces.insert(to, moved);
        drop(data);
        self.send(&BackendEvent::WorkspacesChanged);
        Ok(())
    }

    fn ui_state(&self, key: &str) -> Result<Option<Value>> {
        Ok(self.answer().ui_state.get(key).cloned())
    }

    fn set_ui_state(&self, key: &str, value: &Value) -> Result<()> {
        let mut data = self.answer();
        data.ui_state.insert(key.to_string(), value.clone());
        Ok(())
    }

    fn configuration(&self) -> Arc<Configuration> {
        self.configuration.now()
    }

    fn set_setting(&self, key: &str, value: Option<&Value>) -> Result<()> {
        if self.configuration.set(key, value)? {
            self.send(&BackendEvent::ConfigurationChanged);
        }
        Ok(())
    }

    fn profiles(&self) -> Result<Listing<Profile>> {
        Ok(self.answer().profiles.clone().into())
    }

    fn projects(&self, workspace: &WorkspaceId) -> Result<Listing<Project>> {
        let data = self.answer();
        data.workspace(workspace)?;
        let projects = data.projects.iter();
        Ok(projects
            .filter(|project| project.workspace == *workspace)
            .cloned()
            .collect::<Vec<_>>()
            .into())
    }

    fn create_project(&self, new: &NewProject) -> Result<Project> {
        let name = checked_name(&new.name, "A project")?;
        {
            let data = self.answer();
            data.workspace(&new.workspace)?;
            let is_taken = data.projects.iter().any(|project| {
                project.workspace == new.workspace
                    && project.name.eq_ignore_ascii_case(name)
            });
            if is_taken {
                return Err(BackendError::refused(format!(
                    "The project “{name}” already exists"
                )));
            }
        }
        let id = self.add_project(&new.workspace, name, new.description.trim());
        self.data().project(&id).cloned()
    }

    fn rename_project(&self, project: &ProjectId, name: &str) -> Result<()> {
        let name = checked_name(name, "A project")?;
        let mut data = self.answer();
        let workspace = data.project(project)?.workspace.clone();
        let is_taken = data.projects.iter().any(|other| {
            other.id != *project
                && other.workspace == workspace
                && other.name.eq_ignore_ascii_case(name)
        });
        if is_taken {
            return Err(BackendError::refused(format!(
                "The project “{name}” already exists"
            )));
        }
        data.project_mut(project)?.name = name.to_string();
        Ok(())
    }

    fn describe_project(
        &self,
        project: &ProjectId,
        description: &str,
    ) -> Result<()> {
        let description = description.trim().to_string();
        self.answer().project_mut(project)?.description = description;
        Ok(())
    }

    fn set_project_archived(
        &self,
        project: &ProjectId,
        is_archived: bool,
    ) -> Result<()> {
        let mut data = self.answer();
        let is_running = data
            .runs
            .iter()
            .any(|run| run.project == *project && self.state(run) == State::Running);
        if is_archived && is_running {
            return Err(BackendError::refused(
                "A workflow runs over the project, stop it first",
            ));
        }
        data.project_mut(project)?.archived = is_archived;
        Ok(())
    }

    fn worktrees(&self, workspace: &WorkspaceId) -> Result<Listing<Worktree>> {
        let data = self.answer();
        data.workspace(workspace)?;
        let main = data.workspace(workspace)?.0.cwd.clone();
        let worktrees = data.worktrees.iter();
        Ok(worktrees
            .filter(|worktree| worktree.cwd.starts_with(&main))
            .cloned()
            .collect::<Vec<_>>()
            .into())
    }

    /// Where it begins and where its folder is does not matter here, all are in one place.
    fn add_worktree(&self, new: &NewWorktree) -> Result<Worktree> {
        let project = &new.project;
        let branch = checked_name(&new.branch, "A worktree")?;
        if branch.contains(char::is_whitespace) {
            return Err(BackendError::refused(
                "The name of a branch cannot have spaces",
            ));
        }
        {
            let data = self.answer();
            data.project(project)?;
            if data.worktrees.iter().any(|other| other.branch == branch) {
                return Err(BackendError::refused(format!(
                    "The branch {branch} already has a worktree"
                )));
            }
        }
        let cwd = self.add_worktree_of_world(project, branch, false);
        let data = self.data();
        data.worktrees
            .iter()
            .find(|worktree| worktree.cwd == Path::new(&cwd))
            .cloned()
            .ok_or_else(|| BackendError::not_found("The new worktree"))
    }

    fn assign_worktree(
        &self,
        worktree: &WorktreeId,
        project: Option<&ProjectId>,
    ) -> Result<()> {
        let mut data = self.answer();
        let main = data.workspace_of_worktree(worktree)?.cwd.clone();
        if let Some(project) = project {
            let workspace = data.project(project)?.workspace.clone();
            if data.workspace(&workspace)?.0.cwd != main {
                return Err(BackendError::refused(
                    "The project is in another workspace than the worktree",
                ));
            }
        }
        data.worktree_mut(worktree)?.project = project.cloned();
        Ok(())
    }

    fn worktree_loss(&self, id: &WorktreeId) -> Result<WorktreeLoss> {
        let worktree = self.answer().worktree_mut(id)?.clone();
        if let Some(reason) = &worktree.locked {
            return Err(BackendError::refused(format!(
                "The worktree is locked: {reason}"
            )));
        }
        if worktree.missing {
            return Ok(WorktreeLoss {
                branch: Some(worktree.branch),
                ..WorktreeLoss::default()
            });
        }
        let files = self.documents.changes(&worktree.cwd).into_iter();
        Ok(WorktreeLoss {
            branch: Some(worktree.branch),
            files: files
                .map(|change| LostFile {
                    path: change.path,
                    modified: Some(self.origin),
                })
                .collect(),
            ..WorktreeLoss::default()
        })
    }

    fn remove_worktree(
        &self,
        worktree: &WorktreeId,
        agreed: &WorktreeLoss,
        _: bool,
    ) -> Result<()> {
        if self.worktree_loss(worktree)? != *agreed {
            return Err(BackendError::refused(
                "The worktree has changed meanwhile, nothing was removed",
            ));
        }
        let mut data = self.answer();
        let is_running = data.runs.iter().any(|run| {
            run.worktree.as_ref() == Some(worktree)
                && self.state(run) == State::Running
        });
        if is_running {
            return Err(BackendError::refused(
                "A workflow runs in the worktree, stop it first",
            ));
        }
        let removed = data.worktree_mut(worktree)?.clone();
        data.worktrees.retain(|known| known.id != *worktree);
        // Without the link the threads would fall to the workspace when the folder is gone.
        for (_, thread) in &mut data.threads {
            if thread.cwd == removed.cwd {
                thread.project.clone_from(&removed.project);
            }
        }
        Ok(())
    }

    fn watch_folders(&self, _: &[PathBuf]) {}

    fn threads(
        &self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
    ) -> Result<Listing<Thread>> {
        let (mut data, _) = self.threads_now();
        data.workspace(workspace)?;
        if data.failing_threads.remove(workspace) {
            return Err(BackendError::failed(
                "The threads cannot be loaded",
                BackendError::failed(
                    "cannot read ~/.claude/projects",
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "permission denied (os error 13)",
                    ),
                ),
            ));
        }

        let mut threads: Vec<_> = data
            .threads
            .iter()
            .filter(|(owner, thread)| {
                owner == workspace && thread.profile == *profile
            })
            .map(|(_, thread)| thread.clone())
            .collect();
        threads.sort_by_key(|thread| std::cmp::Reverse(thread.modified));
        let problems = data.damaged_threads.get(workspace).map(|file| {
            BackendError::failed(
                format!("The thread {file} cannot be read"),
                io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "EOF while parsing a string at line 1 column 87",
                ),
            )
        });
        Ok(Listing {
            items: threads,
            problems: problems.into_iter().collect(),
        })
    }

    fn thread(&self, id: &ThreadId) -> Result<ThreadDetail> {
        let (mut data, clock) = self.threads_now();
        let thread = data.thread_mut(id)?.1.clone();
        let chat = data.chat_mut(id)?;
        Ok(ThreadDetail {
            items: chat.items(clock),
            chat: Some(chat.detail(&thread.cwd)),
            draft: data.drafts.get(id).cloned().unwrap_or_default(),
            thread,
        })
    }

    fn create_thread(&self, new: &NewThread) -> Result<Thread> {
        let mut data = self.answer();
        let cwd = data.workspace(&new.workspace)?.0.cwd.clone();
        Ok(data.new_thread(&new.workspace, &new.profile, &cwd))
    }

    fn worktree_thread(
        &self,
        id: &WorktreeId,
        profile: &ProfileId,
    ) -> Result<Thread> {
        let (mut data, _) = self.threads_now();
        let worktree = data
            .worktrees
            .iter()
            .find(|worktree| worktree.id == *id)
            .cloned()
            .ok_or_else(|| BackendError::not_found(format!("The worktree {id}")))?;
        let threads = data.threads.iter().map(|(_, thread)| thread);
        let of_profile = threads.filter(|thread| thread.profile == *profile);
        if let Some(thread) = main_thread(&worktree, of_profile) {
            return Ok(thread.clone());
        }
        if worktree.missing {
            return Err(BackendError::refused(
                "The folder of the worktree is missing and it has no thread",
            ));
        }
        let workspace = data.workspace_of_worktree(id)?.id.clone();
        Ok(data.new_thread(&workspace, profile, &worktree.cwd))
    }

    fn send_message(&self, id: &ThreadId, text: &str) -> Result<()> {
        self.change_chat(id, |chat, clock| chat.send(text, clock))?;
        self.data().drafts.remove(id);
        Ok(())
    }

    fn stop_thread(&self, id: &ThreadId) -> Result<()> {
        self.change_chat(id, Chat::stop)
    }

    fn answer_request(
        &self,
        id: &ThreadId,
        request: &str,
        decision: &Decision,
    ) -> Result<()> {
        self.change_chat(id, |chat, clock| chat.answer(request, decision, clock))
    }

    fn watch_thread(&self, id: Option<&ThreadId>) {
        self.change_threads(|data, _| {
            data.watched = id.cloned();
            for (_, thread) in &mut data.threads {
                thread.unread &= Some(&thread.id) != id;
            }
        });
    }

    /// Nothing starts here, the simulation always runs.
    fn start_thread(&self, id: &ThreadId) -> Result<()> {
        self.answer().chat_mut(id).map(|_| ())
    }

    fn set_draft(&self, id: &ThreadId, text: &str) -> Result<()> {
        let mut data = self.answer();
        data.chat_mut(id)?;
        data.drafts.insert(id.clone(), text.to_string());
        Ok(())
    }

    fn busy_threads(&self) -> Vec<(WorkspaceId, Thread)> {
        let mut threads = self.data().threads.clone();
        threads.retain(|(_, it)| {
            matches!(it.status, ThreadStatus::Working | ThreadStatus::Waiting)
        });
        threads
    }

    fn set_chat_option(&self, id: &ThreadId, option: &ChatOption) -> Result<()> {
        self.change_chat(id, |chat, clock| {
            chat.set_option(option.clone(), clock);
            Ok(())
        })
    }

    fn take_queued(&self, id: &ThreadId, message: u64) -> Result<String> {
        self.change_chat(id, |chat, _| chat.take_queued(message))
    }

    fn raise_queued(&self, id: &ThreadId, message: u64) -> Result<()> {
        self.change_chat(id, |chat, _| chat.raise_queued(message))
    }

    fn send_queued(&self, id: &ThreadId, message: u64) -> Result<()> {
        self.change_chat(id, |chat, clock| chat.send_queued(message, clock))
    }

    fn rename_thread(&self, id: &ThreadId, title: &str) -> Result<()> {
        let title = checked_name(title, "A thread")?;
        self.change_threads(|data, _| {
            data.thread_mut(id)?.1.title = title.to_string();
            Ok(())
        })
    }

    fn set_thread_archived(&self, id: &ThreadId, is_archived: bool) -> Result<()> {
        let mut data = self.answer();
        let (_, thread) = data.thread_mut(id)?;
        if thread.title.contains(world::LOCKED) {
            return Err(BackendError::failed(
                format!("The thread “{}” cannot be archived", thread.title),
                BackendError::failed(
                    "cannot write ~/.claude/archived.json",
                    io::Error::new(
                        io::ErrorKind::ReadOnlyFilesystem,
                        "read-only file system (os error 30)",
                    ),
                ),
            ));
        }
        thread.archived = is_archived;
        Ok(())
    }

    fn assign_thread(
        &self,
        id: &ThreadId,
        project: Option<&ProjectId>,
    ) -> Result<()> {
        let mut data = self.answer();
        if let Some(project) = project {
            let workspace = data.project(project)?.workspace.clone();
            if data.thread_mut(id)?.0 != workspace {
                return Err(BackendError::refused(
                    "The project is in another workspace than the thread",
                ));
            }
        }
        data.thread_mut(id)?.1.project = project.cloned();
        Ok(())
    }

    fn pages(&self, scope: &PageScope, folder: &str) -> Result<Listing<Page>> {
        drop(self.answer());
        self.pages.folder(scope, folder)
    }

    fn search_pages(&self, scope: &PageScope, query: &str) -> Result<Listing<Page>> {
        drop(self.answer());
        self.pages.search(scope, query)
    }

    fn page(&self, scope: &PageScope, id: &str) -> Result<PageContent> {
        drop(self.answer());
        self.pages.page(scope, id)
    }

    fn workflows(&self, workspace: &WorkspaceId) -> Result<Listing<Arc<Workflow>>> {
        let data = self.answer();
        let (_, simulations) = data.workspace(workspace)?;
        Ok(simulations
            .iter()
            .map(|simulation| simulation.workflow.clone())
            .collect::<Vec<_>>()
            .into())
    }

    fn bricks(&self) -> Result<Vec<BrickInfo>> {
        Ok(self.checker.bricks())
    }

    fn schemas(&self) -> Result<Vec<SchemaInfo>> {
        let schemas = written::schemas().into_iter();
        let schemas = schemas.map(|(name, schema)| SchemaInfo {
            name: name.to_string(),
            schema,
        });
        Ok(schemas.collect())
    }

    fn workflow_definition(&self, id: &WorkflowId) -> Result<Value> {
        let data = self.answer();
        let found = data.simulations().find(|it| it.workflow.id == *id);
        let found = found.map(|it| it.definition.as_ref().clone());
        found.ok_or_else(|| BackendError::not_found(format!("The workflow {id}")))
    }

    fn check_workflow(
        &self,
        _: &WorkspaceId,
        _: Option<&ProjectId>,
        definition: &Value,
    ) -> Result<Vec<WorkflowProblem>> {
        let checked = self.checker.check(definition, written::schema);
        Ok(checked.err().unwrap_or_default())
    }

    fn workflow_joints(&self, definition: &Value) -> Result<Vec<Joint>> {
        Ok(self.checker.joints(definition, written::schema))
    }

    fn save_workflow(
        &self,
        workspace: &WorkspaceId,
        project: Option<&ProjectId>,
        id: Option<&WorkflowId>,
        definition: &Value,
    ) -> Result<WorkflowId> {
        let checked = self.checker.check(definition, written::schema);
        let checked = checked.map_err(|problems| {
            let problems = problems.iter().map(ToString::to_string);
            let problems = problems.collect::<Vec<_>>().join("; ");
            BackendError::refused(format!("The workflow cannot run. {problems}"))
        })?;
        let mut data = self.answer();
        let index = data.workspace_index(workspace)?;
        let id = match id {
            Some(id) => id.clone(),
            None => WorkflowId::new(data.new_id("workflow")),
        };
        let saved =
            Simulation::of(id.as_str(), project.cloned(), definition, &checked);
        let simulations = &mut data.workspaces[index].1;
        match simulations.iter_mut().find(|it| it.workflow.id == id) {
            Some(known) => *known = saved,
            None => simulations.push(saved),
        }
        Ok(id)
    }

    fn remove_workflow(&self, id: &WorkflowId) -> Result<()> {
        for (_, simulations) in &mut self.answer().workspaces {
            simulations.retain(|it| it.workflow.id != *id);
        }
        Ok(())
    }

    /// Asks nobody: the answer is always the same issue, and the output is a sample.
    fn try_step(
        &self,
        _: &WorkspaceId,
        _: Option<&ProjectId>,
        step: &Value,
        _: Option<&Value>,
    ) -> Result<Trial> {
        let bricks = self.checker.bricks();
        let brick = bricks.iter().find(|it| step["brick"] == it.name.as_str());
        if brick.is_none_or(|it| it.is_paid) {
            return Err(BackendError::refused(
                "A step of agent costs money, start the workflow to try it",
            ));
        }
        let output = step["output"].as_str().and_then(written::schema);
        Ok(Trial {
            output: output.map(|it| written::sample_of(&it)),
            content: Some(ANSWER.to_string()),
            error: None,
        })
    }

    fn runs(&self, workspace: &WorkspaceId) -> Result<Listing<Run>> {
        let data = self.answer();
        data.workspace(workspace)?;
        let mut runs: Vec<_> = data
            .runs
            .iter()
            .filter(|run| run.workspace == *workspace)
            .collect();
        runs.sort_by_key(|run| std::cmp::Reverse(run.started));
        Ok(runs
            .into_iter()
            .map(|run| self.snapshot(run))
            .collect::<Vec<_>>()
            .into())
    }

    fn run(&self, id: &RunId) -> Result<Run> {
        let data = self.answer();
        let run = data.runs.iter().find(|run| run.id == *id);
        run.map(|run| Run {
            input: run.input.clone(),
            ..self.snapshot(run)
        })
        .ok_or_else(|| BackendError::not_found(format!("The run {id}")))
    }

    fn busy_runs(&self) -> Vec<BusyRun> {
        let data = self.data();
        let busy = data.runs.iter();
        let busy = busy.filter(|run| self.state(run) == State::Running);
        let busy = busy.map(|run| BusyRun {
            run: run.id.clone(),
            workspace: run.workspace.clone(),
            worktree: run.worktree.clone(),
            name: run.simulation.workflow.name.clone(),
        });
        busy.collect()
    }

    /// By the rules of the engine: a workflow goes once at a time in a project.
    fn start_run(&self, new: &NewRun) -> Result<RunId> {
        let mut data = self.answer();
        let project = data.project(&new.project)?.clone();
        if project.archived {
            return Err(BackendError::refused("The project is archived"));
        }
        let (_, simulations) = data.workspace(&project.workspace)?;
        let simulation = simulations
            .iter()
            .find(|simulation| simulation.workflow.id == new.workflow)
            .cloned()
            .ok_or_else(|| {
                BackendError::not_found(format!("The workflow {}", new.workflow))
            })?;
        let workflow = &simulation.workflow;
        if workflow
            .project
            .as_ref()
            .is_some_and(|it| *it != project.id)
        {
            return Err(BackendError::refused(
                "The workflow belongs to another project",
            ));
        }
        match (&workflow.input, &new.input) {
            (Some(input), Some(given)) => {
                let required = input.schema["required"].as_array();
                let mut names = required.into_iter().flatten();
                let missing = names.find(|it| {
                    it.as_str().is_some_and(|name| given.get(name).is_none())
                });
                if let Some(name) = missing {
                    return Err(BackendError::refused(format!(
                        "The input does not fit the schema {}: {name} is missing",
                        input.name
                    )));
                }
            }
            (Some(input), None) => {
                return Err(BackendError::refused(format!(
                    "The workflow needs the input {}",
                    input.name
                )));
            }
            (None, Some(_)) => {
                return Err(BackendError::refused("The workflow takes no input"));
            }
            (None, None) => {}
        }
        if workflow.max_cost_usd() > new.max_cost_usd {
            return Err(BackendError::refused(
                "The workflow can cost more by now than was agreed to",
            ));
        }

        if let Some(worktree) = &new.worktree {
            let worktree = data
                .worktrees
                .iter()
                .find(|known| {
                    known.id == *worktree
                        && known.project.as_ref() == Some(&new.project)
                })
                .ok_or_else(|| {
                    BackendError::not_found(format!("The worktree {worktree}"))
                })?;
            data.check_folder(&worktree.cwd)?;
        }
        let is_running = data.runs.iter().any(|run| {
            run.project == new.project
                && run.simulation.workflow.id == new.workflow
                && self.state(run) == State::Running
        });
        if is_running {
            return Err(BackendError::refused("The workflow is running already"));
        }

        let id = RunId::new(data.new_id("run"));
        data.runs.push(RunRecord {
            id: id.clone(),
            simulation,
            workspace: project.workspace,
            project: project.id,
            worktree: new.worktree.clone(),
            started: self.now(),
            stopped_after: None,
            archived: false,
            input: new.input.clone(),
            is_end_told: false,
        });
        drop(data);
        self.tell_runs();
        Ok(id)
    }

    fn stop_run(&self, id: &RunId) -> Result<()> {
        let mut data = self.answer();
        let now = self.now();
        let run = data.run_mut(id)?;
        if self.state(run) != State::Running {
            return Err(BackendError::refused("The run has already ended"));
        }
        run.stopped_after = Some(now.saturating_sub(run.started));
        drop(data);
        self.tell_runs();
        Ok(())
    }

    fn archive_run(&self, id: &RunId) -> Result<()> {
        let mut data = self.answer();
        let run = data.run_mut(id)?;
        if self.state(run) == State::Running {
            return Err(BackendError::refused("The run has not ended yet"));
        }
        run.archived = true;
        Ok(())
    }

    fn files(&self, cwd: &Path, folder: &str) -> Result<Listing<FileEntry>> {
        Ok(self.answer().files_in(cwd)?.read_folder(folder))
    }

    /// It runs no commands, so it asks for no edits either.
    fn answer_edit(&self, _: &Path, _: u64, _: Option<String>) -> Result<()> {
        Ok(())
    }

    fn open_document(&self, cwd: &Path, path: &str) -> Result<OpenedDocument> {
        let data = self.answer();
        // A file that a test has written need not be one that the world knows.
        let text = match self.documents.on_disk(cwd, path) {
            Some(text) => text,
            None => data.files_in(cwd)?.text(path)?,
        };
        // The server starts with the first file and looks at the whole project. It says it all again
        // with each next one.
        if let Some((_, all)) = code::main_folder(&data.diagnostics, cwd)
            && documents::serves(path)
        {
            for told in code::of_files(cwd, all) {
                self.send(&BackendEvent::Diagnostics(told));
            }
        }
        let events = self.events.clone();
        self.documents.open(cwd, path, text, events)
    }

    fn reopen_document(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>> {
        self.answer().check_folder(cwd)?;
        let events = self.events.clone();
        Ok(self.documents.reopen(cwd, path, text, origin, events))
    }

    /// The languages that are compiled in the kit have their colours without it.
    fn grammars(&self, _: &'static Language) -> Result<Vec<Grammar>> {
        Ok(Vec::new())
    }

    fn document_text(&self, cwd: &Path, path: &str) -> Result<DocumentText> {
        let text = self.documents.text(cwd, path);
        text.ok_or_else(|| BackendError::not_found(format!("The document {path}")))
    }

    fn diff_of_edit(
        &self,
        cwd: &Path,
        path: &str,
        edit: &FileEdit,
    ) -> Result<Patch> {
        let is_there = self.answer().files_in(cwd)?.text(path).is_ok();
        documents::patch_of_edit(path, edit, is_there)
    }

    fn tasks(&self, cwd: &Path) -> Result<Listing<TaskInfo>> {
        let files = self.answer().files_in(cwd)?;
        match files.text("Taskfile.yml") {
            Ok(text) => Ok(parse_taskfile(&text).into()),
            // Without a Taskfile there are no tasks, it is no error.
            Err(error) if error.kind == domain::ErrorKind::NotFound => {
                Ok(Listing::default())
            }
            Err(error) => Err(error),
        }
    }

    fn lines(
        &self,
        cwd: &Path,
        path: &str,
        numbers: &[usize],
    ) -> Result<Vec<String>> {
        let data = self.answer();
        let text = match self.documents.on_disk(cwd, path) {
            Some(text) => text,
            None => data.files_in(cwd)?.text(path)?,
        };
        let line = |number: &usize| text.lines().nth(number.checked_sub(1)?);
        let lines = numbers.iter().map(|it| line(it).unwrap_or_default());
        Ok(lines.map(str::to_string).collect())
    }

    fn restart_servers(&self, cwd: &Path) -> Result<()> {
        self.answer().restarts.push(cwd.to_path_buf());
        Ok(())
    }
}

/// The name of a thread nobody has written anything to yet.
const NEW_THREAD: &str = "New thread";

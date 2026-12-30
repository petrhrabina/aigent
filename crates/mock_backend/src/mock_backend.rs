//! A backend that has everything in memory only. It neither reads nor writes the disk and starts no
//! processes. After a restart it always begins the same, so that an error from the log can be
//! repeated.

mod chat;
mod code;
mod conversation;
mod documents;
mod explorer;
mod files;
mod pages;
mod preferences;
mod projects;
mod samples;
mod servers;
mod simulation;
mod source;
mod tasks;
mod threads;
mod tracked;
mod workflows;
mod workspaces;
mod worktrees;
mod world;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use app_state::Parts;
use document::{
    Copies, CopyError, DocumentCopy, DocumentOrigin, DocumentText, FileId,
    OpenedDocument, Saved,
};
use domain::{
    Backend, BackendError, Project, ProjectId, Result, Workspace, WorkspaceId,
    Worktree, WorktreeId,
};
use futures::channel::mpsc::UnboundedReceiver;
use git::{Change, ChangeKind, Changed, Patch, Repositories, Status};
use language::{Grammar, Language};
use page::Scope;
use record::Rows;
use search::{Found, Id, Query, Searcher};
use serde_json::Value;
use simulation::Simulation;
use terminal::{FakeShell, Opened, Shells, Start};
use thread::{Profile, ProfileId, Thread, ThreadId, ThreadStatus};
use workflow::{Checker, News, Run, RunId, State};

use crate::pages::{MockPage, Pages};
use chat::{Chat, Clock};
use documents::Documents;
use files::Files;

pub use samples::{edited_turn, every_item, long_answer, long_conversation};

/// How long the world existed before the start. Even the oldest run has to fit into it.
const HISTORY: Duration = Duration::from_hours(168);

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
    copies_say: events::Sender<document::News>,
    servers_say: events::Sender<lsp::News>,
    threads_changed: events::Sender<thread::News>,
    found: events::Sender<Found>,
    files_changed: events::Sender<PathBuf>,
    documents: Documents,
    pages: Pages,
    checker: Checker,
    runs_changed: events::Sender<News>,
    preferences: preferences::Written,
    preferences_changed: events::Sender<()>,
    workspaces_changed: events::Sender<()>,
    projects_changed: events::Sender<()>,
    worktrees_changed: events::Sender<PathBuf>,
}

impl MockBackend {
    /// All parts of the window over this world.
    #[must_use]
    pub fn parts(self: &Arc<Self>) -> Parts {
        Parts {
            backend: self.clone(),
            workspaces: self.clone(),
            projects: self.clone(),
            worktrees: self.clone(),
            shells: Some(self.clone()),
            repositories: Some(self.clone()),
            searcher: Some(self.clone()),
            tasks: Some(self.clone()),
            files: Some(self.clone()),
            pages: Some(self.clone()),
            workflows: Some(self.clone()),
            threads: Some(self.clone()),
            servers: Some(self.clone()),
            documents: Some(self.clone()),
            settings: Some(self.clone()),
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
            copies_say: events::Sender::default(),
            servers_say: events::Sender::default(),
            threads_changed: events::Sender::default(),
            found: events::Sender::default(),
            files_changed: events::Sender::default(),
            documents: Documents::default(),
            pages: Pages::default(),
            checker: Checker::default(),
            runs_changed: events::Sender::default(),
            preferences: preferences::Written::default(),
            preferences_changed: events::Sender::default(),
            workspaces_changed: events::Sender::default(),
            projects_changed: events::Sender::default(),
            worktrees_changed: events::Sender::default(),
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
            self.runs_changed.send(&News::Run {
                workspace: workspace.clone(),
            });
            if run.is_end_told {
                self.runs_changed.send(&News::Ended { workspace, run: id });
            }
        }
    }

    /// Says that something has happened to an open document.
    pub fn send_documents(&self, news: &document::News) {
        self.copies_say.send(news);
    }

    /// Has a language server say something by itself.
    pub fn send_servers(&self, news: &lsp::News) {
        self.servers_say.send(news);
    }

    /// Writes the template of a page as another program does, such as `prices.mdx`. `None` removes it.
    ///
    /// # Errors
    ///
    /// Fails when there is no such workspace or project.
    pub fn write_template(
        &self,
        scope: &Scope,
        id: &str,
        source: Option<&str>,
    ) -> std::result::Result<(), page::Error> {
        self.pages.write_template(scope, id, source)
    }

    /// Puts records of one kind there in place of those before. A template reads them by `select <columns>
    /// from <kind>`.
    ///
    /// # Errors
    ///
    /// Fails when there is no such workspace or project.
    pub fn write_records(
        &self,
        scope: &Scope,
        kind: &str,
        rows: Rows,
    ) -> std::result::Result<(), page::Error> {
        self.pages.write_rows(scope, kind, rows)
    }

    /// Writes `settings.toml` as the user does in another program.
    pub fn write_settings(&self, text: &str) {
        if self.preferences.write(Some(text), None) {
            self.preferences_changed.send(&());
        }
    }

    /// Writes `keymap.toml` as the user does in another program.
    pub fn write_keys(&self, text: &str) {
        if self.preferences.write(None, Some(text)) {
            self.preferences_changed.send(&());
        }
    }

    /// The text of `settings.toml`.
    pub fn settings_file(&self) -> String {
        self.preferences.settings()
    }

    /// Writes a file as another program does, `None` removes it. An open document is told of it.
    pub fn write_file(&self, cwd: &Path, path: &str, text: Option<&str>) {
        // The world does not know all files, one it does not know is new.
        let committed = self.data().text(cwd, path).ok();
        self.documents.write(cwd, path, text, committed);
        self.file_changed(cwd, path);
        self.git_changed(cwd);
    }

    fn file_changed(&self, cwd: &Path, path: &str) {
        self.send_documents(&document::News::FileChanged(FileId {
            cwd: cwd.to_path_buf(),
            path: path.to_string(),
        }));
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

    /// Says that files came or went in the folder.
    pub fn send_files(&self, cwd: &PathBuf) {
        self.files_changed.send(cwd);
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

    pub(crate) fn add_workspace_of_world(
        &self,
        workspace: Workspace,
        workflows: &[&str],
    ) {
        let simulations = workflows
            .iter()
            .filter_map(|id| Simulation::find(id))
            .collect();
        self.set_pages(Scope::Workspace(workspace.id.clone()), Vec::new());
        self.data().workspaces.push((workspace, simulations));
    }

    pub(crate) fn add_project(
        &self,
        workspace: &WorkspaceId,
        name: &str,
        description: &str,
    ) -> ProjectId {
        let mut data = self.data();
        let main = data.workspace(workspace).map(|(it, _)| it.cwd.clone());
        let main =
            main.unwrap_or_else(|error| panic!("the project {name}: {error}"));
        let project = Project {
            id: ProjectId::new(data.new_id("project")),
            main,
            name: name.to_string(),
            description: description.to_string(),
            archived: false,
        };
        let id = project.id.clone();
        data.projects.push(project);
        drop(data);
        self.set_pages(Scope::Project(id.clone()), Vec::new());
        id
    }

    fn add_profile(&self, profile: Profile) {
        self.data().profiles.push(profile);
    }

    fn set_pages(&self, scope: Scope, pages: Vec<MockPage>) {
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
            .map(|project| project.main.display().to_string());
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
        self.worktrees_changed.send(&cwd.to_path_buf());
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
            .and_then(|project| data.workspace_over(&project.main))
            .map(|(workspace, _)| workspace.id.clone());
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

    /// The workspace with this main folder.
    fn workspace_over(&self, main: &Path) -> Result<&(Workspace, Vec<Simulation>)> {
        let mut workspaces = self.workspaces.iter();
        workspaces.find(|(it, _)| it.cwd == main).ok_or_else(|| {
            BackendError::not_found(format!("The workspace {}", main.display()))
        })
    }

    fn project(&self, id: &ProjectId) -> Result<&Project> {
        self.projects
            .iter()
            .find(|project| project.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The project {id}")))
    }

    fn files_in(&self, cwd: &Path) -> Result<&'static Files> {
        self.check_folder(cwd)?;
        code::main_folder(&self.files, cwd)
            .map(|(_, files)| *files)
            .ok_or_else(|| {
                BackendError::not_found(format!("The folder {}", cwd.display()))
            })
    }

    /// The text of a file that nobody has changed.
    fn text(
        &self,
        cwd: &Path,
        path: &str,
    ) -> std::result::Result<String, document::Error> {
        let files = self.files_in(cwd);
        let files =
            files.map_err(|_| document::Error::NoFolder(cwd.to_path_buf()))?;
        files.text(path)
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

    /// Its files and threads are left, as nobody asks for them.
    fn forget_workspace(&self, _: &Workspace) {}

    fn ui_state(&self, key: &str) -> Result<Option<Value>> {
        Ok(self.answer().ui_state.get(key).cloned())
    }

    fn set_ui_state(&self, key: &str, value: &Value) -> Result<()> {
        let mut data = self.answer();
        data.ui_state.insert(key.to_string(), value.clone());
        Ok(())
    }

    fn watch_folders(&self, _: &[PathBuf]) {}
}

impl Copies for MockBackend {
    fn news(&self) -> UnboundedReceiver<document::News> {
        self.copies_say.subscribe()
    }

    fn open(
        &self,
        cwd: &Path,
        path: &str,
    ) -> std::result::Result<OpenedDocument, document::Error> {
        let data = self.answer();
        // A file that a test has written need not be one that the world knows.
        let text = match self.documents.on_disk(cwd, path) {
            Some(text) => text,
            None => data.text(cwd, path)?,
        };
        // The server starts with the first file and looks at the whole project. It says it all again
        // with each next one.
        if let Some((_, all)) = code::main_folder(&data.diagnostics, cwd)
            && documents::serves(path)
        {
            for told in code::of_files(cwd, all) {
                self.send_servers(&lsp::News::Diagnostics(told));
            }
        }
        let say = self.copies_say.clone();
        self.documents.open(cwd, path, text, say)
    }

    fn reopen(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> std::result::Result<Box<dyn DocumentCopy>, document::Error> {
        let known = self.answer().check_folder(cwd);
        known.map_err(|_| document::Error::NoFolder(cwd.to_path_buf()))?;
        let say = self.copies_say.clone();
        Ok(self.documents.reopen(cwd, path, text, origin, say))
    }

    fn text(
        &self,
        cwd: &Path,
        path: &str,
    ) -> std::result::Result<DocumentText, document::Error> {
        let text = self.documents.text(cwd, path);
        text.ok_or_else(|| document::Error::NotOpen(path.to_string()))
    }

    /// The languages that are compiled in the kit have their colours without it.
    fn grammars(
        &self,
        _: &'static Language,
    ) -> std::result::Result<Vec<Grammar>, document::Error> {
        Ok(Vec::new())
    }
}

impl lsp::Host for MockBackend {
    fn news(&self) -> UnboundedReceiver<lsp::News> {
        self.servers_say.subscribe()
    }

    fn restart(&self, cwd: &Path) {
        self.data().restarts.push(cwd.to_path_buf());
    }

    /// It runs no commands, so it asks for no edits either.
    fn answer_edit(&self, _: &Path, _: u64, _: Option<String>) {}
}

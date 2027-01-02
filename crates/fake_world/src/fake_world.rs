//! A made-up world for the tests of the window and for `task preview`. It has everything in memory:
//! it neither reads nor writes the disk and starts no processes. It always begins the same, so that an
//! error from the log can be repeated.

#![deny(missing_docs)]

mod chat;
mod code;
mod conversation;
mod copies;
mod documents;
mod explorer;
mod files;
mod host;
mod pages;
mod plugins;
mod preferences;
mod projects;
mod repositories;
mod samples;
mod searcher;
mod servers;
mod shells;
mod simulation;
mod source;
mod tasks;
mod threads;
mod tracked;
mod workflows;
mod workspaces;
mod worktrees;
mod world;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use document::{CopyError, FileId, Saved};
use page::Scope;
use project::{Project, ProjectId};
use record::Rows;
use search::Found;
use serde_json::Value;
use simulation::Simulation;
use terminal::FakeShell;
use thread::{Thread, ThreadId};
use window::{Folders, Layout, Parts, Store};
use workflow::{Checker, News, RunId};
use workspace::{Workspace, WorkspaceId};
use worktree::{Worktree, WorktreeId};

use crate::pages::{MockPage, Pages};
use chat::{Chat, Clock};
use documents::Documents;
use files::Files;
use plugins::Plugins;

pub use samples::{edited_turn, every_item, long_answer, long_conversation};

/// How long the world existed before the start. Even the oldest run has to fit into it.
const HISTORY: Duration = Duration::from_hours(168);

/// What was asked for is not in the world.
#[derive(Debug, thiserror::Error)]
#[error("{0} does not exist")]
struct Missing(String);

struct RunRecord {
    id: RunId,
    simulation: Simulation,
    workspace: WorkspaceId,
    /// Only those from before have one.
    project: Option<ProjectId>,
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
    layout: Option<Layout>,
    damaged_threads: HashMap<WorkspaceId, String>,
    next_commit: Option<git::Error>,
    /// The folders that the window works over.
    watched_folders: Vec<PathBuf>,
    /// The workspaces whose threads fail to load, and how many times yet.
    failing_threads: HashMap<WorkspaceId, usize>,
    next_id: usize,
}

/// The world. It implements what each part of the application needs of the outside, and [`Self::parts`] gives it to a window.
pub struct FakeWorld {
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
    plugins: Arc<Plugins>,
    checker: Checker,
    runs_changed: events::Sender<News>,
    preferences: preferences::Written,
    preferences_changed: events::Sender<()>,
    workspaces_changed: events::Sender<()>,
    projects_changed: events::Sender<()>,
    worktrees_changed: events::Sender<PathBuf>,
}

impl FakeWorld {
    /// All parts of the window over this world.
    #[must_use]
    pub fn parts(self: &Arc<Self>) -> Parts {
        Parts {
            store: self.clone(),
            folders: self.clone(),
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
            plugins: Some(self.plugins.clone()),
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
            plugins: Arc::default(),
            checker: Checker::default(),
            runs_changed: events::Sender::default(),
            preferences: preferences::Written::default(),
            preferences_changed: events::Sender::default(),
            workspaces_changed: events::Sender::default(),
            projects_changed: events::Sender::default(),
            worktrees_changed: events::Sender::default(),
        }
    }

    /// The world at its beginning. Each answer comes after `delay`.
    #[must_use]
    pub fn new(delay: Duration) -> Self {
        let world = Self::empty(delay);
        world::fill(&world);
        world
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

    /// The plugins, which only change their states.
    pub fn plugins(&self) -> &Plugins {
        &self.plugins
    }

    /// The folders that the window works over, as it has told last.
    pub fn watched_folders(&self) -> Vec<PathBuf> {
        self.data().watched_folders.clone()
    }

    /// How many times a document has asked its language servers what they can do.
    pub fn greetings(&self) -> usize {
        self.documents.greetings()
    }

    /// How many times git has compared files for a diff.
    pub fn patches(&self) -> usize {
        self.documents.patches()
    }

    /// Says that something has happened to an open document.
    pub fn send_documents(&self, news: &document::News) {
        self.copies_say.send(news);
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
    ) -> Result<(), page::Error> {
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
    ) -> Result<(), page::Error> {
        self.pages.write_rows(scope, kind, rows)
    }

    /// Writes `settings.toml` as the user does in another program.
    pub fn write_settings(&self, text: &str) {
        if self.preferences.write(Some(text), None) {
            self.follow_profiles();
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

    /// The text of a file that was opened or written.
    pub fn file_on_disk(&self, cwd: &Path, path: &str) -> Option<String> {
        self.documents.on_disk(cwd, path)
    }

    /// Makes the next save end this way, whatever it would do.
    pub fn end_next_save(&self, end: Result<Saved, CopyError>) {
        self.documents.end_next_save(end);
    }

    /// Says that files came or went in the folder.
    pub fn send_files(&self, cwd: &PathBuf) {
        self.files_changed.send(cwd);
    }

    /// A panic in one call must not break all the others.
    fn data(&self) -> MutexGuard<'_, Data> {
        self.data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The data for one call of the world, with the delay.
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
        let simulations = workflows.iter().filter_map(|id| {
            let found = Simulation::find(id)?;
            let data = self.data();
            let is_taken = data
                .simulations()
                .any(|it| it.workflow.id == found.workflow.id);
            // No two workflows have the same id, also in two workspaces.
            Some(if is_taken {
                found.with_id(format!("{id}-{}", workspace.id))
            } else {
                found
            })
        });
        let simulations = simulations.collect();
        // A worktree has the pages of its repository.
        if !workspace.is_worktree() {
            self.set_pages(Scope::Workspace(workspace.id.clone()), Vec::new());
        }
        let mut data = self.data();
        data.workspaces.push((workspace, simulations));
        data.gather_workspaces();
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

    /// From now on the language server never answers how a text is to be formatted.
    pub fn never_format(&self) {
        self.documents.never_format();
    }
}

impl Data {
    fn new_id(&mut self, kind: &str) -> String {
        self.next_id += 1;
        format!("{kind}-{}", self.next_id)
    }

    fn workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<&(Workspace, Vec<Simulation>), Missing> {
        Ok(&self.workspaces[self.workspace_index(id)?])
    }

    fn simulations(&self) -> impl Iterator<Item = &Simulation> {
        self.workspaces.iter().flat_map(|(_, it)| it)
    }

    fn workspace_index(&self, id: &WorkspaceId) -> Result<usize, Missing> {
        self.workspaces
            .iter()
            .position(|(workspace, _)| workspace.id == *id)
            .ok_or_else(|| Missing(format!("The workspace {id}")))
    }

    /// The workspace with this main folder.
    fn workspace_over(
        &self,
        main: &Path,
    ) -> Result<&(Workspace, Vec<Simulation>), Missing> {
        let mut workspaces = self.workspaces.iter();
        workspaces
            .find(|(it, _)| it.cwd == main)
            .ok_or_else(|| Missing(format!("The workspace {}", main.display())))
    }

    fn project(&self, id: &ProjectId) -> Result<&Project, Missing> {
        self.projects
            .iter()
            .find(|project| project.id == *id)
            .ok_or_else(|| Missing(format!("The project {id}")))
    }

    fn files_in(&self, cwd: &Path) -> Result<&'static Files, Missing> {
        self.check_folder(cwd)?;
        code::main_folder(&self.files, cwd)
            .map(|(_, files)| *files)
            .ok_or_else(|| Missing(format!("The folder {}", cwd.display())))
    }

    /// The text of a file that nobody has changed.
    fn text(&self, cwd: &Path, path: &str) -> Result<String, document::Error> {
        let files = self.files_in(cwd);
        let files =
            files.map_err(|_| document::Error::NotFound(path.to_string()))?;
        files.text(path)
    }

    /// A folder the world knows nothing about is on `main`.
    fn branch(&self, cwd: &Path) -> String {
        let branch = self.branches.get(cwd);
        branch.cloned().unwrap_or_else(|| "main".to_string())
    }

    /// A folder that is gone cannot be read.
    fn check_folder(&self, cwd: &Path) -> Result<(), Missing> {
        let missing = self
            .worktrees
            .iter()
            .any(|worktree| worktree.cwd == cwd && worktree.missing);
        if missing {
            return Err(Missing(format!("The folder {}", cwd.display())));
        }
        Ok(())
    }
}

/// The layout is there until the end of the process.
impl Store for FakeWorld {
    fn layout(&self) -> Result<Option<Layout>, window::Error> {
        Ok(self.answer().layout.clone())
    }

    fn keep_layout(&self, layout: &Layout) -> Result<(), window::Error> {
        self.answer().layout = Some(layout.clone());
        Ok(())
    }
}

/// Nothing serves its folders. The files and threads of one that is forgotten are left, as nobody asks for
/// them.
impl Folders for FakeWorld {
    fn watch(&self, folders: &[PathBuf]) {
        self.data().watched_folders = folders.to_vec();
    }

    fn forget(&self, _: &Path) {}

    fn end(&self) {}
}

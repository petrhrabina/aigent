//! The backend of the window over real data. For now it has the workspaces and the state of the
//! window, projects, both in `store`, worktrees by git, workflows, by `workflow`, files, search, open documents, git and terminals, by the proxy of each folder,
//! pages, and threads, by Claude Code. The rest comes by the phases of `docs/plan.md`, until then it is not offered.
//!
//! The calls wait for the answer of the proxy, of Claude and for the disk, so they belong to a background thread, as those of
//! every [`Backend`] do.

mod claude;
mod colours;
mod configuration;
mod documents;
mod edits;
mod git;
mod handle;
mod keeper;
mod language_server;
mod lines;
mod notifications;
mod page_tools;
mod pages;
mod projects;
mod roots;
mod search;
mod servers;
mod terminal_output;
mod terminals;
mod threads;
mod transcript;
mod workflows;

use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use std::{env, fs, io};

use domain::{
    Backend, BackendError, BackendEvent, BrickInfo, BusyRun, ChatOption,
    ConfigurationFile, Decision, DocumentCopy, DocumentOrigin, DocumentText,
    EventSender, Feature, FileEdit, FileEntry, GitStatus, Joint, Listing,
    NewProject, NewRun, NewTerminal, NewThread, NewWorktree, OpenedDocument,
    OpenedTerminal, Page, PageContent, PageScope, Patch, Profile, ProfileId,
    Project, ProjectId, Result, Run, RunId, SchemaInfo, SearchId, SearchQuery,
    TaskInfo, Thread, ThreadDetail, ThreadId, Trial, Workflow, WorkflowId,
    WorkflowProblem, Workspace, WorkspaceId, Worktree, WorktreeId, WorktreeLoss,
    checked_name, folder_name,
};
use futures::channel::mpsc::UnboundedReceiver;
use grammars::Grammars;
use language::{Grammar, Language};
use parking_lot::Mutex;
use proxy::search::LeftOut;
use rpc::{
    RpcError,
    proxy::{PathRequest, ProxyNotification, ProxyRequest, ProxyResponse},
};
use serde_json::Value;
use settings::Configuration;
use store::{Store, WorkspaceRow};

use configuration::Configured;
use handle::{Handle, NoAnswer};
use roots::Roots;

use crate::pages::Pages;
use threads::Threads;
use workflows::Workflows;

pub use crate::pages::PageFolders;
pub use claude::ClaudeSettings;
pub use configuration::ConfigurationFiles;
pub use terminals::ShellSettings;
pub use transcript::TranscriptReader;

/// How long an answer of the proxy may take. A large repository on a slow disk fits into it.
const LIMIT: Duration = Duration::from_secs(30);

/// How long the end of the application waits for the language servers. One that does not listen is
/// killed a bit sooner.
const TO_END: Duration = Duration::from_secs(4);

pub struct LocalBackend {
    store: Store,
    /// The proxy of each folder that is used, a main folder or a worktree.
    proxies: Roots,
    /// Held while the main thread of a worktree is looked for and made.
    making_thread: Mutex<()>,
    events: EventSender,
    /// `None` offers no threads.
    threads: Option<Threads>,
    /// Without it only the languages that are compiled in the kit have colours.
    grammars: Option<Grammars>,
    /// `None` offers no workflows.
    workflows: Option<Workflows>,
    /// `None` offers no terminals and no tasks.
    shell: Option<ShellSettings>,
    /// `None` offers no pages. The threads look here too, once Claude starts.
    pages: Arc<OnceLock<Arc<Pages>>>,
    /// `None` offers no settings, the default ones hold.
    configured: Option<Arc<Configured>>,
    /// The program git does not start until it is set.
    environment: Arc<OnceLock<()>>,
}

impl LocalBackend {
    /// Starts nothing yet, the proxy of a folder starts with the first call for it. It has no threads:
    /// they are those of the person, so only [`Self::with_claude`] adds them.
    #[must_use]
    pub fn new(store: Store) -> Self {
        Self {
            store,
            proxies: Roots::new(roots::IDLE),
            making_thread: Mutex::default(),
            events: EventSender::default(),
            threads: None,
            grammars: None,
            workflows: None,
            shell: None,
            pages: Arc::default(),
            configured: None,
            environment: Arc::new(OnceLock::from(())),
        }
    }

    /// Ends the proxy of a folder this long after nobody has needed it.
    #[must_use]
    pub fn with_idle_folders(self, idle: Duration) -> Self {
        Self {
            proxies: Roots::new(idle),
            ..self
        }
    }

    /// With the settings and the keys of the user. It comes before [`Self::with_claude`], which looks
    /// there for its program.
    #[must_use]
    pub fn with_configuration(self, files: ConfigurationFiles) -> Self {
        let configured = Configured::start(files, self.events.clone());
        Self {
            configured: Some(configured),
            ..self
        }
    }

    /// The program git waits until this is set: its hooks need the environment of the login shell.
    #[must_use]
    pub fn with_environment(self, environment: Arc<OnceLock<()>>) -> Self {
        Self {
            environment,
            ..self
        }
    }

    /// With the grammars that are not compiled in the kit, which come from the network.
    #[must_use]
    pub fn with_grammars(self, grammars: Grammars) -> Self {
        Self {
            grammars: Some(grammars),
            ..self
        }
    }

    /// Offers terminals and the tasks of the Taskfile too. A shell reads and writes the files of its user,
    /// such as the history, so only this adds them.
    #[must_use]
    pub fn with_shell(self, shell: ShellSettings) -> Self {
        Self {
            shell: Some(shell),
            ..self
        }
    }

    /// Offers the pages too. When there are none, those that Aigent brings are written to the folder, once.
    ///
    /// # Errors
    ///
    /// Fails when the thread of the pages does not start.
    pub fn with_pages(self, folders: PageFolders) -> Result<Self> {
        let pages = Pages::start(&self.store, folders, self.events.clone())?;
        if self.pages.set(pages).is_err() {
            tracing::error!("the folders of pages cannot be set twice");
        }
        Ok(self)
    }

    /// Offers the threads of Claude Code too. It starts with the first use, and ends with the backend.
    ///
    /// # Errors
    ///
    /// Fails when the thread that looks after idle sessions does not start.
    pub fn with_claude(mut self, settings: ClaudeSettings) -> Result<Self> {
        let (store, events) = (self.store.clone(), self.events.clone());
        let (pages, configured) = (self.pages.clone(), self.configured.clone());
        self.threads =
            Some(Threads::new(settings, configured, store, events, pages)?);
        Ok(self)
    }

    /// Offers workflows too, over the schemas, the pages and the runs in the home folder. Their agents
    /// are the Claude of [`Self::with_claude`], which comes before this. Runs that did not end with an
    /// earlier Aigent are told so.
    ///
    /// # Errors
    ///
    /// Fails when the home folder cannot be used or the runs cannot be read.
    pub fn with_workflows(mut self) -> Result<Self> {
        let claude = self.threads.as_ref().map(Threads::claude);
        let (store, events) = (self.store.clone(), self.events.clone());
        self.workflows = Some(Workflows::open(store, claude, events)?);
        Ok(self)
    }

    fn workflows(&self, call: &str) -> Result<&Workflows> {
        let workflows = self.workflows.as_ref();
        workflows.ok_or_else(|| BackendError::not_offered(call))
    }

    fn threads(&self, call: &str) -> Result<&Threads> {
        let threads = self.threads.as_ref();
        threads.ok_or_else(|| BackendError::not_offered(call))
    }

    fn pages(&self, call: &str) -> Result<&Arc<Pages>> {
        let pages = self.pages.get();
        pages.ok_or_else(|| BackendError::not_offered(call))
    }

    fn shell(&self, call: &str) -> Result<&ShellSettings> {
        let shell = self.shell.as_ref();
        shell.ok_or_else(|| BackendError::not_offered(call))
    }

    /// What the user wants to see in no list of files.
    fn left_out(&self) -> Vec<String> {
        self.configuration().settings.files.left_out.clone()
    }

    /// The main folder of a workspace.
    fn main_folder(&self, id: &WorkspaceId) -> Result<PathBuf> {
        Ok(self.workspace_row(id)?.cwd)
    }

    /// Ends the proxy of a folder that is no longer used, such as that of a removed workspace.
    /// Another call for the folder would start a new one.
    pub fn close_root(&self, cwd: &Path) {
        self.proxies.lock().remove(cwd);
    }

    /// The proxy of the folder, started when there is none.
    fn proxy(&self, cwd: &Path) -> Result<Arc<Handle>> {
        if let Some(running) = self.proxies.lock().get(cwd) {
            return Ok(running.clone());
        }
        // A folder that is gone gets no threads. The look at a slow disk holds up no other folder.
        let what = format!("The folder {}", cwd.display());
        fs::read_dir(cwd).map_err(|error| cannot_read(&what, error))?;

        match self.proxies.lock().entry(cwd.to_path_buf()) {
            // Another call was faster.
            Entry::Occupied(running) => Ok(running.get().clone()),
            Entry::Vacant(place) => {
                let handle = Handle::start(cwd, self.events.clone(), LIMIT);
                let handle = handle.map_err(|error| {
                    BackendError::failed(format!("{what} cannot be opened"), error)
                })?;
                tracing::debug!(cwd = %cwd.display(), "the proxy of a folder starts");
                self.proxies.wake();
                Ok(place.insert(Arc::new(handle)).clone())
            }
        }
    }

    /// Has git change the repository of the folder, and waits as long as it takes.
    fn change_git(
        &self,
        cwd: &Path,
        request: ProxyRequest,
        failure: &str,
    ) -> Result<()> {
        // The hooks and the programs that sign and filter need it.
        self.environment.wait();
        match self.ask(cwd, |proxy| proxy.request_long(request))? {
            Ok(_) => Ok(()),
            Err(error) => Err(git::not_changed(failure, error)),
        }
    }

    /// Calls the proxy of the folder. One that has ended is an error of this call and is forgotten,
    /// so that the next call, as the button Retry makes, starts a new one.
    fn ask<T>(
        &self,
        cwd: &Path,
        call: impl FnOnce(&Handle) -> std::result::Result<T, NoAnswer>,
    ) -> Result<std::result::Result<T, NoAnswer>> {
        let proxy = self.proxy(cwd)?;
        let answer = call(&proxy);
        if matches!(answer, Err(NoAnswer::Ended))
            && let Entry::Occupied(running) =
                self.proxies.lock().entry(cwd.to_path_buf())
            && Arc::ptr_eq(running.get(), &proxy)
        {
            running.remove();
        }
        Ok(answer)
    }
}

/// The files as the proxy has them. A path can lead out of the folder, to the rest of the repository.
fn paths_in(cwd: &Path, paths: &[String]) -> Vec<PathBuf> {
    paths.iter().map(|path| cwd.join(path)).collect()
}

/// The workspace by its record, with what only the disk knows.
fn workspace(row: WorkspaceRow) -> Workspace {
    Workspace {
        id: row.id,
        name: row.name,
        label: short_path(&row.cwd, env::home_dir().as_deref()),
        missing: !row.cwd.is_dir(),
        cwd: row.cwd,
    }
}

/// The path with `~` in place of the folder of the user.
fn short_path(path: &Path, home: Option<&Path>) -> String {
    let inside = home.and_then(|home| path.strip_prefix(home).ok());
    match inside {
        Some(inside) if inside.as_os_str().is_empty() => "~".to_string(),
        Some(inside) => format!("~/{}", inside.display()),
        None => path.display().to_string(),
    }
}

/// A read of the disk that failed.
fn cannot_read(what: &str, error: io::Error) -> BackendError {
    match error.kind() {
        io::ErrorKind::NotFound => BackendError::not_found(what),
        _ => BackendError::failed(format!("{what} cannot be read"), error),
    }
}

/// `folder` in `cwd`. The root has an empty name, joining that would add a slash.
fn joined(cwd: &Path, folder: &str) -> PathBuf {
    match folder {
        "" => cwd.to_path_buf(),
        folder => cwd.join(folder),
    }
}

/// The entry for a path that `ReadDir` gave.
fn entry(folder: &str, path: &Path, is_folder: bool) -> Result<FileEntry> {
    let name = path.file_name().and_then(|name| name.to_str());
    let Some(name) = name else {
        return Err(BackendError::failed(
            format!("{} is left out, its name is no text", path.display()),
            io::Error::from(io::ErrorKind::InvalidData),
        ));
    };
    Ok(FileEntry {
        path: match folder {
            "" => name.to_string(),
            folder => format!("{folder}/{name}"),
        },
        name: name.to_string(),
        is_folder,
    })
}

impl Backend for LocalBackend {
    fn name(&self) -> &'static str {
        "local"
    }

    fn offers(&self, feature: Feature) -> bool {
        match feature {
            Feature::Files
            | Feature::Git
            | Feature::Changes
            | Feature::Projects
            | Feature::FileSearch
            | Feature::TextSearch
            | Feature::LanguageServers => true,
            Feature::Threads | Feature::Profiles => self.threads.is_some(),
            Feature::Terminals | Feature::Tasks => self.shell.is_some(),
            Feature::Workflows => self.workflows.is_some(),
            Feature::Pages => self.pages.get().is_some(),
            Feature::Settings => self.configured.is_some(),
        }
    }

    fn events(&self) -> UnboundedReceiver<BackendEvent> {
        let events = self.events.subscribe();
        if let Some(pages) = self.pages.get() {
            pages.has_listener();
        }
        events
    }

    fn workspaces(&self) -> Result<Listing<Workspace>> {
        let rows = self.store.workspaces()?;
        Ok(rows.into_iter().map(workspace).collect::<Vec<_>>().into())
    }

    fn add_workspace(&self, folder: &Path) -> Result<Workspace> {
        let what = format!("The folder {}", folder.display());
        // A link and the folder it leads to are one workspace.
        let cwd =
            fs::canonicalize(folder).map_err(|error| cannot_read(&what, error))?;
        if !cwd.is_dir() {
            return Err(BackendError::refused(format!(
                "{} is not a folder",
                folder.display()
            )));
        }
        let row = self.store.add_workspace(&folder_name(&cwd), &cwd)?;
        self.events.send(&BackendEvent::WorkspacesChanged);
        Ok(workspace(row))
    }

    fn rename_workspace(&self, id: &WorkspaceId, name: &str) -> Result<()> {
        let name = checked_name(name, "A workspace")?;
        self.store.rename_workspace(id, name)?;
        self.events.send(&BackendEvent::WorkspacesChanged);
        Ok(())
    }

    fn remove_workspace(&self, id: &WorkspaceId) -> Result<()> {
        let rows = self.store.workspaces()?;
        self.store.remove_workspace(id)?;
        if let Some(workflows) = &self.workflows {
            workflows.stop_all(id);
        }
        if let Some(removed) = rows.into_iter().find(|row| row.id == *id) {
            self.close_root(&removed.cwd);
        }
        if let Some(threads) = &self.threads {
            threads.forget(id);
        }
        self.events.send(&BackendEvent::WorkspacesChanged);
        Ok(())
    }

    fn move_workspace(&self, id: &WorkspaceId, to: usize) -> Result<()> {
        self.store.move_workspace(id, to)?;
        self.events.send(&BackendEvent::WorkspacesChanged);
        Ok(())
    }

    fn ui_state(&self, key: &str) -> Result<Option<Value>> {
        self.store.ui_state(key)
    }

    fn set_ui_state(&self, key: &str, value: &Value) -> Result<()> {
        self.store.set_ui_state(key, value)
    }

    fn configuration(&self) -> Arc<Configuration> {
        let configured = self.configured.as_ref();
        configured.map_or_default(|it| it.now())
    }

    fn set_setting(&self, key: &str, value: Option<&Value>) -> Result<()> {
        match &self.configured {
            Some(configured) => configured.set(key, value),
            None => Err(BackendError::not_offered("change a setting")),
        }
    }

    fn configuration_file(&self, file: ConfigurationFile) -> Result<PathBuf> {
        match &self.configured {
            Some(configured) => configured.file(file),
            None => Err(BackendError::not_offered("file of settings")),
        }
    }

    fn files(&self, cwd: &Path, folder: &str) -> Result<Listing<FileEntry>> {
        let path = joined(cwd, folder);
        let request = ProxyRequest::ReadDir {
            path: PathRequest::Path(path.clone()),
        };
        let what = format!("The folder {}", path.display());
        let items = match self.ask(cwd, |proxy| proxy.request(request))? {
            Ok(ProxyResponse::ReadDirResponse { items, .. }) => items,
            Ok(_) => return Err(no_answer(&what, NoAnswer::Unexpected)),
            Err(NoAnswer::Refused(_)) if !path.exists() => {
                return Err(BackendError::not_found(what));
            }
            Err(error) => return Err(no_answer(&what, error)),
        };

        let mut listing = Listing::default();
        let left_out = LeftOut::new(cwd, &self.left_out());
        for item in items {
            if left_out.has(&item.path, item.is_dir) {
                continue;
            }
            match entry(folder, &item.path, item.is_dir) {
                Ok(entry) => listing.items.push(entry),
                Err(error) => listing.problems.push(error),
            }
        }
        Ok(listing)
    }

    fn open_document(&self, cwd: &Path, path: &str) -> Result<OpenedDocument> {
        let file = cwd.join(path);
        let metadata = fs::metadata(&file)
            .map_err(|error| cannot_read(&format!("The file {path}"), error))?;
        // A device or a pipe has no end.
        if !metadata.is_file() {
            return Err(BackendError::refused(format!("{path} is not a file")));
        }
        if let Some(reason) = documents::too_big(metadata.len()) {
            return Err(BackendError::refused(format!(
                "{path} is too big to open, {reason}"
            )));
        }

        match self.ask(cwd, |proxy| proxy.open_document(file))? {
            Ok(opened) => Ok(opened),
            Err(NoAnswer::Refused(error)) if error.code == RpcError::NOT_TEXT => {
                Err(BackendError::refused(format!("{path} is not a text file")))
            }
            Err(error) => Err(no_answer(&format!("The file {path}"), error)),
        }
    }

    fn reopen_document(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>> {
        let file = cwd.join(path);
        let copy =
            self.ask(cwd, |proxy| proxy.reopen_document(file, text, origin))?;
        copy.map_err(|error| no_answer(&format!("The file {path}"), error))
    }

    fn document_text(&self, cwd: &Path, path: &str) -> Result<DocumentText> {
        let what = format!("The document {path}");
        let file = cwd.join(path);
        match self.ask(cwd, |proxy| proxy.document_text(&file))? {
            Ok(Some(text)) => Ok(text),
            Ok(None) => Err(BackendError::not_found(what)),
            Err(error) => Err(no_answer(&what, error)),
        }
    }

    fn grammars(&self, language: &'static Language) -> Result<Vec<Grammar>> {
        colours::load(self.grammars.as_ref(), language)
    }

    fn git_status(&self, cwd: &Path) -> Result<GitStatus> {
        // It starts for a folder without a repository too, one can come to be there.
        self.proxy(cwd)?;
        if !git::is_in_repository(cwd)? {
            return Ok(GitStatus::default());
        }
        match self.ask(cwd, Handle::git)? {
            Ok(known) => Ok(git::status(cwd, &known)),
            Err(error) => Err(BackendError::failed(
                format!("The changes in {} are not known", cwd.display()),
                error,
            )),
        }
    }

    fn profiles(&self) -> Result<Listing<Profile>> {
        Ok(vec![self.threads("profiles")?.profile()].into())
    }

    fn projects(&self, workspace: &WorkspaceId) -> Result<Listing<Project>> {
        let main = self.main_folder(workspace)?;
        let rows = self.store.projects(&main)?.into_iter();
        let projects = rows.map(|row| projects::project(row, workspace));
        Ok(projects.collect::<Vec<_>>().into())
    }

    fn create_project(&self, new: &NewProject) -> Result<Project> {
        let name = checked_name(&new.name, "A project")?;
        let main = self.main_folder(&new.workspace)?;
        let description = new.description.trim();
        let row = self.store.add_project(&main, name, description)?;
        Ok(projects::project(row, &new.workspace))
    }

    fn rename_project(&self, id: &ProjectId, name: &str) -> Result<()> {
        let name = checked_name(name, "A project")?;
        self.store.rename_project(id, name)
    }

    fn describe_project(&self, id: &ProjectId, description: &str) -> Result<()> {
        self.store.describe_project(id, description.trim())
    }

    fn set_project_archived(&self, id: &ProjectId, is_archived: bool) -> Result<()> {
        self.store.set_project_archived(id, is_archived)
    }

    fn worktrees(&self, workspace: &WorkspaceId) -> Result<Listing<Worktree>> {
        Ok(self.worktrees_of(workspace)?.into())
    }

    fn add_worktree(&self, new: &NewWorktree) -> Result<Worktree> {
        self.make_worktree(new)
    }

    fn assign_worktree(
        &self,
        id: &WorktreeId,
        project: Option<&ProjectId>,
    ) -> Result<()> {
        self.put_worktree(id, project)
    }

    fn worktree_loss(&self, id: &WorktreeId) -> Result<WorktreeLoss> {
        self.loss_of_worktree(id)
    }

    fn remove_worktree(
        &self,
        id: &WorktreeId,
        agreed: &WorktreeLoss,
        with_branch: bool,
    ) -> Result<()> {
        self.delete_worktree(id, agreed, with_branch)
    }

    fn watch_folders(&self, folders: &[PathBuf]) {
        self.proxies.show(folders);
    }

    fn threads(
        &self,
        workspace: &WorkspaceId,
        _: &ProfileId,
    ) -> Result<Listing<Thread>> {
        let cwd = self.main_folder(workspace)?;
        self.threads("threads")?.list(workspace, &cwd)
    }

    fn thread(&self, id: &ThreadId) -> Result<ThreadDetail> {
        self.threads("thread")?.detail(id)
    }

    fn create_thread(&self, new: &NewThread) -> Result<Thread> {
        let cwd = self.main_folder(&new.workspace)?;
        Ok(self.threads("create thread")?.create(&new.workspace, &cwd))
    }

    fn worktree_thread(&self, id: &WorktreeId, _: &ProfileId) -> Result<Thread> {
        self.thread_of_worktree(id)
    }

    fn rename_thread(&self, id: &ThreadId, title: &str) -> Result<()> {
        self.threads("rename thread")?.rename(id, title)
    }

    fn set_thread_archived(&self, id: &ThreadId, is_archived: bool) -> Result<()> {
        self.threads("archive thread")?
            .set_archived(id, is_archived)
    }

    fn assign_thread(
        &self,
        id: &ThreadId,
        project: Option<&ProjectId>,
    ) -> Result<()> {
        let threads = self.threads("move thread")?;
        if let Some(project) = project {
            let main = self.store.project(project)?.main;
            if self.main_folder(&threads.workspace_of(id)?)? != main {
                return Err(BackendError::refused(
                    "The project is in another workspace than the thread",
                ));
            }
        }
        threads.assign(id, project)
    }

    fn watch_thread(&self, id: Option<&ThreadId>) {
        if let Some(threads) = &self.threads {
            threads.watch(id);
        }
    }

    fn start_thread(&self, id: &ThreadId) -> Result<()> {
        self.threads("start thread")?.start(id)
    }

    fn set_draft(&self, id: &ThreadId, text: &str) -> Result<()> {
        self.threads("keep a draft")?.set_draft(id, text)
    }

    fn busy_threads(&self) -> Vec<(WorkspaceId, Thread)> {
        self.threads.as_ref().map_or_default(Threads::busy)
    }

    fn send_message(&self, id: &ThreadId, text: &str) -> Result<()> {
        self.threads("send message")?.send(id, text)
    }

    fn stop_thread(&self, id: &ThreadId) -> Result<()> {
        self.threads("stop thread")?.stop(id)
    }

    fn answer_request(
        &self,
        id: &ThreadId,
        request: &str,
        decision: &Decision,
    ) -> Result<()> {
        self.threads("answer Claude")?.answer(id, request, decision)
    }

    fn set_chat_option(&self, id: &ThreadId, option: &ChatOption) -> Result<()> {
        self.threads("change options of a thread")?
            .set_option(id, option)
    }

    fn take_queued(&self, id: &ThreadId, message: u64) -> Result<String> {
        self.threads("take a queued message")?
            .take_queued(id, message)
    }

    fn raise_queued(&self, id: &ThreadId, message: u64) -> Result<()> {
        self.threads("move a queued message")?
            .raise_queued(id, message)
    }

    fn send_queued(&self, id: &ThreadId, message: u64) -> Result<()> {
        self.threads("send a queued message")?
            .send_queued(id, message)
    }

    fn pages(&self, scope: &PageScope, folder: &str) -> Result<Listing<Page>> {
        self.pages("pages")?.folder(scope, folder)
    }

    fn search_pages(&self, scope: &PageScope, query: &str) -> Result<Listing<Page>> {
        self.pages("search pages")?.search(scope, query)
    }

    fn page(&self, scope: &PageScope, id: &str) -> Result<PageContent> {
        self.pages("page")?.follow(scope, id)
    }

    fn workflows(&self, workspace: &WorkspaceId) -> Result<Listing<Arc<Workflow>>> {
        self.workflows("workflows")?.list(workspace)
    }

    fn bricks(&self) -> Result<Vec<BrickInfo>> {
        Ok(self.workflows("bricks of workflows")?.bricks())
    }

    fn schemas(&self) -> Result<Vec<SchemaInfo>> {
        self.workflows("schemas of workflows")?.schemas()
    }

    fn workflow_joints(&self, definition: &Value) -> Result<Vec<Joint>> {
        Ok(self.workflows("joints of a workflow")?.joints(definition))
    }

    fn busy_runs(&self) -> Vec<BusyRun> {
        let workflows = self.workflows.as_ref();
        workflows.map_or_default(Workflows::busy)
    }

    fn workflow_definition(&self, id: &WorkflowId) -> Result<Value> {
        self.workflows("definition of a workflow")?.definition(id)
    }

    fn check_workflow(
        &self,
        workspace: &WorkspaceId,
        project: Option<&ProjectId>,
        definition: &Value,
    ) -> Result<Vec<WorkflowProblem>> {
        self.workflows("check a workflow")?
            .check(workspace, project, definition)
    }

    fn save_workflow(
        &self,
        workspace: &WorkspaceId,
        project: Option<&ProjectId>,
        workflow: Option<&WorkflowId>,
        definition: &Value,
    ) -> Result<WorkflowId> {
        self.workflows("save a workflow")?
            .save(workspace, project, workflow, definition)
    }

    fn remove_workflow(&self, id: &WorkflowId) -> Result<()> {
        self.workflows("remove a workflow")?.remove(id)
    }

    fn try_step(
        &self,
        workspace: &WorkspaceId,
        project: Option<&ProjectId>,
        step: &Value,
        input: Option<&Value>,
    ) -> Result<Trial> {
        let workflows = self.workflows("try a step")?;
        let cwd = self.main_folder(workspace)?;
        // A variable of a header is in it.
        self.environment.wait();
        workflows.try_step(workspace, project, &cwd, step, input)
    }

    fn runs(&self, workspace: &WorkspaceId) -> Result<Listing<Run>> {
        self.workflows("runs")?.runs(workspace)
    }

    fn run(&self, id: &RunId) -> Result<Run> {
        self.workflows("run")?.run(id)
    }

    fn start_run(&self, new: &NewRun) -> Result<RunId> {
        let workflows = self.workflows("start run")?;
        let workspace = workflows.workspace_of(&new.workflow)?;
        let cwd =
            self.folder_of_run(&workspace, &new.project, new.worktree.as_ref())?;
        self.environment.wait();
        workflows.start(new, cwd)
    }

    fn stop_run(&self, id: &RunId) -> Result<()> {
        self.workflows("stop run")?.stop(id)
    }

    fn archive_run(&self, id: &RunId) -> Result<()> {
        self.workflows("archive run")?.archive(id)
    }

    fn file_paths(&self, cwd: &Path) -> Result<Listing<String>> {
        search::file_paths(self, cwd)
    }

    fn search_text(
        &self,
        cwd: &Path,
        query: &SearchQuery,
        search: SearchId,
    ) -> Result<()> {
        search::start(self, cwd, query, search)
    }

    fn stop_search(&self, cwd: &Path, search: SearchId) {
        if let Some(proxy) = self.proxies.lock().get(cwd) {
            let search = search.number();
            proxy.line().tell(ProxyNotification::StopSearch { search });
        }
    }

    fn diff_of_edit(
        &self,
        cwd: &Path,
        path: &str,
        edit: &FileEdit,
    ) -> Result<Patch> {
        edits::patch(cwd, path, edit)
    }

    fn diff(&self, cwd: &Path, path: Option<&str>) -> Result<Patch> {
        let request = ProxyRequest::GitPatch {
            path: path.map(|path| cwd.join(path)),
        };
        let what = format!("The diff of {}", path.unwrap_or("all changes"));
        match self.ask(cwd, |proxy| proxy.request(request))? {
            Ok(ProxyResponse::GitPatchResponse { patch }) => {
                Ok(git::patch(cwd, patch))
            }
            Ok(_) => Err(no_answer(&what, NoAnswer::Unexpected)),
            Err(error) => Err(no_answer(&what, error)),
        }
    }

    fn set_staged(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<()> {
        let paths = paths_in(cwd, paths);
        let request = ProxyRequest::GitStage { paths, is_staged };
        self.change_git(cwd, request, "The changes were not staged")
    }

    fn commit(&self, cwd: &Path, message: &str) -> Result<()> {
        let message = checked_name(message, "A commit")?.to_string();
        let request = ProxyRequest::GitCommit { message };
        self.change_git(cwd, request, "The commit was not made")
    }

    fn throw_away(&self, cwd: &Path, paths: &[String]) -> Result<()> {
        let paths = paths_in(cwd, paths);
        let request = ProxyRequest::GitThrowAway { paths };
        self.change_git(cwd, request, "The changes were not thrown away")
    }

    fn tasks(&self, cwd: &Path) -> Result<Listing<TaskInfo>> {
        let shell = self.shell("tasks")?;
        // Its `PATH` is that by which the program is found.
        self.environment.wait();
        shell.tasks(cwd)
    }

    fn lines(
        &self,
        cwd: &Path,
        path: &str,
        numbers: &[usize],
    ) -> Result<Vec<String>> {
        lines::read(&cwd.join(path), numbers)
            .map_err(|error| cannot_read(&format!("The file {path}"), error))
    }

    fn restart_servers(&self, cwd: &Path) -> Result<()> {
        let running = self.proxies.lock().get(cwd).cloned();
        if let Some(proxy) = running {
            proxy.line().tell(ProxyNotification::RestartServers {});
        }
        Ok(())
    }

    fn end(&self) {
        if let Some(workflows) = &self.workflows {
            workflows.end();
        }
        self.proxies.lock().clear();
        if !proxy::wait_for_servers(TO_END) {
            tracing::warn!("a language server has not ended with the application");
        }
    }

    fn open_terminal(&self, terminal: &NewTerminal) -> Result<OpenedTerminal> {
        let shell = self.shell("open terminal")?;
        let chosen = self.configuration();
        let task = terminal.task.as_deref();
        // A login shell makes its own.
        if task.is_some() {
            self.environment.wait();
        }
        let opened = self.ask(&terminal.cwd, |proxy| {
            let line = proxy.line();
            if line.has_ended() {
                Err(NoAnswer::Ended)
            } else {
                Ok(terminals::open(
                    proxy.a_use(),
                    line,
                    proxy.terminals(),
                    shell.profile(terminal, &chosen.settings.terminal),
                    task,
                    terminal.size,
                ))
            }
        })?;
        opened.map_err(|error| {
            BackendError::failed("The terminal cannot be opened", error)
        })
    }

    fn answer_edit(
        &self,
        cwd: &Path,
        id: u64,
        failure: Option<String>,
    ) -> Result<()> {
        let running = self.proxies.lock().get(cwd).cloned();
        // The server that waits for it ends with its proxy.
        if let Some(proxy) = running {
            let answer = ProxyNotification::EditApplied { id, failure };
            proxy.line().tell(answer);
        }
        Ok(())
    }
}

/// The error for the user, with that of the proxy as its cause.
fn no_answer(what: &str, error: NoAnswer) -> BackendError {
    BackendError::failed(format!("{what} cannot be read"), error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(folder: &Path) -> Store {
        Store::open(&folder.join("aigent.db")).unwrap()
    }

    #[test]
    fn a_path_in_the_folder_of_the_user_is_short() {
        let home = Path::new("/Users/me");
        for (path, short) in [
            ("/Users/me/code/app", "~/code/app"),
            ("/Users/me", "~"),
            ("/Users/meg/app", "/Users/meg/app"),
        ] {
            assert_eq!(short_path(Path::new(path), Some(home)), short);
        }
        assert_eq!(short_path(home, None), "/Users/me");
    }

    /// Whether the threads of the proxy end, which they do only when nobody holds it.
    fn ends(handle: Arc<Handle>) -> bool {
        let ended = handle.ended();
        drop(handle);
        ended.recv_timeout(Duration::from_secs(20)).unwrap_err()
            == crossbeam_channel::RecvTimeoutError::Disconnected
    }

    #[test]
    fn a_proxy_runs_from_the_first_use_of_its_folder_until_it_is_closed() {
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(&folder.path().join("home")).unwrap();
        let [a, b] = ["a", "b"].map(|name| folder.path().join(name));
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let backend = LocalBackend::new(store(folder.path()));
        let running = || {
            let mut folders: Vec<_> =
                backend.proxies.lock().keys().cloned().collect();
            folders.sort();
            folders
        };

        let added = backend.add_workspace(&a).unwrap();
        // The folder of a test is behind a link, the workspace has the real path.
        let a = added.cwd.clone();
        backend.files(&folder.path().join("gone"), "").unwrap_err();
        assert!(running().is_empty(), "nothing was used yet");
        backend.files(&a, "").unwrap();
        backend.git_status(&a).unwrap();
        assert_eq!(running(), std::slice::from_ref(&a));
        backend.open_document(&b, "none.txt").err().unwrap();
        assert_eq!(running(), std::slice::from_ref(&a), "no file, no proxy");
        backend.files(&b, "").unwrap();
        assert_eq!(running(), [a.clone(), b.clone()]);

        let (of_a, of_b) = (backend.proxy(&a).unwrap(), backend.proxy(&b).unwrap());
        backend.remove_workspace(&added.id).unwrap();
        assert_eq!(running(), [b]);
        assert!(ends(of_a));
        drop(backend);
        assert!(ends(of_b));
    }

    #[test]
    fn after_a_proxy_has_ended_one_call_fails_and_the_next_starts_another() {
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(&folder.path().join("home")).unwrap();
        let cwd = folder.path().join("a");
        fs::create_dir(&cwd).unwrap();
        let backend = LocalBackend::new(store(folder.path()));
        backend.files(&cwd, "").unwrap();
        // As if it had panicked: its threads end and the backend was not told.
        backend.proxy(&cwd).unwrap().shut_down();

        let error = backend.files(&cwd, "").unwrap_err();
        assert_eq!(error.kind, domain::ErrorKind::Failed);
        assert_eq!(error.causes(), ["the proxy of the folder has ended"]);
        backend.files(&cwd, "").unwrap();
    }
}

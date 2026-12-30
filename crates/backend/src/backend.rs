//! The backend of the window over real data. For now it has the workspaces and the state of the
//! window, projects, both in `store`, worktrees by git, workflows, by `workflow`, files, search, open documents, git and terminals, by the proxy of each folder,
//! pages, and threads, by Claude Code. The rest comes by the phases of `docs/plan.md`, until then it is not offered.
//!
//! The calls wait for the answer of the proxy, of Claude and for the disk, so they belong to a background thread, as those of
//! every [`Backend`] do.

mod colours;
mod documents;
mod language_server;
mod notifications;
mod servers;

use paths::Directory;
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use thread::{ClaudeSettings, LocalConversations};
use workflow::LocalEngine;

use db::Database;
use domain::{
    Backend, BackendError, BackendEvent, DocumentCopy, DocumentOrigin, DocumentText,
    EventSender, Feature, OpenedDocument, Result, Workspace,
};
use futures::channel::mpsc::UnboundedReceiver;
use grammars::Grammars;
use language::{Grammar, Language};
use page::LocalPages;
use process::Environment;
use record::Records;
use rpc::{RpcError, proxy::ProxyNotification};
use workspace::LocalStore;

use root::{Error as NoAnswer, Root, Roots};

use crate::notifications::Reader;

/// How long the end of the application waits for the language servers. One that does not listen is
/// killed a bit sooner.
const TO_END: Duration = Duration::from_secs(4);

pub struct LocalBackend {
    database: Database,
    records: Records,
    workspaces: LocalStore,
    projects: project::LocalStore,
    worktrees: worktree::LocalStore,
    /// The proxy of each folder that is used, a main folder or a worktree.
    roots: Roots,
    events: EventSender,
    /// `None` offers no threads.
    conversations: Option<Arc<LocalConversations>>,
    /// Without it only the languages that are compiled in the kit have colours.
    grammars: Option<Grammars>,
    /// `None` offers no workflows.
    workflows: Option<Arc<LocalEngine>>,
    /// `None` offers no pages.
    pages: Option<Arc<LocalPages>>,
    /// `None` starts the Claude that is found.
    settings: Option<Arc<dyn settings::Files>>,
    /// For all programs that work here: git with its hooks and Claude Code.
    environment: Environment,
}

impl LocalBackend {
    /// Starts nothing yet, the proxy of a folder starts with the first call for it. It has no threads:
    /// they are those of the person, so only [`Self::with_claude`] adds them.
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self::in_environment(database, Environment::inherited())
    }

    /// With the environment for the programs of the user, such as the hooks of git and Claude Code.
    #[must_use]
    pub fn in_environment(database: Database, environment: Environment) -> Self {
        Self::build(database, root::IDLE, environment)
    }

    /// Ends the proxy of a folder this long after nobody has needed it.
    #[must_use]
    pub fn with_idle_folders(database: Database, idle: Duration) -> Self {
        Self::build(database, idle, Environment::inherited())
    }

    fn build(database: Database, idle: Duration, environment: Environment) -> Self {
        let workspaces = LocalStore::new(database.clone());
        let projects = project::LocalStore::new(database.clone());
        let records = Records::new(database.clone());
        let roots = Roots::new(idle, environment.clone());
        let worktrees = worktree::LocalStore::new(
            database.clone(),
            projects.clone(),
            workspaces.clone(),
            roots.clone(),
            environment.clone(),
        );
        let backend = Self {
            database,
            records,
            workspaces,
            projects,
            worktrees,
            roots,
            events: EventSender::default(),
            conversations: None,
            grammars: None,
            workflows: None,
            pages: None,
            settings: None,
            environment,
        };
        backend.listen();
        backend
    }

    /// Hears what each proxy says by itself.
    fn listen(&self) {
        let events = self.events.clone();
        self.roots.listen(move |cwd, line| {
            Reader::new(cwd.to_path_buf(), events.clone(), line.clone())
        });
    }

    /// Looks into the settings of the user for the program of Claude. It comes before [`Self::with_claude`].
    #[must_use]
    pub fn with_settings(self, settings: Arc<dyn settings::Files>) -> Self {
        Self {
            settings: Some(settings),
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

    /// The list of workspaces that it knows of.
    #[must_use]
    pub fn workspaces(&self) -> &LocalStore {
        &self.workspaces
    }

    /// The projects that it knows of.
    #[must_use]
    pub fn projects(&self) -> &project::LocalStore {
        &self.projects
    }

    /// The records that pages and workflows read, with the schemas that both follow.
    #[must_use]
    pub fn records(&self) -> &Records {
        &self.records
    }

    /// The pages of [`Self::with_pages`].
    #[must_use]
    pub fn pages(&self) -> Option<Arc<LocalPages>> {
        self.pages.clone()
    }

    /// The worktrees that it knows of.
    #[must_use]
    pub fn worktrees(&self) -> &worktree::LocalStore {
        &self.worktrees
    }

    /// The proxies of the folders, for who works over them too.
    #[must_use]
    pub fn roots(&self) -> &Roots {
        &self.roots
    }

    /// Offers the pages too, before [`Self::with_claude`], which can read them. When there are none, those that Aigent brings are written to the folder, once.
    ///
    /// # Errors
    ///
    /// Fails when the thread of the pages does not start.
    pub fn with_pages(
        mut self,
        folders: page::Folders,
    ) -> std::result::Result<Self, page::Error> {
        let pages = LocalPages::start(&self.database, &self.records, folders)?;
        self.pages = Some(pages);
        Ok(self)
    }

    /// Offers the threads of Claude Code too. It starts with the first use, and ends with the backend.
    ///
    /// # Errors
    ///
    /// Fails when the thread that looks after idle sessions does not start.
    pub fn with_claude(
        mut self,
        settings: ClaudeSettings,
    ) -> std::result::Result<Self, thread::Error> {
        let conversations = LocalConversations::open(thread::Setup {
            settings,
            chosen: self.settings.clone(),
            environment: self.environment.clone(),
            database: self.database.clone(),
            worktrees: self.worktrees.clone(),
            pages: self.pages.clone(),
        })?;
        self.conversations = Some(Arc::new(conversations));
        Ok(self)
    }

    /// The conversations of [`Self::with_claude`].
    #[must_use]
    pub fn conversations(&self) -> Option<Arc<LocalConversations>> {
        self.conversations.clone()
    }

    /// Offers workflows too, over the schemas, the pages and the runs in the home folder. Their agents
    /// are the Claude of [`Self::with_claude`], which comes before this. Runs that did not end with an
    /// earlier Aigent are told so.
    ///
    /// # Errors
    ///
    /// Fails when the home folder cannot be used or the runs cannot be read.
    pub fn with_workflows(mut self) -> Result<Self> {
        let folder = |made: io::Result<PathBuf>| {
            made.map_err(|error| {
                BackendError::failed("The folder of workflows cannot be used", error)
            })
        };
        let claude: workflow::ClaudeSource =
            match self.conversations.as_ref().map(|it| it.claude()) {
                Some(claude) => Arc::new(move || {
                    claude().map_err(|error| {
                        let parts = [error.to_string()].into_iter();
                        parts
                            .chain(loadable::causes(&error))
                            .collect::<Vec<_>>()
                            .join(": ")
                    })
                }),
                None => Arc::new(|| Err("There is no Claude".to_string())),
            };
        let environment = self.environment.clone();
        let engine = LocalEngine::open(workflow::Setup {
            database: self.database.clone(),
            records: self.records.clone(),
            worktrees: self.worktrees.clone(),
            folders: workflow::Folders {
                schemas: folder(Directory::schema_directory())?,
                pages: folder(Directory::pages_directory())?,
                runs: folder(Directory::runs_directory())?,
            },
            claude,
            variables: Box::new(move |name| environment.text(name)),
        })
        .map_err(|error| {
            BackendError::failed("The workflows cannot be used", error)
        })?;
        let engine = Arc::new(engine);
        let tenant: Weak<LocalEngine> = Arc::downgrade(&engine);
        self.worktrees.let_to(tenant);
        self.workflows = Some(engine);
        Ok(self)
    }

    /// The engine of [`Self::with_workflows`].
    #[must_use]
    pub fn workflows(&self) -> Option<Arc<LocalEngine>> {
        self.workflows.clone()
    }

    /// Ends the proxy of a folder that is no longer used, such as that of a removed workspace.
    /// Another call for the folder would start a new one.
    pub fn close_root(&self, cwd: &Path) {
        self.roots.close(cwd);
    }

    /// Calls the proxy of the folder. That there is none is an error of its own.
    fn ask<T>(
        &self,
        cwd: &Path,
        call: impl FnOnce(&Root) -> std::result::Result<T, NoAnswer>,
    ) -> Result<std::result::Result<T, NoAnswer>> {
        match self.roots.ask(cwd, call) {
            Err(error @ (NoAnswer::Folder { .. } | NoAnswer::NotStarted { .. })) => {
                Err(not_opened(error))
            }
            answer => Ok(answer),
        }
    }
}

/// Why a folder has no proxy.
fn not_opened(error: NoAnswer) -> BackendError {
    match error {
        NoAnswer::Folder { cwd, source } => {
            let what = format!("The folder {}", cwd.display());
            match source.kind() {
                io::ErrorKind::NotFound => BackendError::not_found(what),
                _ => BackendError::failed(format!("{what} cannot be read"), source),
            }
        }
        NoAnswer::NotStarted { cwd, source } => {
            let what = format!("The folder {} cannot be opened", cwd.display());
            BackendError::failed(what, source)
        }
        error => BackendError::failed("The folder cannot be opened", error),
    }
}

/// A read of the disk that failed.
fn cannot_read(what: &str, error: io::Error) -> BackendError {
    match error.kind() {
        io::ErrorKind::NotFound => BackendError::not_found(what),
        _ => BackendError::failed(format!("{what} cannot be read"), error),
    }
}

impl Backend for LocalBackend {
    fn name(&self) -> &'static str {
        "local"
    }

    fn offers(&self, feature: Feature) -> bool {
        match feature {
            Feature::Files | Feature::LanguageServers => true,
        }
    }

    fn events(&self) -> UnboundedReceiver<BackendEvent> {
        self.events.subscribe()
    }

    fn forget_workspace(&self, workspace: &Workspace) {
        self.close_root(&workspace.cwd);
    }

    fn ui_state(&self, key: &str) -> Result<Option<Value>> {
        self.database.state(key).map_err(|error| {
            let what = format!("The state of the window {key} could not be read");
            BackendError::failed(what, error)
        })
    }

    fn set_ui_state(&self, key: &str, value: &Value) -> Result<()> {
        let database = &self.database;
        database.set_state(key, value).map_err(|error| {
            let what = format!("The state of the window {key} could not be saved");
            BackendError::failed(what, error)
        })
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

        match self.ask(cwd, |proxy| documents::open(proxy, file))? {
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
            self.ask(cwd, |proxy| documents::reopen(proxy, file, text, origin))?;
        copy.map_err(|error| no_answer(&format!("The file {path}"), error))
    }

    fn document_text(&self, cwd: &Path, path: &str) -> Result<DocumentText> {
        let what = format!("The document {path}");
        let file = cwd.join(path);
        match self.ask(cwd, |proxy| documents::text(proxy, &file))? {
            Ok(Some(text)) => Ok(text),
            Ok(None) => Err(BackendError::not_found(what)),
            Err(error) => Err(no_answer(&what, error)),
        }
    }

    fn grammars(&self, language: &'static Language) -> Result<Vec<Grammar>> {
        colours::load(self.grammars.as_ref(), language)
    }

    fn watch_folders(&self, folders: &[PathBuf]) {
        self.roots.show(folders);
    }

    fn restart_servers(&self, cwd: &Path) -> Result<()> {
        let running = self.roots.running(cwd);
        if let Some(proxy) = running {
            proxy.line().tell(ProxyNotification::RestartServers {});
        }
        Ok(())
    }

    fn end(&self) {
        self.roots.end(TO_END);
    }

    fn answer_edit(
        &self,
        cwd: &Path,
        id: u64,
        failure: Option<String>,
    ) -> Result<()> {
        let running = self.roots.running(cwd);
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

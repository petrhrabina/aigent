//! The backend of the window over real data. For now it has the workspaces and the state of the
//! window, projects, both in `store`, worktrees by git, workflows, by `workflow`, files, search, open documents, git and terminals, by the proxy of each folder,
//! pages, and threads, by Claude Code. The rest comes by the phases of `docs/plan.md`, until then it is not offered.
//!
//! The calls wait for the answer of the proxy, of Claude and for the disk, so they belong to a background thread, as those of
//! every [`Backend`] do.

use paths::Directory;
use serde_json::Value;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;
use thread::{ClaudeSettings, LocalConversations};
use workflow::LocalEngine;

use db::Database;
use domain::{Backend, BackendError, Result, Workspace};
use page::LocalPages;
use process::Environment;
use record::Records;
use workspace::LocalStore;

use root::Roots;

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
    /// `None` offers no threads.
    conversations: Option<Arc<LocalConversations>>,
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
        Self {
            database,
            records,
            workspaces,
            projects,
            worktrees,
            roots,
            conversations: None,
            workflows: None,
            pages: None,
            settings: None,
            environment,
        }
    }

    /// Looks into the settings of the user for the program of Claude. It comes before [`Self::with_claude`].
    #[must_use]
    pub fn with_settings(self, settings: Arc<dyn settings::Files>) -> Self {
        Self {
            settings: Some(settings),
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
}

impl Backend for LocalBackend {
    fn name(&self) -> &'static str {
        "local"
    }

    fn forget_workspace(&self, workspace: &Workspace) {
        self.roots.close(&workspace.cwd);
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

    fn watch_folders(&self, folders: &[PathBuf]) {
        self.roots.show(folders);
    }

    fn end(&self) {
        self.roots.end(TO_END);
    }
}

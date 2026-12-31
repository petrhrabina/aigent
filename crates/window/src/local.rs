//! The real parts of the window put together.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use buffer::OpenFiles;
use db::Database;
use document::LocalCopies;
use explorer::LocalFiles;
use fs::Watches;
use git::LocalRepositories;
use grammars::Grammars;
use lsp::{LocalHost, ServedFolders};
use page::LocalPages;
use paths::Directory;
use plugin::LocalPlugins;
use process::Environment;
use record::Records;
use search::LocalSearcher;
use taskfile::LocalTasks;
use terminal::{LocalShells, Programs};
use thread::{ClaudeSettings, LocalConversations};
use workflow::LocalEngine;

use crate::store::Serving;
use crate::{Error, LocalStore, Parts};

/// The real parts of the window, which stand on one database and one set of served folders.
pub struct LocalParts {
    database: Database,
    records: Records,
    workspaces: workspace::LocalStore,
    projects: project::LocalStore,
    worktrees: worktree::LocalStore,
    /// The watches of files, one of a folder for all parts.
    watches: Watches,
    repositories: Arc<LocalRepositories>,
    /// The language servers of each folder that is used, a main folder or a worktree.
    folders: ServedFolders,
    /// The plugins that start them, one set for all folders.
    plugins: LocalPlugins,
    /// Held here too, as the worktrees tell it only as long as somebody holds it.
    serving: Arc<Serving>,
    /// The texts of the open files.
    open_files: OpenFiles,
    /// `None` offers no threads.
    conversations: Option<Arc<LocalConversations>>,
    /// `None` offers no workflows.
    workflows: Option<Arc<LocalEngine>>,
    /// `None` offers no pages.
    pages: Option<Arc<LocalPages>>,
    /// `None` starts the Claude that is found.
    settings: Option<Arc<dyn settings::Files>>,
    shells: Option<Programs>,
    tasks: Option<Arc<LocalTasks>>,
    /// Without it only the languages that are compiled in the kit have colours.
    grammars: Option<Arc<Grammars>>,
    /// For all programs that work here: git with its hooks and Claude Code.
    environment: Environment,
}

impl LocalParts {
    /// Starts nothing yet, the language servers of a folder start with its first open document. It has
    /// no threads: they are those of the person, so only [`Self::with_claude`] adds them.
    ///
    /// # Panics
    ///
    /// Panics when the system does not let files be watched.
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self::in_environment(database, Environment::inherited())
    }

    /// With the environment for the programs of the user, such as the hooks of git and Claude Code.
    ///
    /// # Panics
    ///
    /// Panics when the system does not let files be watched.
    #[must_use]
    pub fn in_environment(database: Database, environment: Environment) -> Self {
        Self::build(database, lsp::IDLE, environment)
    }

    /// Ends the language servers of a folder this long after nobody has needed them.
    ///
    /// # Panics
    ///
    /// Panics when the system does not let files be watched.
    #[must_use]
    pub fn with_idle_folders(database: Database, idle: Duration) -> Self {
        Self::build(database, idle, Environment::inherited())
    }

    fn build(database: Database, idle: Duration, environment: Environment) -> Self {
        let workspaces = workspace::LocalStore::new(database.clone());
        let projects = project::LocalStore::new(database.clone());
        let records = Records::new(database.clone());
        let open_files = OpenFiles::default();
        let plugins = LocalPlugins::default();
        let folders =
            ServedFolders::new(idle, environment.clone(), Arc::new(plugins.clone()));
        let watches = Watches::new()
            .expect("the system lets the files of a folder be watched");
        let worktrees = worktree::LocalStore::new(
            database.clone(),
            projects.clone(),
            workspaces.clone(),
            watches.clone(),
            environment.clone(),
        );
        let repositories = Arc::new(LocalRepositories::new(
            watches.clone(),
            open_files.clone(),
            environment.clone(),
        ));
        let serving = Arc::new(Serving {
            folders: folders.clone(),
            repositories: repositories.clone(),
        });
        let tenant: Weak<Serving> = Arc::downgrade(&serving);
        worktrees.let_to(tenant);
        Self {
            database,
            records,
            workspaces,
            projects,
            worktrees,
            watches,
            repositories,
            folders,
            plugins,
            serving,
            open_files,
            conversations: None,
            workflows: None,
            pages: None,
            settings: None,
            shells: None,
            tasks: None,
            grammars: None,
            environment,
        }
    }

    /// With the settings of the user, also for the program of Claude and the folder of plugins. It comes before [`Self::with_claude`].
    #[must_use]
    pub fn with_settings(self, settings: Arc<dyn settings::Files>) -> Self {
        let now = settings.clone();
        self.plugins.install_from(move || {
            let folder = now.now().settings.plugins.folder.clone();
            (!folder.is_empty()).then(|| PathBuf::from(folder))
        });
        Self {
            settings: Some(settings),
            ..self
        }
    }

    /// With the grammars that are not compiled in the kit, which come from the network.
    #[must_use]
    pub fn with_grammars(self, grammars: Grammars) -> Self {
        Self {
            grammars: Some(Arc::new(grammars)),
            ..self
        }
    }

    /// Offers terminals with these programs, and the tasks of a Taskfile.
    #[must_use]
    pub fn with_programs(self, programs: Programs) -> Self {
        let tasks = LocalTasks::new(&programs.task, self.environment.clone());
        Self {
            shells: Some(programs),
            tasks: Some(Arc::new(tasks)),
            ..self
        }
    }

    /// The list of workspaces that it knows of.
    #[must_use]
    pub fn workspaces(&self) -> &workspace::LocalStore {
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

    /// The language servers of the folders, for who works over them too.
    #[must_use]
    pub fn folders(&self) -> &ServedFolders {
        &self.folders
    }

    /// Offers the pages too, before [`Self::with_claude`], which can read them. When there are none, those that Aigent brings are written to the folder, once.
    ///
    /// # Errors
    ///
    /// Fails when the thread of the pages does not start.
    pub fn with_pages(
        mut self,
        folders: page::Folders,
    ) -> Result<Self, page::Error> {
        let pages = LocalPages::start(&self.database, &self.records, folders)?;
        self.pages = Some(pages);
        Ok(self)
    }

    /// Offers the threads of Claude Code too. It starts with the first use, and ends with the last who has them.
    ///
    /// # Errors
    ///
    /// Fails when the thread that looks after idle sessions does not start.
    pub fn with_claude(
        mut self,
        settings: ClaudeSettings,
    ) -> Result<Self, thread::Error> {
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
    pub fn with_workflows(mut self) -> Result<Self, Error> {
        let folder = |made: io::Result<PathBuf>| {
            made.map_err(|error| Error::Folder(Arc::new(error)))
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
        .map_err(Error::Workflows)?;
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

    /// All of them for a window. Each call would make others of those that nobody has asked for before, so it
    /// is made once.
    #[must_use]
    pub fn parts(&self) -> Parts {
        let documents = LocalCopies::new(
            self.folders.clone(),
            self.watches.clone(),
            self.open_files.clone(),
        )
        .with_repositories(self.repositories.clone());
        let documents = match self.grammars.clone() {
            Some(grammars) => documents.with_grammars(grammars),
            None => documents,
        };
        let shells = self.shells.clone();
        let shells = shells
            .map(|programs| LocalShells::new(self.environment.clone(), programs));
        Parts {
            store: Arc::new(LocalStore::new(self.database.clone())),
            folders: self.serving.clone(),
            workspaces: Arc::new(self.workspaces.clone()),
            projects: Arc::new(self.projects.clone()),
            worktrees: Arc::new(self.worktrees.clone()),
            shells: shells.map(|it| Arc::new(it) as _),
            repositories: Some(self.repositories.clone()),
            searcher: Some(Arc::new(LocalSearcher::new(self.open_files.clone()))),
            tasks: self.tasks.clone().map(|it| it as _),
            files: Some(Arc::new(LocalFiles::new(self.watches.clone()))),
            pages: self.pages.clone().map(|it| it as _),
            workflows: self.workflows.clone().map(|it| it as _),
            threads: self.conversations.clone().map(|it| it as _),
            servers: Some(Arc::new(LocalHost::new(self.folders.clone()))),
            plugins: Some(Arc::new(self.plugins.clone())),
            documents: Some(Arc::new(documents)),
            settings: self.settings.clone(),
        }
    }
}

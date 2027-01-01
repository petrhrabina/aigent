//! The conversations with what they stand on, over one database.

use std::path::Path;
use std::sync::Arc;

use db::Database;
use fs::Watches;
use page::{Folders, LocalPages};
use process::Environment;
use record::Records;
use thread::{ClaudeSettings, LocalConversations, Setup};

pub struct Home {
    #[allow(dead_code, reason = "only a workflow is over it too")]
    pub database: Database,
    #[allow(dead_code, reason = "only some tests write there by themselves")]
    pub records: Records,
    pub workspaces: workspace::LocalStore,
    #[allow(dead_code, reason = "not all tests have a project")]
    pub projects: project::LocalStore,
    #[allow(dead_code, reason = "not all tests have a worktree")]
    pub worktrees: worktree::LocalStore,
    #[allow(dead_code, reason = "not all tests have pages")]
    pub pages: Option<Arc<LocalPages>>,
    pub talks: LocalConversations,
}

impl Home {
    /// The application starts.
    pub fn open(
        path: &Path,
        environment: Environment,
        settings: ClaudeSettings,
        folders: Option<Folders>,
    ) -> Self {
        Self::open_over(path, environment, settings, None, folders)
    }

    /// The same over a file of the user with the settings.
    pub fn open_over(
        path: &Path,
        environment: Environment,
        settings: ClaudeSettings,
        chosen: Option<Arc<dyn settings::Files>>,
        folders: Option<Folders>,
    ) -> Self {
        let database = Database::open(path).unwrap();
        let records = Records::new(database.clone());
        let pages =
            folders.map(|it| LocalPages::start(&database, &records, it).unwrap());
        let workspaces = workspace::LocalStore::new(database.clone());
        let projects = project::LocalStore::new(database.clone());
        let worktrees = worktree::LocalStore::new(
            database.clone(),
            workspaces.clone(),
            Watches::new().unwrap(),
            environment.clone(),
        );
        let talks = LocalConversations::open(Setup {
            settings,
            chosen,
            environment,
            database: database.clone(),
            worktrees: worktrees.clone(),
            pages: pages.clone(),
        });
        Self {
            database,
            records,
            workspaces,
            projects,
            worktrees,
            pages,
            talks: talks.unwrap(),
        }
    }
}

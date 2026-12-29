//! The views, which are all that a page can read, and who hears that they have other rows.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use domain::WorkspaceId;

/// The views over the tables of the application, made by the migrations.
pub(crate) const WORKSPACES: &str = "workspaces";
pub(crate) const THREADS: &str = "threads";
pub(crate) const PROJECTS: &str = "projects";
pub(crate) const RUNS: &str = "runs";

/// Some views have other rows or columns now, or are gone. A query says which views it has read, so
/// whoever shows its rows knows whether to ask again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewsChanged {
    pub views: BTreeSet<String>,
    /// The only workspace whose rows are others, `None` when it can be more of them.
    pub workspace: Option<WorkspaceId>,
}

impl ViewsChanged {
    pub(crate) fn everywhere(views: impl IntoIterator<Item = String>) -> Self {
        Self {
            views: views.into_iter().collect(),
            workspace: None,
        }
    }
}

pub(crate) type Listener = Arc<dyn Fn(&ViewsChanged) + Send + Sync>;

#[derive(Default)]
pub(crate) struct Listeners(Mutex<Vec<Listener>>);

impl Listeners {
    pub(crate) fn add(&self, listener: Listener) {
        self.lock().push(listener);
    }

    pub(crate) fn tell(&self, change: &ViewsChanged) {
        // Copied, so that a listener can change something itself.
        let listeners = self.lock().clone();
        for listener in listeners {
            listener(change);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Listener>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

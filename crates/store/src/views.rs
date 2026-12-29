//! The views, which are all that a page can read, and who hears that they have other rows.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, PoisonError},
};

use domain::WorkspaceId;

use crate::database::Store;

/// The views over the tables of the application, made by the migrations.
pub(crate) const WORKSPACES: &str = "workspaces";
pub(crate) const THREADS: &str = "threads";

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

type Listener = Arc<dyn Fn(&ViewsChanged) + Send + Sync>;

#[derive(Default)]
pub(crate) struct Listeners(Mutex<Vec<Listener>>);

impl Store {
    /// Calls `listener` after each change of what a page can read, once it is on the disk. It is called
    /// on the thread that made the change, which waits for it, so it only passes the message on.
    pub fn on_views_changed(
        &self,
        listener: impl Fn(&ViewsChanged) + Send + Sync + 'static,
    ) {
        let mut listeners = self
            .listeners()
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        listeners.push(Arc::new(listener));
    }

    pub(crate) fn tell(&self, change: ViewsChanged) {
        if change.views.is_empty() {
            return;
        }
        // Copied, so that a listener can change something itself.
        let listeners = self
            .listeners()
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for listener in listeners {
            listener(&change);
        }
    }
}

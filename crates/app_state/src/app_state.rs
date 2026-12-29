//! The state of the whole application and the only place where it changes. Like a store in Redux.
//!
//! Views only read the state and call its methods. Each action of the user and each call of the
//! backend is written down, and an error is always shown to the user too.

mod actions;
mod code;
mod data;
mod loading;

use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::sync::Arc;

use diagnostics::{ACTION, Diagnostics, SHOWN};
use domain::{Backend, BackendError, ErrorKind};
use futures::StreamExt;
use gpui_kit::{AsyncApp, Context, EventEmitter, Task, WeakEntity};

pub use data::{Data, EditorTab, Loadable, Location, Panel, TabKind, View};
pub use loading::{Slot, observe};

/// What the user is to see as a notification.
#[derive(Clone, Debug)]
pub struct Notice {
    pub level: NoticeLevel,
    pub title: String,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoticeLevel {
    Success,
    Warning,
    Error,
}

pub struct AppState {
    data: Data,
    backend: Arc<dyn Backend>,
    diagnostics: Diagnostics,
    /// The loads that run. A new load of the same data takes the place of the old one, which ends
    /// it.
    loads: HashMap<Slot, Task<()>>,
    /// Waiting for the next snapshot of a workflow run.
    ticker: Option<Task<()>>,
    /// Waiting for the next read of the open conversation and of the list of threads.
    chat_ticker: Option<Task<()>>,
    threads_ticker: Option<Task<()>>,
    /// The partial failures of lists that the user has already seen.
    known_problems: HashSet<String>,
    /// A move back or forward is under way, so the change of the place is not kept in the history.
    is_travelling: bool,
}

impl EventEmitter<Notice> for AppState {}

/// From outside the data can only be read, the methods of `AppState` alone change them.
impl Deref for AppState {
    type Target = Data;

    fn deref(&self) -> &Data {
        &self.data
    }
}

impl AppState {
    pub fn new(
        backend: Arc<dyn Backend>,
        diagnostics: Diagnostics,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut problems = diagnostics.watch();
        cx.spawn(async move |this, cx| {
            while problems.next().await.is_some() {
                // The number of problems is seen in the sidebar.
                if !update(&this, cx, |_, cx| cx.notify()) {
                    break;
                }
            }
        })
        .detach();

        // Before the first load, so that no change is missed.
        let mut events = backend.events();
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if !update(&this, cx, |this, cx| this.on_event(event, cx)) {
                    break;
                }
            }
        })
        .detach();

        let mut state = Self {
            data: Data::default(),
            backend,
            diagnostics,
            loads: HashMap::new(),
            ticker: None,
            chat_ticker: None,
            threads_ticker: None,
            known_problems: HashSet::new(),
            is_travelling: false,
        };
        // Without a query there is nothing to search for, the results are empty at once.
        state.data.search = Loadable::Ready(Vec::new());
        state.reload(Slot::Workspaces, cx);
        state.reload(Slot::Profiles, cx);
        state
    }

    pub fn backend(&self) -> Arc<dyn Backend> {
        self.backend.clone()
    }

    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }

    /// Writes down an action of the user. Views tell this way about what they change only in
    /// themselves too, such as an expanded row.
    pub fn note(&self, action: &str, detail: impl std::fmt::Display) {
        tracing::info!(target: ACTION, detail = %detail, "{action}");
    }

    /// Shows an error to the user. The call that failed has already written it to the journal.
    pub fn report(
        &mut self,
        title: &str,
        error: &BackendError,
        cx: &mut Context<Self>,
    ) {
        let level = match error.kind {
            ErrorKind::Refused => NoticeLevel::Warning,
            ErrorKind::NotFound | ErrorKind::NotOffered | ErrorKind::Failed => {
                NoticeLevel::Error
            }
        };
        self.show(level, title, error.message.clone(), cx);
    }

    pub(crate) fn show(
        &mut self,
        level: NoticeLevel,
        title: &str,
        message: String,
        cx: &mut Context<Self>,
    ) {
        tracing::info!(target: SHOWN, title, ?level, "{message}");
        cx.emit(Notice {
            level,
            title: title.to_string(),
            message,
        });
    }

    /// Is called after each change: renews the snapshot for the journal and redraws the views.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.remember_location();
        self.diagnostics.set_state(self.data.snapshot());
        cx.notify();
    }
}

/// Changes the entity from a background task. Returns `false` when it is gone, which is after the
/// window was closed.
pub fn update<T: 'static>(
    entity: &WeakEntity<T>,
    cx: &mut AsyncApp,
    change: impl FnOnce(&mut T, &mut Context<T>),
) -> bool {
    match entity.update(cx, change) {
        Ok(()) => true,
        Err(error) => {
            tracing::debug!(%error, "the result came after its view was closed");
            false
        }
    }
}

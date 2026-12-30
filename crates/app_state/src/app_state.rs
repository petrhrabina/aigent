//! The state of the whole application and the only place where it changes. Like a store in Redux.
//!
//! Views only read the state and call its methods. Each action of the user and each call of the
//! backend is written down, and an error is always shown to the user too.

mod actions;
mod changes;
mod code;
mod data;
mod edits;
mod explorer;
mod files;
mod languages;
mod layout;
mod loading;
mod pages;
mod places;
mod preferences;
mod projects;
mod search;
mod servers;
mod symbols;
mod tasks;
mod terminals;
mod threads;
mod workflows;
mod workspaces;

use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;
use workflow::{RunId, Workflows};

use ::explorer::{Explorer, Files};
use ::search::{Search, Searcher};
use diagnostics::{Diagnostics, Failure, SHOWN};
use domain::{Backend, Feature};
use futures::StreamExt;
use git::{Changes, Repositories};
use gpui_kit::{
    App, AppContext, AsyncApp, Context, Entity, EventEmitter, Task, WeakEntity,
};
use lsp::{Places, Servers, Symbols};
use page::Pages;
use project::Projects;
use settings::Preferences;
use taskfile::{Taskfile, Tasks};
use terminal::{Shells, Terminals};
use thread::{Conversations, ThreadId, Threads};
use workspace::Workspaces;
use worktree::Worktrees;

pub use data::{
    Answer, Data, EditorTab, FilePlace, Loadable, Location, OpenFile, Panel,
    PanelSizes, Question, Reveal, RunningProgram, TabKind, ThrowAway, View,
    WindowPlace,
};
pub use files::CloseWindow;
pub use layout::Layout;
pub use loading::observe;
pub use workflows::StartAsked;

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

/// What the window works over. A part that is `None` is not offered.
pub struct Parts {
    pub backend: Arc<dyn Backend>,
    pub workspaces: Arc<dyn workspace::Store>,
    pub projects: Arc<dyn project::Store>,
    pub worktrees: Arc<dyn worktree::Store>,
    pub shells: Option<Arc<dyn Shells>>,
    pub repositories: Option<Arc<dyn Repositories>>,
    pub searcher: Option<Arc<dyn Searcher>>,
    pub tasks: Option<Arc<dyn Tasks>>,
    pub files: Option<Arc<dyn Files>>,
    pub pages: Option<Arc<dyn page::Source>>,
    pub workflows: Option<Arc<dyn workflow::Engine>>,
    pub threads: Option<Arc<dyn Conversations>>,
    pub servers: Option<Arc<dyn lsp::Host>>,
    /// Without it the default ones hold.
    pub settings: Option<Arc<dyn settings::Files>>,
}

pub struct AppState {
    data: Data,
    backend: Arc<dyn Backend>,
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    worktrees: Entity<Worktrees>,
    terminals: Option<Entity<Terminals>>,
    changes: Option<Entity<Changes>>,
    search: Option<Search>,
    tasks: Option<Entity<Taskfile>>,
    explorer: Option<Entity<Explorer>>,
    pages: Option<Entity<Pages>>,
    workflows: Option<Entity<Workflows>>,
    threads: Option<Entity<Threads>>,
    servers: Option<Entity<Servers>>,
    symbols: Entity<Symbols>,
    places: Entity<Places>,
    diffs: HashMap<EditorTab, changes::OpenDiff>,
    diagnostics: Diagnostics,
    /// The partial failures of lists that the user has already seen.
    known_problems: HashSet<String>,
    /// The question whose answer is a list of places, a new one takes its place.
    placing: Option<Task<()>>,
    /// The grammars on their way, by the name in the kit.
    grammars: HashMap<&'static str, Task<()>>,
    /// Waiting for saves before files are closed.
    leaving: Option<Task<()>>,
    /// The threads that the user has agreed to end, so that they are not asked about again.
    given_up: HashSet<ThreadId>,
    given_up_runs: HashSet<RunId>,
    /// The terminals whose program the user has agreed to end.
    given_up_terminals: HashSet<terminal::Id>,
    /// The command of a language server that runs.
    command: Option<edits::Command>,
    /// A move back or forward is under way, so the change of the place is not kept in the history.
    is_travelling: bool,
    /// The layout that was saved last or waits for it.
    kept_layout: Layout,
    /// The pause before the layout is saved.
    saving_layout: Option<Task<()>>,
    /// The settings that are on their way to their file.
    preferences: Entity<Preferences>,
    /// The folders that the backend knows the window works over.
    told_folders: Vec<PathBuf>,
}

impl EventEmitter<Notice> for AppState {}
impl EventEmitter<CloseWindow> for AppState {}
impl EventEmitter<StartAsked> for AppState {}

/// From outside the data can only be read, the methods of `AppState` alone change them.
impl Deref for AppState {
    type Target = Data;

    fn deref(&self) -> &Data {
        &self.data
    }
}

impl AppState {
    /// Begins with the `layout` of the last run.
    pub fn new(
        parts: Parts,
        diagnostics: Diagnostics,
        layout: Layout,
        cx: &mut Context<Self>,
    ) -> Self {
        let Parts {
            backend,
            workspaces,
            projects,
            worktrees,
            shells,
            repositories,
            searcher,
            tasks,
            files,
            pages,
            workflows,
            threads,
            servers,
            settings,
        } = parts;
        // Before the first load, so that no change is missed.
        Self::listen(&diagnostics, backend.as_ref(), cx);
        let workspaces = cx.new(|cx| Workspaces::new(workspaces, cx));
        Self::follow_workspaces(&workspaces, cx);
        let projects = cx.new(|cx| Projects::new(projects, cx));
        Self::follow_projects(&projects, cx);
        let worktrees = cx.new(|cx| Worktrees::new(worktrees, cx));
        Self::follow_worktrees(&worktrees, cx);
        let terminals = shells.map(|shells| {
            let layouts = layout.terminals.clone();
            cx.new(|_| Terminals::new(shells, layouts))
        });
        Self::join(terminals.as_ref(), Self::follow_terminals, cx);

        let changes = repositories.map(|it| cx.new(|cx| Changes::new(it, cx)));
        Self::join(changes.as_ref(), Self::follow_changes, cx);
        let search = searcher.map(|it| Search::new(it, cx));
        Self::join(search.as_ref(), Self::follow_search, cx);
        let tasks = tasks.map(|it| cx.new(|_| Taskfile::new(it)));
        Self::join(tasks.as_ref(), Self::follow_tasks, cx);
        let preferences = cx.new(|cx| Preferences::new(settings, cx));
        Self::follow_preferences(&preferences, cx);
        let explorer = files.map(|it| cx.new(|cx| Explorer::new(it, cx)));
        Self::join(explorer.as_ref(), Self::follow_explorer, cx);
        let pages = pages.map(|it| cx.new(|cx| Pages::new(it, cx)));
        Self::join(pages.as_ref(), Self::follow_pages, cx);
        let workflows = workflows.map(|it| cx.new(|cx| Workflows::new(it, cx)));
        Self::join(workflows.as_ref(), Self::follow_workflows, cx);
        let threads = threads.map(|it| cx.new(|cx| Threads::new(it, cx)));
        Self::join(threads.as_ref(), Self::follow_threads, cx);

        let servers = servers.map(|it| cx.new(|cx| Servers::new(it, cx)));
        Self::join(servers.as_ref(), Self::follow_servers, cx);
        let symbols = cx.new(|_| Symbols::default());
        cx.observe(&symbols, |this, _, cx| this.changed(cx))
            .detach();
        let places = cx.new(|_| Places::default());
        cx.observe(&places, |this, _, cx| this.changed(cx)).detach();

        let mut state = Self {
            data: Data::restored(&layout),
            backend,
            workspaces,
            projects,
            worktrees,
            terminals,
            changes,
            search,
            tasks,
            explorer,
            pages,
            workflows,
            threads,
            servers,
            symbols,
            places,
            diffs: HashMap::new(),
            diagnostics,
            known_problems: HashSet::new(),
            placing: None,
            grammars: HashMap::new(),
            leaving: None,
            given_up: HashSet::new(),
            given_up_runs: HashSet::new(),
            given_up_terminals: HashSet::new(),
            command: None,
            is_travelling: false,
            kept_layout: layout,
            saving_layout: None,
            preferences,
            told_folders: Vec::new(),
        };
        if state.terminals.is_none() {
            state.data.is_bottom_open = false;
        }
        state
    }

    /// Hears of a part, when the window has it.
    fn join<T>(
        part: Option<&T>,
        follow: impl FnOnce(&T, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        if let Some(part) = part {
            follow(part, cx);
        }
    }

    /// Hears of new problems and of what the backend says by itself.
    fn listen(
        diagnostics: &Diagnostics,
        backend: &dyn Backend,
        cx: &mut Context<Self>,
    ) {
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

        let mut events = backend.events();
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if !update(&this, cx, |this, cx| this.on_event(event, cx)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The application ends. Waits for what has to end well, not for long.
    pub fn end(&self, cx: &App) {
        if let Some(workflows) = &self.workflows {
            workflows.read(cx).end();
        }
        self.backend.end();
    }

    #[must_use]
    pub fn backend(&self) -> Arc<dyn Backend> {
        self.backend.clone()
    }

    /// Whether the window can use `feature` now: the backend has it and there is a workspace to use
    /// it over. What is not offered is not shown and its key does nothing.
    #[must_use]
    pub fn offers(&self, feature: Feature) -> bool {
        self.backend.offers(feature)
            && match feature {
                Feature::Files => {
                    self.data.workspace.as_ref().is_some_and(|it| !it.missing)
                }
            }
    }

    /// Whether there is something to show in the panel.
    #[must_use]
    pub fn offers_panel(&self, panel: Panel) -> bool {
        match panel {
            Panel::Changes => self.offers_changes(),
            Panel::Search => self.offers_search(),
            Panel::FileExplorer => self.offers_explorer(),
            Panel::Pages | Panel::ProjectPages => self.offers_pages(),
            Panel::Workflows => self.offers_workflows(),
            Panel::Project => self.data.workspace.is_some(),
            Panel::Places => self.offers_servers(),
            Panel::Main => true,
        }
    }

    /// The panel that is in the sidebar. The selected one need not be offered, such as after a
    /// switch to a workspace whose folder is gone.
    #[must_use]
    pub fn shown_panel(&self) -> Panel {
        if self.offers_panel(self.data.panel) {
            self.data.panel
        } else {
            Panel::Main
        }
    }

    #[must_use]
    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }

    /// Writes down an action of the user. Views tell this way about what they change only in
    /// themselves too, such as an expanded row.
    pub fn note(&self, action: &str, detail: impl std::fmt::Display) {
        diagnostics::note(action, detail);
    }

    /// Shows an error to the user. The call that failed has already written it to the journal.
    pub fn report(
        &mut self,
        title: &str,
        error: &dyn Failure,
        cx: &mut Context<Self>,
    ) {
        let level = if error.is_refusal() {
            NoticeLevel::Warning
        } else {
            NoticeLevel::Error
        };
        Self::show(level, title, error.to_string(), cx);
    }

    pub(crate) fn show(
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
        self.follow_search_panel(cx);
        self.tell_folders();
        self.look_at_servers(cx);
        self.show_pages(cx);
        let mut snapshot = self.data.snapshot();
        snapshot["workspaces"] = self.workspaces(cx).summary();
        snapshot["projects"] = self.projects(cx).summary();
        snapshot["worktrees"] = self.worktrees(cx).summary();
        snapshot["terminals"] = self.terminals_snapshot(cx);
        snapshot["search"] = self.search_snapshot(cx);
        snapshot["settings"] = self.preferences.read(cx).snapshot();
        let tasks = self.tasks.as_ref();
        snapshot["tasks"] = tasks.map(|it| it.read(cx).tasks().summary()).into();
        snapshot["threads"] = self.threads_snapshot(cx);
        snapshot["workflows"] = self.workflows_snapshot(cx);
        snapshot["pages"] = self.pages_snapshot(cx);
        snapshot["git"] = self.changes_snapshot(cx);
        snapshot["code_problems"] = self.servers_snapshot(cx);
        snapshot["places"] = self.places.read(cx).found().count.into();
        self.diagnostics.set_state(snapshot);
        self.keep_layout(cx);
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

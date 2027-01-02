//! The state of the window: what is open, where the user is, and which question waits for an answer.
//!
//! It holds the entities of the parts of the application, joins them and says what they work over.
//! [`Parts`] is what they need of the outside, [`LocalParts`] makes the real one. Views read the state
//! and call its methods, one for each action of the user. Each is written down, and an error of a part
//! is always shown to the user too.

#![deny(missing_docs)]

mod actions;
mod changes;
mod data;
mod documents;
mod error;
mod explorer;
mod jumps;
mod layout;
mod leaving;
mod local;
mod pages;
mod places;
mod preferences;
mod projects;
mod search;
mod servers;
mod store;
mod symbols;
mod tabs;
mod tasks;
mod terminals;
mod threads;
mod workflows;
mod workspaces;

use std::collections::HashSet;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;
use workflow::{RunId, Workflows};

use ::explorer::{Explorer, Files};
use ::search::{Search, Searcher};
use diagnostics::{Diagnostics, Failure, SHOWN};
use document::{Copies, Documents};
use futures::StreamExt;
use git::{Changes, Repositories};
use gpui_kit::{
    App, AppContext, AsyncApp, Context, Entity, EventEmitter, Task, WeakEntity,
};
use lsp::{Places, Servers, Symbols};
use page::Pages;
use plugin::Installed;
use project::Projects;
use settings::Preferences;
use taskfile::{Taskfile, Tasks};
use terminal::{Shells, Terminals};
use thread::{Conversations, ThreadId, Threads};
use workspace::Workspaces;
use worktree::Worktrees;

pub use actions::ShowProject;
pub use data::{
    Answer, Data, Desk, EditorTab, FilePlace, Location, Panel, PanelSizes, Question,
    Reveal, RunningProgram, TabKind, ThrowAway, View, WindowPlace,
};
pub use error::Error;
pub use layout::Layout;
pub use leaving::CloseWindow;
pub use local::LocalParts;
pub use store::{Folders, LocalStore, Store};
pub use workflows::StartAsked;

/// What the user is to see as a notification.
#[derive(Clone, Debug)]
pub struct Notice {
    /// How it is coloured and how long it stays.
    pub level: NoticeLevel,
    /// What has happened, in a few words.
    pub title: String,
    /// The rest, such as why it has failed.
    pub message: String,
}

/// How serious a [`Notice`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoticeLevel {
    /// It is done.
    Success,
    /// The rules do not allow it, or only a part is done.
    Warning,
    /// It has failed.
    Error,
}

/// What the window works over. A part that is `None` is not offered.
pub struct Parts {
    /// The layout between two runs.
    pub store: Arc<dyn Store>,
    /// What serves the folders that the window works over.
    pub folders: Arc<dyn Folders>,
    /// The codebases of the user.
    pub workspaces: Arc<dyn workspace::Store>,
    /// The projects of each workspace.
    pub projects: Arc<dyn project::Store>,
    /// The worktrees of each workspace.
    pub worktrees: Arc<dyn worktree::Store>,
    /// The programs of terminals.
    pub shells: Option<Arc<dyn Shells>>,
    /// The state of git, diffs and commits.
    pub repositories: Option<Arc<dyn Repositories>>,
    /// The search in files and in their names.
    pub searcher: Option<Arc<dyn Searcher>>,
    /// The tasks of a Taskfile.
    pub tasks: Option<Arc<dyn Tasks>>,
    /// The tree of files.
    pub files: Option<Arc<dyn Files>>,
    /// The documentation from templates.
    pub pages: Option<Arc<dyn page::Source>>,
    /// Workflows and their runs.
    pub workflows: Option<Arc<dyn workflow::Engine>>,
    /// The conversations with Claude.
    pub threads: Option<Arc<dyn Conversations>>,
    /// What the language servers know.
    pub servers: Option<Arc<dyn lsp::Host>>,
    /// The plugins that start them.
    pub plugins: Option<Arc<dyn plugin::Store>>,
    /// The text of files, read and saved.
    pub documents: Option<Arc<dyn Copies>>,
    /// Without it the default ones hold.
    pub settings: Option<Arc<dyn settings::Files>>,
}

/// The state of the window over its [`Parts`]. An action of the user is a method of it.
pub struct WindowState {
    data: Data,
    store: Arc<dyn Store>,
    folders: Arc<dyn Folders>,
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
    plugins: Option<Entity<Installed>>,
    documents: Option<Entity<Documents>>,
    symbols: Entity<Symbols>,
    places: Entity<Places>,
    diagnostics: Diagnostics,
    /// The partial failures of lists that the user has already seen.
    known_problems: HashSet<String>,
    /// The question whose answer is a list of places, a new one takes its place.
    placing: Option<Task<()>>,
    /// Waiting for saves before files are closed.
    leaving: Option<Task<()>>,
    /// The threads that the user has agreed to end, so that they are not asked about again.
    given_up: HashSet<ThreadId>,
    given_up_runs: HashSet<RunId>,
    /// The terminals whose program the user has agreed to end.
    given_up_terminals: HashSet<terminal::Id>,
    /// A move back or forward is under way, so the change of the place is not kept in the history.
    is_travelling: bool,
    /// The layout that was saved last or waits for it.
    kept_layout: Layout,
    /// The pause before the layout is saved.
    saving_layout: Option<Task<()>>,
    /// The settings that are on their way to their file.
    preferences: Entity<Preferences>,
    /// The folders that were told of last.
    told_folders: Vec<PathBuf>,
    /// The folder of the worktree that is being opened, and the thread that the user wants to see there.
    opening: Option<(PathBuf, Option<ThreadId>)>,
}

impl EventEmitter<Notice> for WindowState {}
impl EventEmitter<CloseWindow> for WindowState {}
impl EventEmitter<ShowProject> for WindowState {}
impl EventEmitter<StartAsked> for WindowState {}

/// From outside the data can only be read, the methods of `WindowState` alone change them.
impl Deref for WindowState {
    type Target = Data;

    fn deref(&self) -> &Data {
        &self.data
    }
}

impl WindowState {
    /// Begins with the `layout` of the last run.
    pub fn new(
        parts: Parts,
        diagnostics: Diagnostics,
        layout: Layout,
        cx: &mut Context<Self>,
    ) -> Self {
        let Parts {
            store,
            folders,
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
            plugins,
            documents,
            settings,
        } = parts;
        // Before the first load, so that no change is missed.
        Self::listen(&diagnostics, cx);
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
        let plugins = plugins.map(|it| cx.new(|cx| Installed::new(it, cx)));
        Self::join(plugins.as_ref(), Self::follow_plugins, cx);
        let documents = documents.map(|it| {
            let servers = servers.clone();
            cx.new(|cx| Documents::new(it, servers, cx))
        });
        Self::join(documents.as_ref(), Self::follow_documents, cx);
        let symbols = Self::redrawn_by::<Symbols>(cx);
        let places = Self::redrawn_by::<Places>(cx);

        let mut state = Self {
            data: Data::restored(&layout),
            store,
            folders,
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
            plugins,
            documents,
            symbols,
            places,
            diagnostics,
            known_problems: HashSet::new(),
            placing: None,
            leaving: None,
            given_up: HashSet::new(),
            given_up_runs: HashSet::new(),
            given_up_terminals: HashSet::new(),
            is_travelling: false,
            kept_layout: layout,
            saving_layout: None,
            preferences,
            told_folders: Vec::new(),
            opening: None,
        };
        state.use_autosave(cx);
        state.use_profiles(cx);
        if state.terminals.is_none() {
            state.data.is_bottom_open = false;
        }
        state
    }

    /// Makes a part that only draws the window anew when it changes.
    fn redrawn_by<T: Default + 'static>(cx: &mut Context<Self>) -> Entity<T> {
        let part = cx.new(|_| T::default());
        cx.observe(&part, |this, _, cx| this.changed(cx)).detach();
        part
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

    /// Hears of new problems.
    fn listen(diagnostics: &Diagnostics, cx: &mut Context<Self>) {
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
    }

    /// The application ends. Waits for what has to end well, not for long.
    pub fn end(&self, cx: &App) {
        if let Some(workflows) = &self.workflows {
            workflows.read(cx).end();
        }
        self.folders.end();
    }

    /// Whether there is something to show in the panel.
    #[must_use]
    pub fn offers_panel(&self, panel: Panel, cx: &App) -> bool {
        match panel {
            Panel::Changes => self.offers_changes(),
            Panel::Search => self.offers_search(),
            Panel::FileExplorer => self.offers_explorer(),
            Panel::Pages => self.offers_pages(),
            Panel::Workflows => self.offers_workflows(),
            Panel::Places => self.places.read(cx).is_listed(),
        }
    }

    /// The panel that is in sight. `None` when the user has hidden it, and when the selected one is not
    /// offered, such as without a workspace.
    #[must_use]
    pub fn shown_panel(&self, cx: &App) -> Option<Panel> {
        let panel = self.data.panel;
        let is_shown =
            !self.data.is_sidebar_collapsed && self.offers_panel(panel, cx);
        is_shown.then_some(panel)
    }

    /// The journal of problems, for the page that shows them.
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

    /// One thing that is missing in a list.
    pub(crate) fn report_once(
        &mut self,
        operation: &str,
        problem: &dyn Failure,
        cx: &mut Context<Self>,
    ) {
        let message = problem.to_string();
        let key = format!("{operation}: {message}: {:?}", loadable::causes(problem));
        if self.known_problems.insert(key) {
            let cause = problem as &(dyn std::error::Error + 'static);
            tracing::warn!(target: diagnostics::CALL, error = cause, "{operation} are not complete");
            let title = format!("Not complete: {operation}");
            Self::show(NoticeLevel::Warning, &title, message, cx);
        }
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
        self.tell_folders(cx);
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
        snapshot["files"] = self.documents_snapshot(cx);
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

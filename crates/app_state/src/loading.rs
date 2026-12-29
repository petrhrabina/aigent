//! The calls of the backend in the background.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use diagnostics::BACKEND;
use document::Document;
use domain::{
    Backend, BackendError, BackendEvent, ErrorKind, Feature, Listing,
    OpenedDocument, Result, Run, State, Thread, ThreadDetail, ThreadStatus,
};
use gpui_kit::{AppContext, Context, Entity, Task};

use crate::data::{Data, EditorTab, Loadable, TabKind, View};
use crate::{AppState, NoticeLevel, update};

/// A slower call is written down as a warning.
const SLOW: Duration = Duration::from_millis(500);

// These three polls are for `mock_backend`, whose threads and runs go on without telling. With the
// real ones, in phases 3 and 10 of `docs/plan.md`, events come instead.

/// How often the state of a workflow is read while it runs.
const TICK: Duration = Duration::from_millis(200);

/// The pause between reads of a conversation Claude is writing to.
const CHAT_TICK: Duration = Duration::from_millis(50);

/// How often the list of threads is read while one of them works.
const THREADS_TICK: Duration = Duration::from_secs(2);

/// The data that are loaded on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Workspaces,
    Profiles,
    Projects,
    Worktrees,
    Threads,
    Workflows,
    Runs,
    Thread,
    Page,
    Context,
    Git,
    Tasks,
    CodeProblems,
    Search,
    /// The files the palette found by name.
    FoundFiles,
    Terminals,
    /// The contents of the selected tab of a file or a diff.
    File,
    Diff,
}

impl Slot {
    /// What the backend has to offer for the data to be loaded.
    fn feature(self) -> Option<Feature> {
        Some(match self {
            // Every backend has them.
            Self::Workspaces => return None,
            Self::Profiles => Feature::Profiles,
            Self::Projects | Self::Worktrees => Feature::Projects,
            Self::Threads | Self::Thread => Feature::Threads,
            Self::Workflows | Self::Runs => Feature::Workflows,
            Self::Page | Self::Context => Feature::Pages,
            Self::Git => Feature::Git,
            Self::Tasks => Feature::Tasks,
            Self::CodeProblems => Feature::Diagnostics,
            Self::Search => Feature::TextSearch,
            Self::FoundFiles => Feature::FileSearch,
            Self::Terminals => Feature::Terminals,
            Self::File => Feature::Files,
            Self::Diff => Feature::Changes,
        })
    }
}

/// Calls the backend and writes down what was called, how long it took and how it ended. `is_quiet`
/// leaves the success out, for repeated reads that would flood the log.
pub fn observe<T>(
    backend: &dyn Backend,
    operation: &'static str,
    params: &str,
    is_quiet: bool,
    call: impl FnOnce(&dyn Backend) -> Result<T>,
) -> Result<T> {
    let span = tracing::info_span!(
        target: BACKEND, "backend", backend = backend.name(), operation, params
    );
    span.in_scope(|| {
        let started = Instant::now();
        let result = call(backend);
        let elapsed = started.elapsed();
        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;

        match &result {
            Ok(_) if is_quiet => {}
            Ok(_) => {
                tracing::debug!(target: BACKEND, elapsed_ms, "{operation} is done")
            }
            Err(error) => log_error(operation, error),
        }
        if elapsed > SLOW {
            // The time is in the field of the span, here it would make another problem of each
            // repetition.
            tracing::warn!(target: BACKEND, "{operation} is slow");
        }
        result
    })
}

/// A refusal by the rules is a warning, everything else is an error.
fn log_error(operation: &str, error: &BackendError) {
    let cause = error as &(dyn Error + 'static);
    match error.kind {
        ErrorKind::Refused => {
            tracing::warn!(target: BACKEND, error = cause, "{operation} was refused");
        }
        // The window is not to ask for what is not offered, so it is a fault of ours.
        ErrorKind::NotFound | ErrorKind::NotOffered | ErrorKind::Failed => {
            tracing::error!(target: BACKEND, error = cause, "{operation} failed");
        }
    }
}

impl AppState {
    /// Loads again what the event says is another now. Only what somebody has in sight, the rest is
    /// loaded when it is shown.
    pub(crate) fn on_event(&mut self, event: BackendEvent, cx: &mut Context<Self>) {
        let shown = self.data.cwd();
        match event {
            BackendEvent::WorkspacesChanged => self.reload(Slot::Workspaces, cx),
            BackendEvent::FilesChanged { cwd } if Some(&cwd) == shown.as_ref() => {
                // The trees of files load themselves, they see by it that they are old.
                self.data.files_version += 1;
                if !self.data.file_query.is_empty() {
                    self.reload(Slot::FoundFiles, cx);
                }
                self.changed(cx);
            }
            BackendEvent::GitChanged { cwd } if Some(&cwd) == shown.as_ref() => {
                self.reload(Slot::Git, cx);
            }
            // Of a folder that the tools do not work over. When they are switched to it,
            // everything is loaded anew.
            BackendEvent::FilesChanged { .. } | BackendEvent::GitChanged { .. } => {}
            // They need no redraw of the window, the editor asks for its own.
            BackendEvent::Diagnostics(told) => {
                if let Some(document) = self.document(&told.cwd, &told.path, cx) {
                    document.update(cx, |document, cx| {
                        document.take_diagnostics(&told, cx);
                    });
                }
                self.known_diagnostics.keep(told);
            }
            BackendEvent::DocumentOutOfStep { cwd, path } => {
                if let Some(document) = self.document(&cwd, &path, cx) {
                    document.update(cx, |document, cx| document.resend(cx));
                }
            }
        }
    }

    /// Loads the data again by what is selected now.
    pub fn reload(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        match slot {
            Slot::Workspaces => self.load_list(
                slot,
                "workspaces",
                String::new(),
                |backend| backend.workspaces(),
                |data| &mut data.workspaces,
                Self::keep_workspace_selected,
                cx,
            ),
            Slot::Profiles => self.load_list(
                slot,
                "profiles",
                String::new(),
                |backend| backend.profiles(),
                |data| &mut data.profiles,
                |this, cx| {
                    if this.data.profile.is_none() {
                        this.data.profile =
                            this.data.profiles.items().first().cloned();
                        this.reload(Slot::Threads, cx);
                    }
                },
                cx,
            ),
            Slot::Projects => {
                let Some(id) = workspace else { return };
                self.load_list(
                    slot,
                    "projects",
                    id.to_string(),
                    move |backend| backend.projects(&id),
                    |data| &mut data.projects,
                    |_, _| {},
                    cx,
                );
            }
            Slot::Worktrees => {
                let Some(id) = workspace else { return };
                self.load_list(
                    slot,
                    "worktrees",
                    id.to_string(),
                    move |backend| backend.worktrees(&id),
                    |data| &mut data.worktrees,
                    |_, _| {},
                    cx,
                );
            }
            Slot::Threads => self.load_threads(false, cx),
            Slot::Workflows => {
                let Some(id) = workspace else { return };
                self.load_list(
                    slot,
                    "workflows",
                    id.to_string(),
                    move |backend| backend.workflows(&id),
                    |data| &mut data.workflows,
                    |_, _| {},
                    cx,
                );
            }
            Slot::Runs => self.load_runs(false, cx),
            Slot::Thread => self.load_thread(false, cx),
            Slot::Page => {
                let View::Page { scope, id, .. } = self.data.view.clone() else {
                    return;
                };
                self.load_one(
                    slot,
                    "page",
                    format!("{scope:?} {id}"),
                    move |backend| backend.page(&scope, &id),
                    |data| &mut data.page,
                    cx,
                );
            }
            Slot::Context => {
                let (Some(id), Some(project)) =
                    (workspace, self.data.project.clone())
                else {
                    return;
                };
                self.load_list(
                    slot,
                    "agent_context",
                    project.to_string(),
                    move |backend| backend.agent_context(&id, &project),
                    |data| &mut data.context,
                    |_, _| {},
                    cx,
                );
            }
            Slot::Git => {
                let Some(cwd) = self.data.cwd() else { return };
                self.load(
                    slot,
                    "git_status",
                    cwd.display().to_string(),
                    false,
                    move |backend| backend.git_status(&cwd),
                    |this, result, cx| {
                        this.data.git = this.loadable("git_status", result, cx);
                        this.close_stale_diffs(cx);
                    },
                    cx,
                );
            }
            Slot::Tasks => {
                let Some(cwd) = self.data.cwd() else { return };
                self.load_list(
                    slot,
                    "tasks",
                    cwd.display().to_string(),
                    move |backend| backend.tasks(&cwd),
                    |data| &mut data.tasks,
                    |_, _| {},
                    cx,
                );
            }
            Slot::CodeProblems => {
                let Some(cwd) = self.data.cwd() else { return };
                self.load_list(
                    slot,
                    "diagnostics",
                    cwd.display().to_string(),
                    move |backend| backend.diagnostics(&cwd),
                    |data| &mut data.code_problems,
                    |_, _| {},
                    cx,
                );
            }
            Slot::Search => {
                let Some(cwd) = self.data.cwd() else { return };
                let query = self.data.search_query.clone();
                self.data.search = Loadable::Loading;
                self.load_list(
                    slot,
                    "search_text",
                    format!("{} {query:?}", cwd.display()),
                    move |backend| backend.search_text(&cwd, &query),
                    |data| &mut data.search,
                    |_, _| {},
                    cx,
                );
            }
            Slot::FoundFiles => {
                let Some(cwd) = self.data.cwd() else { return };
                let query = self.data.file_query.clone();
                self.load_list(
                    slot,
                    "search_files",
                    format!("{} {query}", cwd.display()),
                    move |backend| backend.search_files(&cwd, &query),
                    |data| &mut data.found_files,
                    |_, _| {},
                    cx,
                );
            }
            Slot::Terminals => {
                let Some(id) = workspace else { return };
                self.load_list(
                    slot,
                    "terminals",
                    id.to_string(),
                    move |backend| backend.terminals(&id),
                    |data| &mut data.terminals,
                    Self::keep_terminal_selected,
                    cx,
                );
            }
            Slot::File | Slot::Diff => self.load_tab(cx),
        }
    }

    /// Loads the contents of the selected tab of a file or a diff.
    fn load_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            return;
        };
        let params = format!("{} {}", tab.cwd.display(), tab.path);
        match tab.kind {
            TabKind::File => self.load_document(tab, params, cx),
            TabKind::Diff => self.load_one(
                Slot::Diff,
                "diff",
                params,
                move |backend| backend.diff(&tab.cwd, &tab.path),
                |data| &mut data.diff,
                cx,
            ),
        }
    }

    fn load_document(
        &mut self,
        tab: EditorTab,
        params: String,
        cx: &mut Context<Self>,
    ) {
        self.data.file = Loadable::Loading;
        let EditorTab { cwd, path, .. } = tab;
        let of = (cwd.clone(), path.clone());
        let done = move |this: &mut Self,
                         result: Result<OpenedDocument>,
                         cx: &mut Context<Self>| {
            let document = result.map(|opened| {
                let (cwd, path) = of;
                let backend = this.backend();
                cx.new(|cx| {
                    let mut document = Document::new(backend, cwd, path, opened);
                    this.known_diagnostics.give_to(&mut document, cx);
                    document
                })
            });
            this.data.file = this.loadable("open_document", document, cx);
        };
        let call = move |backend: &dyn Backend| backend.open_document(&cwd, &path);
        self.load(Slot::File, "open_document", params, false, call, done, cx);
    }

    /// The open document of the file, if there is one.
    fn document(
        &self,
        cwd: &Path,
        path: &str,
        cx: &Context<Self>,
    ) -> Option<Entity<Document>> {
        let document = self.data.file.ready()?;
        document.read(cx).is_of(cwd, path).then(|| document.clone())
    }

    /// Starts a call in the background and hands its result back to the main thread. What the
    /// backend does not offer is not asked for, `done` gets that error at once.
    #[allow(clippy::too_many_arguments)]
    fn load<T: Send + 'static>(
        &mut self,
        slot: Slot,
        operation: &'static str,
        params: String,
        is_quiet: bool,
        call: impl FnOnce(&dyn Backend) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if slot.feature().is_some_and(|it| !self.offers(it)) {
            done(self, Err(BackendError::not_offered(operation)), cx);
            self.changed(cx);
            return;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    observe(backend.as_ref(), operation, &params, is_quiet, call)
                })
                .await;
            update(&this, cx, |this, cx| {
                done(this, result, cx);
                this.changed(cx);
            });
        });
        self.loads.insert(slot, task);
        self.changed(cx);
    }

    fn load_one<T: Send + 'static>(
        &mut self,
        slot: Slot,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Backend) -> Result<T> + Send + 'static,
        target: fn(&mut Data) -> &mut Loadable<T>,
        cx: &mut Context<Self>,
    ) {
        *target(&mut self.data) = Loadable::Loading;
        let done = move |this: &mut Self, result, cx: &mut Context<Self>| {
            *target(&mut this.data) = this.loadable(operation, result, cx);
        };
        self.load(slot, operation, params, false, call, done, cx);
    }

    /// A loaded list stays in sight while it is renewed. After a failure it no longer counts as
    /// valid.
    #[allow(clippy::too_many_arguments)]
    fn load_list<T: Send + 'static>(
        &mut self,
        slot: Slot,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Backend) -> Result<Listing<T>> + Send + 'static,
        target: fn(&mut Data) -> &mut Loadable<Vec<T>>,
        then: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        if target(&mut self.data).error().is_some() {
            *target(&mut self.data) = Loadable::Loading;
        }
        let done = move |this: &mut Self,
                         result: Result<Listing<T>>,
                         cx: &mut Context<Self>| {
            let items = result.map(|listing| {
                this.report_partial(operation, &listing.problems, cx);
                listing.items
            });
            *target(&mut this.data) = this.loadable(operation, items, cx);
            then(this, cx);
        };
        self.load(slot, operation, params, false, call, done, cx);
    }

    fn loadable<T>(
        &mut self,
        operation: &str,
        result: Result<T>,
        cx: &mut Context<Self>,
    ) -> Loadable<T> {
        match result {
            Ok(value) => Loadable::Ready(value),
            Err(error) => {
                // That something is not offered is no news for the user.
                if error.kind != ErrorKind::NotOffered {
                    self.report(&format!("Cannot load: {operation}"), &error, cx);
                }
                Loadable::Failed(error)
            }
        }
    }

    /// The items that could not be read. The list is renewed often, each of them is told once.
    fn report_partial(
        &mut self,
        operation: &str,
        problems: &[BackendError],
        cx: &mut Context<Self>,
    ) {
        for problem in problems {
            let key =
                format!("{operation}: {}: {:?}", problem.message, problem.causes());
            if self.known_problems.insert(key) {
                let cause = problem as &(dyn Error + 'static);
                tracing::warn!(target: BACKEND, error = cause, "{operation} are not complete");
                let title = format!("Not complete: {operation}");
                self.show(NoticeLevel::Warning, &title, problem.message.clone(), cx);
            }
        }
    }

    /// The conversation in the panel. While it is read again, what is already loaded stays in
    /// sight.
    fn load_thread(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let Some(id) = self.data.shown_thread().cloned() else {
            return;
        };
        let shown = self.data.thread.ready();
        if shown.is_none_or(|detail| detail.thread.id != id) {
            self.data.thread = Loadable::Loading;
        }
        let done = |this: &mut Self,
                    result: Result<ThreadDetail>,
                    cx: &mut Context<Self>| {
            if let Ok(detail) = &result {
                this.update_listed_thread(&detail.thread, cx);
            }
            this.data.thread = this.loadable("thread", result, cx);
            this.schedule_chat_tick(cx);
        };
        self.load(
            Slot::Thread,
            "thread",
            id.to_string(),
            is_quiet,
            move |backend| backend.thread(&id),
            done,
            cx,
        );
    }

    fn schedule_chat_tick(&mut self, cx: &mut Context<Self>) {
        let detail = self.data.thread.ready();
        let is_working =
            detail.is_some_and(|it| it.thread.status == ThreadStatus::Working);
        self.chat_ticker = is_working.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CHAT_TICK).await;
                update(&this, cx, |this, cx| this.load_thread(true, cx));
            })
        });
    }

    /// The conversation is read more often than the list, so its state is copied to the list.
    fn update_listed_thread(&mut self, thread: &Thread, cx: &mut Context<Self>) {
        let mut threads = self.data.threads.items().to_vec();
        let Some(listed) = threads.iter_mut().find(|it| it.id == thread.id) else {
            return;
        };
        if listed == thread {
            return;
        }
        *listed = thread.clone();
        threads.sort_by_key(|it| std::cmp::Reverse(it.modified));
        self.report_changed_threads(&threads, cx);
        self.data.threads = Loadable::Ready(threads);
        if self.threads_ticker.is_none() {
            self.schedule_threads_tick(cx);
        }
    }

    fn load_threads(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        let profile = self.data.profile.as_ref().map(|it| it.id.clone());
        let (Some(id), Some(profile)) = (workspace, profile) else {
            return;
        };
        if self.data.threads.error().is_some() {
            self.data.threads = Loadable::Loading;
        }
        let done = |this: &mut Self,
                    result: Result<Listing<Thread>>,
                    cx: &mut Context<Self>| {
            let threads = result.map(|listing| {
                this.report_partial("threads", &listing.problems, cx);
                listing.items
            });
            if let Ok(threads) = &threads {
                this.report_changed_threads(threads, cx);
            }
            this.data.threads = this.loadable("threads", threads, cx);
            this.schedule_threads_tick(cx);
        };
        self.load(
            Slot::Threads,
            "threads",
            format!("{id}, profile {profile}"),
            is_quiet,
            move |backend| backend.threads(&id, &profile),
            done,
            cx,
        );
    }

    fn schedule_threads_tick(&mut self, cx: &mut Context<Self>) {
        let mut threads = self.data.threads.items().iter();
        let is_working = threads.any(|it| it.status == ThreadStatus::Working);
        self.threads_ticker = is_working.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(THREADS_TICK).await;
                update(&this, cx, |this, cx| this.load_threads(true, cx));
            })
        });
    }

    /// The threads that stopped working since the last read. The open one is in sight, the
    /// notification and the mark "finished unseen" are only for the others.
    fn report_changed_threads(
        &mut self,
        threads: &[Thread],
        cx: &mut Context<Self>,
    ) {
        for thread in threads {
            let was_working = self
                .data
                .find_thread(&thread.id)
                .is_some_and(|before| before.status == ThreadStatus::Working);
            if thread.status == ThreadStatus::Working {
                // It works again, the old mark no longer holds.
                self.data.unseen.remove(&thread.id);
            }
            if !was_working {
                continue;
            }
            let is_shown = self.data.shown_thread() == Some(&thread.id);
            let (level, title) = match thread.status {
                ThreadStatus::Working => continue,
                ThreadStatus::Idle => (NoticeLevel::Success, "The thread is done"),
                ThreadStatus::Waiting => {
                    (NoticeLevel::Warning, "The thread waits for you")
                }
                ThreadStatus::Failed => {
                    tracing::error!(
                        target: "aigent::thread", thread = thread.id.as_str(),
                        title = thread.title, "the thread failed"
                    );
                    (NoticeLevel::Error, "The thread failed")
                }
            };
            if !is_shown {
                if thread.status == ThreadStatus::Idle {
                    self.data.unseen.insert(thread.id.clone());
                }
                self.show(level, title, thread.title.clone(), cx);
            }
        }
    }

    /// Runs are read again and again while they run, `is_quiet` is for that.
    fn load_runs(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let Some(id) = self.data.workspace.as_ref().map(|it| it.id.clone()) else {
            return;
        };
        let done = |this: &mut Self,
                    result: Result<Listing<Run>>,
                    cx: &mut Context<Self>| {
            let runs = result.map(|listing| {
                this.report_partial("runs", &listing.problems, cx);
                listing.items
            });
            if let Ok(runs) = &runs {
                this.report_ended_runs(runs, cx);
            }
            this.data.runs = this.loadable("runs", runs, cx);
            this.schedule_tick(cx);
        };
        self.load(
            Slot::Runs,
            "runs",
            id.to_string(),
            is_quiet,
            move |backend| backend.runs(&id),
            done,
            cx,
        );
    }

    fn schedule_tick(&mut self, cx: &mut Context<Self>) {
        self.ticker = self.data.running_run().is_some().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TICK).await;
                update(&this, cx, |this, cx| this.load_runs(true, cx));
            })
        });
    }

    /// A run that ended since the last read.
    fn report_ended_runs(&mut self, runs: &[Run], cx: &mut Context<Self>) {
        for run in runs {
            let was_running = self
                .data
                .find_run(&run.id)
                .is_some_and(|before| before.state == State::Running);
            if !was_running || run.state == State::Running {
                continue;
            }

            let name = &run.workflow.name;
            match run.failure() {
                Some((step, error)) => {
                    tracing::error!(
                        target: "aigent::run", run = run.id.as_str(), project = run.project.as_str(),
                        step = step.name, error, "the workflow {name} failed"
                    );
                    let message = format!("{}: {error}", step.name);
                    self.show(
                        NoticeLevel::Error,
                        &format!("{name} failed"),
                        message,
                        cx,
                    );
                }
                None if run.state == State::Done => {
                    self.show(
                        NoticeLevel::Success,
                        &format!("{name} is done"),
                        run.workflow.result.clone(),
                        cx,
                    );
                }
                None => {}
            }
        }
    }

    /// Makes a change and returns its result, so that a form can show it too. Unlike a load,
    /// nothing cancels a change that is under way.
    pub(crate) fn change<T: Clone + Send + 'static>(
        &mut self,
        title: &'static str,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Backend) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T>> {
        let backend: Arc<dyn Backend> = self.backend.clone();
        let (sender, receiver) = futures::channel::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    observe(backend.as_ref(), operation, &params, false, call)
                })
                .await;
            update(&this, cx, |this, cx| {
                match result.clone() {
                    Ok(value) => done(this, value, cx),
                    Err(error) => this.report(title, &error, cx),
                }
                this.changed(cx);
            });
            // Who does not wait for the result has dropped the receiver. That is no error.
            if sender.send(result).is_err() {
                tracing::trace!("nobody waits for the result of {operation}");
            }
        })
        .detach();

        cx.background_spawn(async move {
            receiver.await.unwrap_or_else(|canceled| {
                Err(BackendError::failed("The change was interrupted", canceled))
            })
        })
    }
}

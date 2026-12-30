//! The workflows of the workspace in sight, and their runs as they go on.

use std::sync::Arc;
use std::time::Duration;

use diagnostics::{Call, SLOW, note};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::{Listing, Loadable};
use project::ProjectId;
use record::SchemaInfo;
use workspace::WorkspaceId;

use crate::draft::Drafts;
use crate::{
    BrickInfo, BusyRun, Engine, Error, NewRun, News, Run, RunId, State, Workflow,
    WorkflowId,
};

/// Changes of runs can come many times in a second, this long they are gathered.
const GATHER: Duration = Duration::from_millis(200);

/// How often the runs are read while one goes on, or its time would stand while an agent thinks.
const TICK: Duration = Duration::from_secs(1);

/// What takes this long is not slow: the first run waits for the environment of the shell, and a step that
/// is tried for a server.
pub(crate) const PATIENCE: Duration = Duration::from_secs(600);

/// What the workflows say. That they or their runs are others is a `notify`.
#[derive(Clone, Debug)]
pub enum Event {
    /// The user has started a run of this workflow.
    Started {
        /// The workflow.
        workflow: WorkflowId,
        /// Its new run.
        run: RunId,
    },
    /// A run of any workspace is over, in whatever way.
    Ended {
        /// That of the run.
        workspace: WorkspaceId,
        /// As it has ended.
        run: Arc<Run>,
    },
    /// The user has removed this workflow. Its runs stay.
    Removed(WorkflowId),
    /// The user has put this run away.
    Archived(RunId),
    /// A draft has a field that cannot be saved.
    Unusable {
        /// That of the workflow.
        name: String,
        /// Why.
        why: String,
    },
    /// Something is missing in a list. It can come with each reading.
    Incomplete {
        /// In which list.
        what: &'static str,
        /// Why.
        error: Error,
    },
    /// Something was not done.
    Failed {
        /// What, in words for the user.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// How the runs are read again while they go on.
#[derive(Default)]
struct Reads {
    under_way: Option<Task<()>>,
    /// Something has changed since the read under way has begun.
    again: bool,
    gathering: Option<Task<()>>,
    /// Waiting for the next look at the time of a run. There is none when nothing runs.
    ticker: Option<Task<()>>,
}

/// The workflows of one workspace with their runs, and those that are being written.
pub struct Workflows {
    pub(crate) engine: Arc<dyn Engine>,
    workspace: Option<WorkspaceId>,
    bricks: Vec<BrickInfo>,
    list: Loadable<Vec<Arc<Workflow>>, Error>,
    listing: Option<Task<()>>,
    pub(crate) schemas: Loadable<Vec<SchemaInfo>, Error>,
    pub(crate) reading_schemas: Option<Task<()>>,
    pub(crate) runs: Loadable<Vec<Run>, Error>,
    reads: Reads,
    /// The run that is read whole.
    open: Option<RunId>,
    whole: Loadable<Run, Error>,
    reading_whole: Option<Task<()>>,
    pub(crate) drafts: Drafts,
}

impl EventEmitter<Event> for Workflows {}

impl Workflows {
    /// Of no workspace yet, see [`Self::show`].
    pub fn new(engine: Arc<dyn Engine>, cx: &mut Context<Self>) -> Self {
        let mut news = engine.changed();
        cx.spawn(async move |this, cx| {
            while let Some(news) = news.next().await {
                if this.update(cx, |this, cx| this.hear(news, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            bricks: engine.bricks(),
            engine,
            workspace: None,
            list: Loadable::Loading,
            listing: None,
            schemas: Loadable::Loading,
            reading_schemas: None,
            runs: Loadable::Loading,
            reads: Reads::default(),
            open: None,
            whole: Loadable::Loading,
            reading_whole: None,
            drafts: Drafts::default(),
        }
    }

    // What there is

    /// The workflows of the workspace and of its projects.
    #[must_use]
    pub fn list(&self) -> &Loadable<Vec<Arc<Workflow>>, Error> {
        &self.list
    }

    /// The runs of the workspace, the newest first, the archived ones too.
    #[must_use]
    pub fn runs(&self) -> &Loadable<Vec<Run>, Error> {
        &self.runs
    }

    /// What steps are made of.
    #[must_use]
    pub fn bricks(&self) -> &[BrickInfo] {
        &self.bricks
    }

    /// What steps take and give. They are read with the first draft.
    #[must_use]
    pub fn schemas(&self) -> &Loadable<Vec<SchemaInfo>, Error> {
        &self.schemas
    }

    /// The workflow with this id, when it is here.
    #[must_use]
    pub fn find(&self, id: &WorkflowId) -> Option<&Arc<Workflow>> {
        self.list.items().iter().find(|it| it.id == *id)
    }

    /// The run with this id, when it is here.
    #[must_use]
    pub fn find_run(&self, id: &RunId) -> Option<&Run> {
        self.runs.items().iter().find(|it| it.id == *id)
    }

    /// The runs of the project.
    #[must_use]
    pub fn runs_of(&self, project: &ProjectId) -> Vec<&Run> {
        let runs = self.runs.items().iter();
        runs.filter(|run| run.project == *project).collect()
    }

    /// One that goes on.
    #[must_use]
    pub fn running(&self) -> Option<&Run> {
        let mut runs = self.runs.items().iter();
        runs.find(|run| run.state == State::Running)
    }

    /// The run that is open. It has the outputs and what the agents did once it is read whole.
    #[must_use]
    pub fn open_run(&self) -> Option<&Run> {
        let id = self.open.as_ref()?;
        let whole = self.whole.ready().filter(|it| it.id == *id);
        whole.or_else(|| self.find_run(id))
    }

    /// The id of the open run.
    #[must_use]
    pub fn open_id(&self) -> Option<&RunId> {
        self.open.as_ref()
    }

    /// The open run as it was read whole.
    #[must_use]
    pub fn whole(&self) -> &Loadable<Run, Error> {
        &self.whole
    }

    /// The runs that would end with the application, of all workspaces.
    #[must_use]
    pub fn busy(&self) -> Vec<BusyRun> {
        self.engine.busy()
    }

    /// The workspace is being removed, so its runs are stopped.
    pub fn forget(&self, workspace: &WorkspaceId) {
        self.engine.forget(workspace);
    }

    /// The application ends. Stops all runs and waits for them, not for long.
    pub fn end(&self) {
        self.engine.end();
    }

    // What is in sight

    /// The window shows another workspace now, `None` is none.
    pub fn show(&mut self, workspace: Option<WorkspaceId>, cx: &mut Context<Self>) {
        self.workspace = workspace;
        self.list = Loadable::Loading;
        self.listing = None;
        self.runs = Loadable::Loading;
        self.reads = Reads::default();
        self.open(None, cx);
        self.read_list(cx);
        self.read_runs(false, cx);
        cx.notify();
    }

    /// Opens a run, which is the only one that is read whole. `None` closes the open one.
    pub fn open(&mut self, run: Option<RunId>, cx: &mut Context<Self>) {
        let is_same = self.open == run;
        if is_same && self.whole.error().is_none() {
            return;
        }
        self.open = run;
        self.whole = Loadable::Loading;
        self.reading_whole = None;
        self.read_whole(false, cx);
        cx.notify();
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Run { workspace } => {
                if self.workspace.as_ref() == Some(&workspace) {
                    self.gather(cx);
                }
            }
            News::Ended { workspace, run } => self.tell_end(workspace, run, cx),
        }
    }

    /// Reads the run to say how it has ended.
    fn tell_end(
        &mut self,
        workspace: WorkspaceId,
        run: RunId,
        cx: &mut Context<Self>,
    ) {
        let reading =
            self.ask(true, "run", run.to_string(), cx, move |it| it.run(&run));
        cx.spawn(async move |this, cx| {
            // A failure was written down, and the list shows the run.
            let Ok(run) = reading.await else { return };
            let run = Arc::new(run);
            let told =
                this.update(cx, |_, cx| cx.emit(Event::Ended { workspace, run }));
            if told.is_err() {
                tracing::trace!("a run has ended after the window was closed");
            }
        })
        .detach();
    }

    // Reading

    /// Calls the engine in the background and writes it down. `is_quiet` leaves the success out.
    pub(crate) fn ask<T: Send + 'static>(
        &self,
        is_quiet: bool,
        operation: &'static str,
        params: String,
        cx: &Context<Self>,
        call: impl FnOnce(&dyn Engine) -> Result<T, Error> + Send + 'static,
    ) -> Task<Result<T, Error>> {
        let engine = self.engine.clone();
        cx.background_spawn(async move {
            Call {
                is_quiet,
                ..Call::new("workflow", operation, &params)
            }
            .observe(|| call(engine.as_ref()))
        })
    }

    pub(crate) fn read_list(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let params = workspace.to_string();
        let reading = self.ask(false, "workflows", params, cx, move |it| {
            it.workflows(&workspace)
        });
        // A new reading takes the place of the old one.
        self.listing = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| {
                this.list = told("workflows", "Cannot load: workflows", read, cx);
            });
        }));
    }

    fn gather(&mut self, cx: &mut Context<Self>) {
        if self.reads.gathering.is_some() {
            return;
        }
        self.reads.gathering = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GATHER).await;
            update(&this, cx, |this, cx| {
                this.reads.gathering = None;
                this.read_runs_again(cx);
            });
        }));
    }

    /// Reads them once more, after the read under way if there is one: with a slow one there would be no
    /// end otherwise.
    fn read_runs_again(&mut self, cx: &mut Context<Self>) {
        if self.reads.under_way.is_some() {
            self.reads.again = true;
        } else {
            self.read_runs(true, cx);
        }
    }

    /// `is_quiet` is for those that are read again and again.
    fn read_runs(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let params = workspace.to_string();
        let reading =
            self.ask(is_quiet, "runs", params, cx, move |it| it.runs(&workspace));
        self.reads.under_way = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| {
                this.runs = told("runs", "Cannot load: runs", read, cx);
                this.reads.under_way = None;
                if std::mem::take(&mut this.reads.again) {
                    this.gather(cx);
                }
                this.tick(cx);
                // Nothing more happens to one that has ended.
                let is_open_ended = match &this.whole {
                    Loadable::Ready(whole) => whole.state != State::Running,
                    Loadable::Loading => false,
                    // It was told, the user can try again.
                    Loadable::Failed(_) => true,
                };
                if !is_open_ended {
                    this.read_whole(true, cx);
                }
            });
        }));
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.reads.ticker = self.running().is_some().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TICK).await;
                update(&this, cx, Self::read_runs_again);
            })
        });
    }

    /// The open run with its outputs, tokens and tools.
    fn read_whole(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let Some(id) = self.open.clone() else {
            return;
        };
        let params = id.to_string();
        let reading = self.ask(is_quiet, "run", params, cx, move |it| it.run(&id));
        self.reading_whole = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| {
                if let Err(error) = &read {
                    let (what, error) = ("Cannot load: run", error.clone());
                    cx.emit(Event::Failed { what, error });
                }
                this.whole = read.into();
            });
        }));
    }

    /// Reads again what could not be read.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "workflows");
        if self.list.error().is_some() {
            self.list = Loadable::Loading;
            self.read_list(cx);
        }
        if self.runs.error().is_some() {
            self.runs = Loadable::Loading;
            self.read_runs(false, cx);
        }
        if self.whole.error().is_some() {
            self.whole = Loadable::Loading;
            self.read_whole(false, cx);
        }
        cx.notify();
    }

    // Changes

    /// Starts a run. The user has agreed to pay `new.max_cost_usd` for it. What it is given is private, so
    /// the log does not have it.
    pub fn start(
        &mut self,
        new: NewRun,
        cx: &mut Context<Self>,
    ) -> Task<Result<RunId, Error>> {
        let params = format!(
            "{} over {}, worktree {:?}, for {} USD at most",
            new.workflow, new.project, new.worktree, new.max_cost_usd
        );
        note("start run", &params);
        self.change(
            "The workflow was not started",
            "start_run",
            PATIENCE,
            params,
            move |engine| {
                let run = engine.start(&new)?;
                let workflow = new.workflow;
                Ok((run.clone(), Some(Event::Started { workflow, run })))
            },
            cx,
        )
    }

    /// Asks the run to stop.
    pub fn stop(&mut self, run: RunId, cx: &mut Context<Self>) {
        note("stop run", &run);
        self.change(
            "The run was not stopped",
            "stop_run",
            SLOW,
            run.to_string(),
            move |engine| engine.stop(&run).map(|()| ((), None)),
            cx,
        )
        .detach();
    }

    /// Puts away a run that has ended.
    pub fn archive(&mut self, run: RunId, cx: &mut Context<Self>) {
        note("archive run", &run);
        self.change(
            "The run was not archived",
            "archive_run",
            SLOW,
            run.to_string(),
            move |engine| {
                engine.archive(&run)?;
                Ok(((), Some(Event::Archived(run))))
            },
            cx,
        )
        .detach();
    }

    /// Removes a workflow, its runs stay. A draft of it that is open becomes a new workflow, so nothing
    /// written is lost.
    pub fn remove(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        note("remove workflow", &workflow);
        self.change(
            "The workflow was not removed",
            "remove_workflow",
            SLOW,
            workflow.to_string(),
            move |engine| {
                engine.remove(&workflow)?;
                Ok(((), Some(Event::Removed(workflow))))
            },
            cx,
        )
        .detach();
    }

    /// Makes a change that nothing cancels, reads all again, and tells of the event it has brought or of
    /// the failure.
    pub(crate) fn change<T: Clone + Send + 'static>(
        &mut self,
        what: &'static str,
        operation: &'static str,
        limit: Duration,
        params: String,
        change: impl FnOnce(&dyn Engine) -> Result<(T, Option<Event>), Error>
        + Send
        + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, Error>> {
        let engine = self.engine.clone();
        let changing = cx.background_spawn(async move {
            Call {
                limit,
                ..Call::new("workflow", operation, &params)
            }
            .observe(|| change(engine.as_ref()))
        });
        let (sender, receiver) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let result = changed.as_ref().map(|(it, _)| it.clone());
            let result = result.map_err(Clone::clone);
            update(&this, cx, |this, cx| match changed {
                Ok((_, event)) => {
                    match &event {
                        Some(Event::Removed(workflow)) => {
                            this.drafts.forget(workflow);
                        }
                        Some(Event::Archived(run))
                            if this.open.as_ref() == Some(run) =>
                        {
                            this.open(None, cx);
                        }
                        _ => {}
                    }
                    if let Some(event) = event {
                        cx.emit(event);
                    }
                    this.read_list(cx);
                    this.read_runs_again(cx);
                }
                Err(error) => cx.emit(Event::Failed { what, error }),
            });
            // Who does not wait for the result has dropped the receiver. That is no error.
            if sender.send(result).is_err() {
                tracing::trace!("nobody waits for the result of {operation}");
            }
        })
        .detach();
        cx.background_spawn(async move {
            // The window is gone, so nobody is told.
            receiver.await.unwrap_or(Err(Error::Ending))
        })
    }
}

/// Changes the state from a background task, unless the window was closed meanwhile.
pub(crate) fn update(
    this: &gpui_kit::WeakEntity<Workflows>,
    cx: &mut gpui_kit::AsyncApp,
    change: impl FnOnce(&mut Workflows, &mut Context<Workflows>),
) {
    let told = this.update(cx, |this, cx| {
        change(this, cx);
        cx.notify();
    });
    if told.is_err() {
        tracing::trace!("workflows were read after the window was closed");
    }
}

/// What was read, once its problems were told.
pub(crate) fn told<T>(
    what: &'static str,
    failed: &'static str,
    read: Result<Listing<T, Error>, Error>,
    cx: &mut Context<Workflows>,
) -> Loadable<Vec<T>, Error> {
    match read {
        Ok(Listing { items, problems }) => {
            for error in problems {
                cx.emit(Event::Incomplete { what, error });
            }
            Loadable::Ready(items)
        }
        Err(error) => {
            let told = error.clone();
            cx.emit(Event::Failed {
                what: failed,
                error: told,
            });
            Loadable::Failed(error)
        }
    }
}

//! Workflows: their editor, their start, and the runs as they go on.

use std::time::Duration;

use domain::{
    BackendError, BusyRun, Listing, NewRun, ProjectId, Result, Run, RunId, State,
    WorkflowId, WorkspaceId, WorktreeId,
};
use gpui_kit::{AppContext, Context, Task};
use serde_json::{Value, json};

use crate::changes::HOOKS;
use crate::data::{EditorTab, Leaving, Loadable, TabKind, View};
use crate::definition::{StepKey, WorkflowChange, WorkflowDraft, empty, input_from};
use crate::loading::{Slot, observe, observe_within};
use crate::{AppState, NoticeLevel, update};

/// Events of runs can come many times in a second, this long they are gathered.
const GATHER: Duration = Duration::from_millis(200);

/// How often the runs are read while one goes on, or its time would stand while an agent thinks.
const TICK: Duration = Duration::from_secs(1);

/// The pause after a change before the workflow is checked.
const CHECK_DELAY: Duration = Duration::from_millis(400);

/// The user wants to start a workflow and has to say with what, and to agree to its price.
#[derive(Clone, Debug)]
pub struct StartAsked(pub WorkflowId);

/// How the runs are read again while they go on.
#[derive(Default)]
pub(crate) struct RunReads {
    is_under_way: bool,
    /// Something has changed since the read under way has begun.
    again: bool,
    gathering: Option<Task<()>>,
    /// Waiting for the next look at the time of a run. There is none when nothing runs.
    ticker: Option<Task<()>>,
}

impl AppState {
    // The page of a workflow

    pub fn open_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.note("open workflow", &workflow);
        self.show_workflow(workflow, cx);
        self.changed(cx);
    }

    /// Prepares a run over the project of the workflow, over that the user is in, or else over the first
    /// one.
    pub(crate) fn show_workflow(
        &mut self,
        workflow: WorkflowId,
        cx: &mut Context<Self>,
    ) {
        let is_known = |id: &&ProjectId| {
            self.data.find_project(id).is_some_and(|it| !it.archived)
        };
        let of_workflow = self.data.find_workflow(&workflow);
        let of_workflow = of_workflow.and_then(|it| it.project.as_ref());
        let project = of_workflow
            .or(self.data.project.as_ref().filter(is_known))
            .or(self.data.run_project.as_ref().filter(is_known))
            .cloned()
            .or_else(|| {
                let mut projects = self.data.projects.items().iter();
                projects.find(|it| !it.archived).map(|it| it.id.clone())
            });
        if self.data.run_project != project {
            self.data.run_worktree = None;
            self.data.run_project = project;
        }
        self.set_view(View::Workflow(workflow));
        self.set_run(self.last_run(), cx);
        if self.data.run_worktree.is_none() {
            self.data.run_worktree = self.default_worktree();
        }
    }

    /// The run of the open workflow over the selected project that is not archived.
    fn last_run(&self) -> Option<RunId> {
        let View::Workflow(workflow) = &self.data.view else {
            return None;
        };
        let runs = self.data.runs_of(self.data.run_project.as_ref()?);
        let run = runs
            .into_iter()
            .find(|run| !run.archived && run.workflow.id == *workflow);
        run.map(|run| run.id.clone())
    }

    fn default_worktree(&self) -> Option<WorktreeId> {
        let worktrees = self.data.worktrees_of(self.data.run_project.as_ref()?);
        let worktree = worktrees.into_iter().find(|it| !it.missing);
        worktree.map(|it| it.id.clone())
    }

    pub fn select_run_project(
        &mut self,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) {
        self.note("select project of the run", &project);
        self.data.run_project = Some(project);
        self.data.run_worktree = self.default_worktree();
        self.set_run(self.last_run(), cx);
        self.changed(cx);
    }

    /// `None` is the main folder of the workspace.
    pub fn select_run_worktree(
        &mut self,
        worktree: Option<WorktreeId>,
        cx: &mut Context<Self>,
    ) {
        self.note("select worktree of the run", format!("{worktree:?}"));
        self.data.run_worktree = worktree;
        self.changed(cx);
    }

    pub fn open_run(&mut self, id: RunId, cx: &mut Context<Self>) {
        self.note("open run", &id);
        let Some(run) = self.data.find_run(&id).cloned() else {
            tracing::error!(run = id.as_str(), "the opened run is not loaded");
            Self::show(
                NoticeLevel::Error,
                "The run cannot be opened",
                format!("The run {id} is not loaded"),
                cx,
            );
            return;
        };
        self.set_view(View::Workflow(run.workflow.id.clone()));
        self.data.run_project = Some(run.project);
        self.data.run_worktree = run.worktree;
        self.set_run(Some(id), cx);
        self.changed(cx);
    }

    /// The run that the page shows. Only this one is read whole.
    fn set_run(&mut self, run: Option<RunId>, cx: &mut Context<Self>) {
        let is_same = self.data.run == run;
        self.data.run = run;
        if !is_same || self.data.whole_run.error().is_some() {
            self.data.whole_run = Loadable::Loading;
            self.reload(Slot::Run, cx);
        }
    }

    // Runs

    /// Asks the user with what the workflow is to start. Each start in the window begins here, so that
    /// nobody pays without having seen the price.
    pub fn ask_to_start(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.note("ask to start a workflow", &workflow);
        self.show_workflow(workflow.clone(), cx);
        self.changed(cx);
        cx.emit(StartAsked(workflow));
    }

    /// Starts the workflow over the selected project and worktree. The user has agreed to pay
    /// `max_cost_usd` for it. What it is given is private, so the log does not have it.
    pub fn start_run(
        &mut self,
        workflow: WorkflowId,
        input: Option<Value>,
        max_cost_usd: f64,
        cx: &mut Context<Self>,
    ) -> Task<Result<RunId>> {
        let Some(project) = self.data.run_project.clone() else {
            return self.nothing_selected(cx);
        };
        let new = NewRun {
            workflow: workflow.clone(),
            project,
            worktree: self.data.run_worktree.clone(),
            input,
            max_cost_usd,
        };
        let params = format!(
            "{workflow} over {}, worktree {:?}, for {max_cost_usd} USD at most",
            new.project, new.worktree
        );
        self.note("start run", &params);
        // The first one waits for the environment of the shell.
        self.change_within(
            HOOKS,
            "The workflow was not started",
            "start_run",
            params,
            move |backend| backend.start_run(&new),
            move |this, run, cx| {
                if this.data.view == View::Workflow(workflow) {
                    this.set_run(Some(run), cx);
                }
                this.reload(Slot::Runs, cx);
            },
            cx,
        )
    }

    pub fn stop_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.note("stop run", &run);
        self.change(
            "The run was not stopped",
            "stop_run",
            run.to_string(),
            move |backend| backend.stop_run(&run),
            |this, (), cx| this.reload(Slot::Runs, cx),
            cx,
        )
        .detach();
    }

    pub fn archive_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.note("archive run", &run);
        self.change(
            "The run was not archived",
            "archive_run",
            run.to_string(),
            {
                let run = run.clone();
                move |backend| backend.archive_run(&run)
            },
            move |this, (), cx| {
                if this.data.run == Some(run) {
                    this.set_run(None, cx);
                }
                this.reload(Slot::Runs, cx);
            },
            cx,
        )
        .detach();
    }

    /// A run of any workspace has another state. The list is read once for all that comes in a while.
    pub(crate) fn on_run_changed(
        &mut self,
        workspace: &WorkspaceId,
        cx: &mut Context<Self>,
    ) {
        let shown = self.data.workspace.as_ref().map(|it| &it.id);
        if shown == Some(workspace) {
            self.gather_runs(cx);
        }
    }

    fn gather_runs(&mut self, cx: &mut Context<Self>) {
        if self.run_reads.gathering.is_some() {
            return;
        }
        self.run_reads.gathering = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GATHER).await;
            update(&this, cx, |this, cx| {
                this.run_reads.gathering = None;
                this.read_runs(cx);
            });
        }));
    }

    /// Reads them once more, after the read under way if there is one: with a slow one there would be no
    /// end otherwise.
    fn read_runs(&mut self, cx: &mut Context<Self>) {
        if self.run_reads.is_under_way {
            self.run_reads.again = true;
        } else {
            self.load_runs(true, cx);
        }
    }

    /// `is_quiet` is for those that are read again and again.
    pub(crate) fn load_runs(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let Some(id) = self.data.workspace.as_ref().map(|it| it.id.clone()) else {
            return;
        };
        self.run_reads.is_under_way = true;
        let done = |this: &mut Self,
                    result: Result<Listing<Run>>,
                    cx: &mut Context<Self>| {
            let runs = result.map(|listing| {
                this.report_partial("runs", &listing.problems, cx);
                listing.items
            });
            this.data.runs = this.loadable("runs", runs, cx);
            this.run_reads.is_under_way = false;
            if std::mem::take(&mut this.run_reads.again) {
                this.gather_runs(cx);
            }
            this.tick(cx);
            // Nothing more happens to one that has ended.
            let is_open_ended = match &this.data.whole_run {
                Loadable::Ready(whole) => whole.state != State::Running,
                Loadable::Loading => false,
                // It was told, the user can try again.
                Loadable::Failed(_) => true,
            };
            if !is_open_ended {
                this.load_run(true, cx);
            }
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

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.run_reads.ticker = self.data.running_run().is_some().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TICK).await;
                update(&this, cx, super::AppState::read_runs);
            })
        });
    }

    /// The open run with its outputs, tokens and tools.
    pub(crate) fn load_run(&mut self, is_quiet: bool, cx: &mut Context<Self>) {
        let Some(id) = self.data.run.clone() else {
            return;
        };
        let asked = id.clone();
        self.load(
            Slot::Run,
            "run",
            id.to_string(),
            is_quiet,
            move |backend| backend.run(&id),
            move |this, result, cx| {
                if this.data.run == Some(asked) {
                    this.data.whole_run = this.loadable("run", result, cx);
                }
            },
            cx,
        );
    }

    /// A run of any workspace is over. It is read to say how.
    pub(crate) fn on_run_ended(
        &mut self,
        workspace: WorkspaceId,
        run: RunId,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend();
        let reading = cx.background_spawn(async move {
            observe(backend.as_ref(), "run", run.as_str(), true, |it| {
                it.run(&run)
            })
        });
        cx.spawn(async move |this, cx| {
            // `observe` has written a failure down, and the list shows the run.
            if let Ok(run) = reading.await {
                update(&this, cx, |this, cx| {
                    this.report_ended_run(&workspace, &run, cx);
                });
            }
        })
        .detach();
    }

    /// Who looks at the run sees it there.
    fn report_ended_run(
        &mut self,
        workspace: &WorkspaceId,
        run: &Run,
        cx: &mut Context<Self>,
    ) {
        let shown = self.data.workspace.as_ref().map(|it| &it.id);
        let is_in_sight = shown == Some(workspace)
            && self.data.view == View::Workflow(run.workflow.id.clone())
            && self.data.run.as_ref() == Some(&run.id)
            && self.data.tab.is_none();
        let name = &run.workflow.name;
        let (level, title, message) = match run.failure() {
            Some((step, error)) => {
                tracing::error!(
                    target: "aigent::run", run = run.id.as_str(), project = run.project.as_str(),
                    step = step.name, error, "the workflow {name} failed"
                );
                let message = format!("{}: {error}", step.name);
                (NoticeLevel::Error, format!("{name} failed"), message)
            }
            None if run.state == State::Done => {
                let message = run.workflow.result.clone();
                (NoticeLevel::Success, format!("{name} is done"), message)
            }
            // The user has stopped it.
            None => return,
        };
        if !is_in_sight {
            Self::show(level, &title, message, cx);
        }
    }

    /// The runs that it ends, but for those the user has given up. They cannot go on later, and what
    /// they have cost is paid.
    pub(crate) fn runs_ended_by(&self, leaving: &Leaving) -> Vec<BusyRun> {
        let mut runs = match leaving {
            Leaving::Window | Leaving::RemovedWorkspace(_) => {
                self.backend.busy_runs()
            }
            // They go on when the window shows something else. A worktree where one goes on is not
            // removed at all.
            Leaving::Tab(_)
            | Leaving::Terminal(_)
            | Leaving::Workspace(_)
            | Leaving::RemovedWorktree(_) => return Vec::new(),
        };
        if let Leaving::RemovedWorkspace(id) = leaving {
            runs.retain(|it| it.workspace == *id);
        }
        runs.retain(|it| !self.given_up_runs.contains(&it.run));
        runs
    }

    // The editor

    pub fn new_workflow(&mut self, cx: &mut Context<Self>) {
        self.note("new workflow", "");
        self.open_draft(None, None, Some(empty()), cx);
    }

    /// Opens the workflow in the editor, or shows its tab when it is there already.
    pub fn edit_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.note("edit workflow", &workflow);
        let mut drafts = self.data.workflow_drafts.iter();
        let open = drafts.find(|(_, it)| it.workflow.as_ref() == Some(&workflow));
        if let Some(number) = open.map(|(number, _)| *number) {
            let tabs = self.data.tabs.iter();
            let mut tabs = tabs.filter(|it| it.kind == TabKind::Workflow(number));
            if let Some(tab) = tabs.next().cloned() {
                return self.select(&tab, cx);
            }
        }
        let known = self.data.find_workflow(&workflow);
        let project = known.and_then(|it| it.project.clone());
        let number = self.open_draft(Some(workflow.clone()), project, None, cx);
        self.load_draft(number, workflow, |definition| definition, cx);
    }

    /// Opens a new workflow that begins as this one.
    pub fn copy_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.note("copy workflow", &workflow);
        let known = self.data.find_workflow(&workflow);
        let project = known.and_then(|it| it.project.clone());
        let number = self.open_draft(None, project, None, cx);
        let copy = |mut definition: Value| {
            let name = definition["name"].as_str().unwrap_or_default();
            definition["name"] = json!(format!("{name} copy"));
            definition
        };
        self.load_draft(number, workflow, copy, cx);
    }

    /// Its runs stay. A draft of it that is open becomes a new workflow, so nothing written is lost.
    pub fn remove_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.note("remove workflow", &workflow);
        self.change(
            "The workflow was not removed",
            "remove_workflow",
            workflow.to_string(),
            {
                let workflow = workflow.clone();
                move |backend| backend.remove_workflow(&workflow)
            },
            move |this, (), cx| {
                for draft in this.data.workflow_drafts.values_mut() {
                    if draft.workflow.as_ref() == Some(&workflow) {
                        draft.workflow = None;
                        draft.saved = Value::Null;
                    }
                }
                if this.data.view == View::Workflow(workflow) {
                    this.set_view(View::Overview);
                    this.set_run(None, cx);
                }
                this.reload(Slot::Workflows, cx);
            },
            cx,
        )
        .detach();
    }

    /// Opens a tab with a draft, which begins with `definition` or waits for it.
    fn open_draft(
        &mut self,
        workflow: Option<WorkflowId>,
        project: Option<ProjectId>,
        definition: Option<Value>,
        cx: &mut Context<Self>,
    ) -> u32 {
        let last = self.data.workflow_drafts.keys().max();
        let number = last.map_or(0, |last| last + 1);
        let Some(workspace) = self.data.workspace.clone() else {
            self.nothing_selected::<()>(cx).detach();
            return number;
        };
        let mut draft = WorkflowDraft::new(workspace.id, workflow, project);
        if let Some(definition) = definition {
            draft.begin(definition);
        }
        self.data.workflow_drafts.insert(number, draft);
        let tab = EditorTab {
            cwd: workspace.cwd,
            path: String::new(),
            kind: TabKind::Workflow(number),
        };
        if self.data.bricks.ready().is_none() {
            self.reload(Slot::Bricks, cx);
        }
        self.show_file(tab, None, cx);
        number
    }

    fn load_draft(
        &mut self,
        number: u32,
        workflow: WorkflowId,
        change: impl FnOnce(Value) -> Value + 'static,
        cx: &mut Context<Self>,
    ) {
        const OPERATION: &str = "workflow_definition";
        let backend = self.backend();
        let reading = cx.background_spawn(async move {
            observe(
                backend.as_ref(),
                OPERATION,
                workflow.as_str(),
                false,
                |it| it.workflow_definition(&workflow),
            )
        });
        let loading = cx.spawn(async move |this, cx| {
            let read = reading.await.map(change);
            update(&this, cx, |this, cx| {
                let read = this.loadable(OPERATION, read, cx);
                if let Some(draft) = this.data.workflow_drafts.get_mut(&number) {
                    match read {
                        Loadable::Ready(definition) => draft.begin(definition),
                        read => draft.definition = read,
                    }
                }
                this.check_draft(number, None, cx);
                this.changed(cx);
            });
        });
        if let Some(draft) = self.data.workflow_drafts.get_mut(&number) {
            draft.loading = Some(loading);
        }
    }

    /// Changes the workflow in the editor and checks it a while after. What is typed into a field is not
    /// noted, as in a file.
    pub fn change_workflow(
        &mut self,
        number: u32,
        change: WorkflowChange,
        cx: &mut Context<Self>,
    ) {
        match &change {
            WorkflowChange::AddStep(brick) => self.note("add step", brick),
            WorkflowChange::RemoveStep(step) => {
                self.note("remove step", format!("{step:?}"));
            }
            WorkflowChange::MoveStep { step, is_up } => {
                self.note("move step", format!("{step:?}, up: {is_up}"));
            }
            WorkflowChange::Set(..) | WorkflowChange::SetStep(..) => {}
        }
        let Some(draft) = self.data.workflow_drafts.get_mut(&number) else {
            return;
        };
        if draft.change(change) {
            self.check_draft(number, Some(CHECK_DELAY), cx);
            self.changed(cx);
        }
    }

    /// What is written in a field cannot be put into the definition, such as JSON without its end. Until
    /// it can, which `None` says, the workflow is not saved: it would have something else than is seen.
    pub fn set_unusable(
        &mut self,
        number: u32,
        step: StepKey,
        field: &'static str,
        why: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.data.workflow_drafts.get_mut(&number) else {
            return;
        };
        let before = match why.map(str::to_string) {
            Some(why) => draft.unusable.insert((step, field), why),
            None => draft.unusable.remove(&(step, field)),
        };
        if before.as_deref() != why {
            draft.revision += 1;
            self.changed(cx);
        }
    }

    /// Says what is wrong with the draft, after a pause if it is still being changed.
    pub(crate) fn check_draft(
        &mut self,
        number: u32,
        pause: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend();
        let Some(draft) = self.data.workflow_drafts.get_mut(&number) else {
            return;
        };
        let Some(definition) = draft.definition.ready().cloned() else {
            return;
        };
        let (workspace, project) = (draft.workspace.clone(), draft.project.clone());
        // A new one takes the place of the last, whose answer would be old.
        draft.checking = Some(cx.spawn(async move |this, cx| {
            if let Some(pause) = pause {
                cx.background_executor().timer(pause).await;
            }
            let checking = cx.background_spawn(async move {
                let backend = backend.as_ref();
                observe(backend, "check_workflow", "", true, |it| {
                    let problems = it.check_workflow(
                        &workspace,
                        project.as_ref(),
                        &definition,
                    )?;
                    Ok((problems, it.workflow_joints(&definition)?))
                })
            });
            let checked = checking.await;
            update(&this, cx, |this, cx| {
                match checked {
                    Ok((problems, joints)) => {
                        let drafts = &mut this.data.workflow_drafts;
                        if let Some(draft) = drafts.get_mut(&number) {
                            draft.problems = Some(problems);
                            draft.joints = joints;
                        }
                    }
                    Err(error) => {
                        this.report("The workflow cannot be checked", &error, cx);
                    }
                }
                this.changed(cx);
            });
        }));
    }

    /// A schema can be another, so what fits can be too.
    pub(crate) fn schemas_changed(&mut self, cx: &mut Context<Self>) {
        if self.data.workflow_drafts.is_empty() {
            return;
        }
        self.reload(Slot::Schemas, cx);
        if let Some((number, _)) = self.data.active_draft() {
            self.check_draft(number, None, cx);
        }
    }

    /// Saves the draft. The answer is whether it is on the disk, `None` when there is nothing to save.
    pub(crate) fn save_workflow_draft(
        &mut self,
        number: u32,
        cx: &mut Context<Self>,
    ) -> Option<Task<bool>> {
        let draft = self.data.workflow_drafts.get_mut(&number)?;
        let definition = draft.definition.ready()?.clone();
        if draft.is_saving {
            return None;
        }
        if let Some(why) = draft.unusable.values().next().cloned() {
            let title = format!("{} was not saved", draft.name());
            Self::show(NoticeLevel::Warning, &title, why, cx);
            return Some(Task::ready(false));
        }
        draft.is_saving = true;
        let (workspace, project) = (draft.workspace.clone(), draft.project.clone());
        let workflow = draft.workflow.clone();
        let params = format!("{workflow:?}");
        let saved = definition.clone();
        let saving = self.change(
            "The workflow was not saved",
            "save_workflow",
            params,
            move |backend| {
                let (project, workflow) = (project.as_ref(), workflow.as_ref());
                backend.save_workflow(&workspace, project, workflow, &definition)
            },
            move |this, id, cx| {
                if let Some(draft) = this.data.workflow_drafts.get_mut(&number) {
                    draft.workflow = Some(id);
                    draft.saved = saved;
                }
                this.reload(Slot::Workflows, cx);
            },
            cx,
        );
        self.changed(cx);
        Some(cx.spawn(async move |this, cx| {
            let is_saved = saving.await.is_ok();
            update(&this, cx, |this, cx| {
                if let Some(draft) = this.data.workflow_drafts.get_mut(&number) {
                    draft.is_saving = false;
                }
                this.changed(cx);
            });
            is_saved
        }))
    }

    /// Carries out one step that costs nothing. The input and the answer are private, so the log has only
    /// that it was tried.
    pub fn try_step(
        &mut self,
        number: u32,
        step: StepKey,
        input: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        self.note("try step", format!("{step:?}"));
        let backend = self.backend();
        let Some(draft) = self.data.workflow_drafts.get_mut(&number) else {
            return;
        };
        let Some(tried) = draft.step(step).cloned() else {
            return;
        };
        let (workspace, project) = (draft.workspace.clone(), draft.project.clone());
        let trying = cx.background_spawn(async move {
            let brick = tried["brick"].as_str().unwrap_or_default().to_string();
            // It takes as long as the server does.
            observe_within(
                HOOKS,
                backend.as_ref(),
                "try_step",
                &brick,
                false,
                |it| {
                    it.try_step(&workspace, project.as_ref(), &tried, input.as_ref())
                },
            )
        });
        draft.trial = Some((step, Loadable::Loading));
        draft.trying = Some(cx.spawn(async move |this, cx| {
            let tried = trying.await;
            update(&this, cx, |this, cx| {
                let drafts = &mut this.data.workflow_drafts;
                if let Some(draft) = drafts.get_mut(&number)
                    && draft.trial.is_some()
                {
                    let tried = match tried {
                        Ok(trial) => Loadable::Ready(trial),
                        Err(error) => Loadable::Failed(error),
                    };
                    draft.trial = Some((step, tried));
                }
                this.changed(cx);
            });
        }));
        self.changed(cx);
    }

    /// What the step would have taken from the last run of the workflow that has it.
    pub fn last_input(
        &mut self,
        number: u32,
        step: StepKey,
        cx: &mut Context<Self>,
    ) -> Task<Result<Value>> {
        self.note("take the input from the last run", format!("{step:?}"));
        let draft = self.data.workflow_drafts.get(&number);
        let found = draft.and_then(|draft| {
            let step = draft.step(step)?.clone();
            let schema = self.data.find_schema(step["input"].as_str()?)?.clone();
            let runs = self.data.runs.items().iter();
            let runs = runs.filter(|it| {
                draft.workflow.as_ref() == Some(&it.workflow.id)
                    && it.state != State::Running
            });
            let runs: Vec<_> = runs.map(|it| it.id.clone()).take(TRIED).collect();
            Some((step, schema, runs))
        });
        let backend = self.backend();
        cx.background_spawn(async move {
            let (step, schema, runs) = found.ok_or_else(nothing_there)?;
            for id in runs {
                let run =
                    observe(backend.as_ref(), "run", id.as_str(), true, |it| {
                        it.run(&id)
                    })?;
                if let Some(input) = input_from(&run, &step, &schema) {
                    return Ok(input);
                }
            }
            Err(nothing_there())
        })
    }
}

/// In how many of the last runs an input is looked for.
const TRIED: usize = 5;

fn nothing_there() -> BackendError {
    BackendError::refused("No run of this workflow has got to this step yet")
}

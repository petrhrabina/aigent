//! What the window decides about workflows: which is open, over what it runs next, and what the user is
//! told of the runs.

use std::sync::Arc;

use gpui_kit::{App, Context, Entity, Task};
use loadable::Loadable;
use page::Scope;
use project::ProjectId;
use serde_json::Value;
use workflow::{
    BusyRun, Draft, Error, Event, NewRun, Run, RunId, State, Workflow, WorkflowId,
    Workflows,
};
use workspace::{Workspace, WorkspaceId};
use worktree::WorktreeId;

use crate::data::{Desk, EditorTab, Leaving, TabKind, View};
use crate::{NoticeLevel, WindowState};

/// The user wants to start a workflow and has to say with what, and to agree to its price.
#[derive(Clone, Debug)]
pub struct StartAsked(pub WorkflowId);

impl WindowState {
    /// Draws the workflows with their runs, and tells how those have ended.
    pub(crate) fn follow_workflows(
        workflows: &Entity<Workflows>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(workflows, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(workflows, |this, _, event, cx| match event {
            Event::Started { workflow, run } => {
                this.change_pages_of(workflow, cx, |desk| {
                    desk.run = Some(run.clone());
                });
            }
            Event::Ended { workspace, run } => {
                this.report_ended_run(workspace, run, cx);
            }
            Event::Removed(workflow) => {
                this.change_pages_of(workflow, cx, |desk| {
                    desk.set_view(View::Overview);
                    desk.run = None;
                });
                this.changed(cx);
            }
            Event::Archived(run) => {
                for desk in this.data.desks_mut() {
                    desk.run.take_if(|it| it == run);
                }
            }
            Event::Unusable { name, why } => {
                let title = format!("{name} was not saved");
                Self::show(NoticeLevel::Warning, &title, why.clone(), cx);
            }
            Event::Incomplete { what, error } => this.report_once(what, error, cx),
            Event::Failed { what, error } => this.report(what, error, cx),
        })
        .detach();
    }

    /// Changes what is open where the page of the workflow is, in sight or not.
    fn change_pages_of(
        &mut self,
        workflow: &WorkflowId,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Desk),
    ) {
        let view = View::Workflow(workflow.clone());
        for desk in self.data.desks_mut().filter(|it| it.view == view) {
            change(desk);
        }
        self.set_run(self.data.run.clone(), cx);
    }

    /// The window shows another workspace, with the run that was open there.
    pub(crate) fn show_workflows(&self, cx: &mut Context<Self>) {
        let workspace = self.data.workspace.as_ref().map(|it| it.owner().clone());
        let run = self.data.run.clone();
        if let Some(workflows) = &self.workflows {
            workflows.update(cx, |it, cx| {
                it.show(workspace, cx);
                it.open(run, cx);
            });
        }
    }

    // What there is

    /// The workflows with their runs and drafts. `None` when the window cannot run any.
    #[must_use]
    pub fn workflows(&self) -> Option<&Entity<Workflows>> {
        self.workflows.as_ref()
    }

    /// Whether there is a workspace whose workflows can be seen.
    #[must_use]
    pub fn offers_workflows(&self) -> bool {
        self.workflows.is_some() && self.data.workspace.is_some()
    }

    fn read_workflows<'a>(&self, cx: &'a App) -> Option<&'a Workflows> {
        Some(self.workflows.as_ref()?.read(cx))
    }

    /// The runs of the workspace, `None` when the window cannot run any workflow.
    #[must_use]
    pub fn runs<'a>(&self, cx: &'a App) -> Option<&'a Loadable<Vec<Run>, Error>> {
        self.read_workflows(cx).map(Workflows::runs)
    }

    /// The button "Retry" of an error.
    pub fn retry_workflows(&mut self, cx: &mut Context<Self>) {
        if let Some(workflows) = &self.workflows {
            workflows.update(cx, Workflows::retry);
        }
    }

    /// The id of the run that is open on the page of its workflow.
    #[must_use]
    pub fn open_run_id<'a>(&self, cx: &'a App) -> Option<&'a RunId> {
        self.read_workflows(cx)?.open_id()
    }

    /// The runs of the project, the newest first.
    #[must_use]
    pub fn runs_of<'a>(&self, project: &ProjectId, cx: &'a App) -> Vec<&'a Run> {
        let workflows = self.read_workflows(cx);
        workflows.map_or_default(|it| it.runs_of(project))
    }

    /// One that goes on.
    #[must_use]
    pub fn running_run<'a>(&self, cx: &'a App) -> Option<&'a Run> {
        self.read_workflows(cx)?.running()
    }

    /// The run with this id, when it is of the workspace.
    #[must_use]
    pub fn find_run<'a>(&self, id: &RunId, cx: &'a App) -> Option<&'a Run> {
        self.read_workflows(cx)?.find_run(id)
    }

    /// The run that is open, whole once it is read.
    #[must_use]
    pub fn shown_run<'a>(&self, cx: &'a App) -> Option<&'a Run> {
        self.read_workflows(cx)?.open_run()
    }

    /// The workflow with this id, when it is of the workspace.
    #[must_use]
    pub fn find_workflow<'a>(
        &self,
        id: &WorkflowId,
        cx: &'a App,
    ) -> Option<&'a Arc<Workflow>> {
        self.read_workflows(cx)?.find(id)
    }

    /// The workflow in the editor of the tab with this number.
    #[must_use]
    pub fn draft<'a>(&self, number: u32, cx: &'a App) -> Option<&'a Draft> {
        self.read_workflows(cx)?.draft(number)
    }

    /// The workflow in the editor that is selected, with the number of its draft.
    #[must_use]
    pub fn active_draft<'a>(&self, cx: &'a App) -> Option<(u32, &'a Draft)> {
        match self.data.active_tab()?.kind {
            TabKind::Workflow(number) => {
                self.draft(number, cx).map(|it| (number, it))
            }
            _ => None,
        }
    }

    /// Whether some workflow is written and nowhere else.
    pub(crate) fn has_unsaved_draft(&self, cx: &App) -> bool {
        let workflows = self.read_workflows(cx);
        workflows.is_some_and(|it| it.drafts().any(Draft::is_unsaved))
    }

    /// For the journal.
    pub(crate) fn workflows_snapshot(&self, cx: &App) -> Value {
        let Some(workflows) = self.read_workflows(cx) else {
            return Value::Null;
        };
        let drafts = workflows
            .drafts()
            .map(|it| format!("{:?}, unsaved: {}", it.workflow, it.is_unsaved()));
        serde_json::json!({
            "list": workflows.list().summary(),
            "runs": workflows.runs().summary(),
            "run": workflows.open_id().map(RunId::as_str),
            "whole": workflows.whole().status(),
            "drafts": drafts.collect::<Vec<_>>(),
        })
    }

    // The page of a workflow

    /// Shows the page of a workflow.
    pub fn open_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.note("open workflow", &workflow);
        self.show_workflow(workflow, cx);
        self.changed(cx);
    }

    /// Prepares a run over the project of the workflow, over that whose page is open, or else over the first
    /// one.
    pub(crate) fn show_workflow(
        &mut self,
        workflow: WorkflowId,
        cx: &mut Context<Self>,
    ) {
        let is_known = |id: &&ProjectId| {
            self.find_project(id, cx).is_some_and(|it| !it.archived)
        };
        let of_workflow = self.find_workflow(&workflow, cx);
        let of_workflow = of_workflow.and_then(|it| it.project.as_ref());
        let of_page = match &self.data.view {
            View::Page {
                scope: Scope::Project(project),
                ..
            } => Some(project),
            _ => None,
        };
        let project = of_workflow
            .or(of_page.filter(is_known))
            .or(self.data.run_project.as_ref().filter(is_known))
            .cloned()
            .or_else(|| {
                let mut projects = self.projects(cx).items().iter();
                projects.find(|it| !it.archived).map(|it| it.id.clone())
            });
        if self.data.run_project != project {
            self.data.run_worktree = None;
            self.data.run_project = project;
        }
        self.set_view(View::Workflow(workflow));
        self.set_run(self.last_run(cx), cx);
        if self.data.run_worktree.is_none() {
            self.data.run_worktree = self.default_worktree();
        }
    }

    /// The run of the open workflow over the selected project that is not archived.
    fn last_run(&self, cx: &App) -> Option<RunId> {
        let View::Workflow(workflow) = &self.data.view else {
            return None;
        };
        let runs = self.runs_of(self.data.run_project.as_ref()?, cx);
        let run = runs
            .into_iter()
            .find(|run| !run.archived && run.workflow.id == *workflow);
        run.map(|run| run.id.clone())
    }

    /// The folder of the tab that the run starts from.
    fn default_worktree(&self) -> Option<WorktreeId> {
        let workspace = self.data.workspace.as_ref();
        let worktree = workspace.filter(|it| it.is_worktree() && !it.missing)?;
        Some(WorktreeId::new(worktree.cwd.to_string_lossy()))
    }

    /// Says over which project the next run works.
    pub fn select_run_project(
        &mut self,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) {
        self.note("select project of the run", &project);
        self.data.run_project = Some(project);
        self.data.run_worktree = self.default_worktree();
        self.set_run(self.last_run(cx), cx);
        self.changed(cx);
    }

    /// `None` is the main folder of the repository.
    pub fn select_run_worktree(
        &mut self,
        worktree: Option<WorktreeId>,
        cx: &mut Context<Self>,
    ) {
        self.note("select worktree of the run", format!("{worktree:?}"));
        self.data.run_worktree = worktree;
        self.changed(cx);
    }

    /// Shows a run on the page of its workflow.
    pub fn open_run(&mut self, id: RunId, cx: &mut Context<Self>) {
        self.note("open run", &id);
        let Some(run) = self.find_run(&id, cx).cloned() else {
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

    /// The run that the page shows.
    fn set_run(&mut self, run: Option<RunId>, cx: &mut Context<Self>) {
        self.data.run.clone_from(&run);
        if let Some(workflows) = &self.workflows {
            workflows.update(cx, |it, cx| it.open(run, cx));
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
    /// `max_cost_usd` for it. `None` when there is nothing to start it over.
    pub fn start_run(
        &mut self,
        workflow: WorkflowId,
        input: Option<Value>,
        max_cost_usd: f64,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<RunId, Error>>> {
        let new = NewRun {
            workflow,
            project: self.data.run_project.clone()?,
            worktree: self.data.run_worktree.clone(),
            input,
            max_cost_usd,
        };
        let workflows = self.workflows.as_ref()?;
        Some(workflows.update(cx, |it, cx| it.start(new, cx)))
    }

    /// Who looks at the run sees it there.
    fn report_ended_run(
        &self,
        workspace: &WorkspaceId,
        run: &Run,
        cx: &mut Context<Self>,
    ) {
        let shown = self.data.workspace.as_ref().map(Workspace::owner);
        let open = self.read_workflows(cx).and_then(Workflows::open_id);
        let is_in_sight = shown == Some(workspace)
            && self.data.view == View::Workflow(run.workflow.id.clone())
            && open == Some(&run.id)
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
    pub(crate) fn runs_ended_by(&self, leaving: &Leaving, cx: &App) -> Vec<BusyRun> {
        let mut runs = match leaving {
            Leaving::Window | Leaving::RemovedWorkspace(_) => {
                let workflows = self.read_workflows(cx);
                workflows.map_or_default(Workflows::busy)
            }
            // A worktree where one goes on is not removed at all.
            Leaving::Tab(_) | Leaving::Terminal(_) | Leaving::RemovedWorktree(_) => {
                return Vec::new();
            }
        };
        if let Leaving::RemovedWorkspace(id) = leaving {
            // All are of repositories, so those in a worktree go on when only its tab goes.
            runs.retain(|it| it.workspace == *id);
        }
        runs.retain(|it| !self.given_up_runs.contains(&it.run));
        runs
    }

    // The editor, each draft is a tab

    /// Opens an empty workflow in the editor.
    pub fn new_workflow(&mut self, cx: &mut Context<Self>) {
        self.open_draft(cx, |workflows, workspace, cx| {
            workflows.begin(workspace, cx)
        });
    }

    /// Opens the workflow in the editor, or shows its tab when it is there already.
    pub fn edit_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        let open = self
            .read_workflows(cx)
            .and_then(|it| it.draft_of(&workflow))
            .and_then(|number| {
                let mut tabs = self.data.tabs.iter();
                tabs.find(|it| it.kind == TabKind::Workflow(number))
            });
        if let Some(tab) = open.cloned() {
            return self.select(&tab, cx);
        }
        self.open_draft(cx, |workflows, workspace, cx| {
            workflows.edit(workspace, workflow, cx)
        });
    }

    /// Opens a new workflow that begins as this one.
    pub fn copy_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.open_draft(cx, |workflows, workspace, cx| {
            workflows.copy(workspace, workflow, cx)
        });
    }

    /// Opens a tab with a draft that `begin` makes.
    fn open_draft(
        &mut self,
        cx: &mut Context<Self>,
        begin: impl FnOnce(&mut Workflows, WorkspaceId, &mut Context<Workflows>) -> u32,
    ) {
        let (Some(workspace), Some(workflows)) =
            (&self.data.workspace, &self.workflows)
        else {
            return;
        };
        let id = workspace.owner().clone();
        let number = workflows.update(cx, |it, cx| begin(it, id, cx));
        let tab = EditorTab {
            cwd: workspace.cwd.clone(),
            path: String::new(),
            kind: TabKind::Workflow(number),
        };
        self.show_file(tab, None, cx);
    }

    /// The editor of the draft came in sight.
    pub(crate) fn look_at_draft(&self, number: u32, cx: &mut Context<Self>) {
        if let Some(workflows) = &self.workflows {
            workflows.update(cx, |it, cx| {
                it.read_schemas(cx);
                it.check(number, cx);
            });
        }
    }

    /// A schema can be another, so what fits can be too.
    pub(crate) fn schemas_changed(&self, cx: &mut Context<Self>) {
        let active = self.active_draft(cx).map(|(number, _)| number);
        if let Some(workflows) = &self.workflows {
            workflows.update(cx, |it, cx| {
                it.read_schemas(cx);
                if let Some(number) = active {
                    it.check(number, cx);
                }
            });
        }
    }

    /// Saves the draft. The answer is whether it is on the disk, `None` when there is nothing to save.
    pub(crate) fn save_workflow(
        &self,
        number: u32,
        cx: &mut Context<Self>,
    ) -> Option<Task<bool>> {
        let workflows = self.workflows.as_ref()?;
        workflows.update(cx, |it, cx| it.save(number, cx))
    }

    /// Forgets the draft with its tab, `None` is all of them.
    pub(crate) fn close_draft(&self, number: Option<u32>, cx: &mut Context<Self>) {
        if let Some(workflows) = &self.workflows {
            workflows.update(cx, |it, cx| match number {
                Some(number) => it.close_draft(number, cx),
                None => it.close_drafts(cx),
            });
        }
    }
}

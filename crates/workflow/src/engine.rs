//! The engine of this process: starts and stops runs, and knows which of them this process carries out.

#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use claude_agent::Message;
use db::Database;
use parking_lot::{Condvar, Mutex};
use project::ProjectId;
use record::{Owner, Records};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;
use workspace::WorkspaceId;

use crate::{
    BusyRun, Error, Joint, NewRun, Problem, RunId, State, Trial, WorkflowId,
    agent::{Agent, ClaudeSource},
    brick::{Brick, Bricks, Plan, Work},
    check::{Checked, check, joints},
    definition::{Definition, StepDefinition},
    fetch::Fetch,
    run::Running,
    said,
    shape::Shape,
    shared::{Live, Shared, lock, waiting},
    stop::Stop,
    table::{RunRow, Table, WorkflowRow},
};

/// What was said in a run that ended before this is deleted. Its row stays, with the outputs, the
/// errors and the price.
const KEPT: Duration = Duration::from_hours(720);

/// Sums of prices are not exact.
const CENT: f64 = 0.01;

/// The folder for steps that have no other.
const EMPTY: &str = "empty";

/// What the engine works with.
pub struct Setup {
    /// Where the workflows and the runs are.
    pub database: Database,
    /// Where the outputs go, with the schemas of both.
    pub records: Records,
    /// Where a run can be.
    pub worktrees: worktree::LocalStore,
    /// Where the files are.
    pub folders: Folders,
    /// The Claude for the agents.
    pub claude: ClaudeSource,
    /// Gives the value of a variable of the environment.
    pub variables: Variables,
}

/// Where the files of workflows are.
#[derive(Clone, Debug)]
pub struct Folders {
    /// Those with the schemas.
    pub schemas: PathBuf,
    /// Those with the templates of pages.
    pub pages: PathBuf,
    /// Where each run has a folder of its own.
    pub runs: PathBuf,
}

/// Gives the value of a variable of the environment.
pub type Variables = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The engine of this process. Runs go on without it, until [`Engine::end`](crate::Engine::end).
pub struct LocalEngine {
    pub(crate) shared: Arc<Shared>,
    pub(crate) workspaces: workspace::LocalStore,
    pub(crate) projects: project::LocalStore,
    pub(crate) worktrees: worktree::LocalStore,
}

impl LocalEngine {
    /// Tells the runs that an earlier process left in the middle that they are over. None of them goes
    /// on, that would cost money nobody has agreed to.
    ///
    /// # Errors
    ///
    /// Fails when the schemas or the runs cannot be read.
    pub fn open(mut setup: Setup) -> Result<Self, Error> {
        let nobody: Variables = Box::new(|_| None);
        let agent = Agent {
            claude: setup.claude.clone(),
            records: setup.records.clone(),
            pages: setup.folders.pages.clone(),
        };
        let fetch = Fetch {
            variables: std::mem::replace(&mut setup.variables, nobody),
        };
        Self::with_bricks(vec![Box::new(agent), Box::new(fetch)], setup)
    }

    fn with_bricks(
        bricks: Vec<Box<dyn Brick>>,
        setup: Setup,
    ) -> Result<Self, Error> {
        let shared = Shared {
            table: Table(setup.database.clone()),
            records: setup.records,
            bricks: Bricks::new(bricks),
            schemas: setup.folders.schemas,
            runs: setup.folders.runs,
            changed: events::Sender::default(),
            live: Mutex::new(HashMap::new()),
            left: Condvar::new(),
            is_ending: AtomicBool::new(false),
        };
        let engine = Self {
            shared: Arc::new(shared),
            workspaces: workspace::LocalStore::new(setup.database.clone()),
            projects: project::LocalStore::new(setup.database),
            worktrees: setup.worktrees,
        };
        for problem in engine.load_schemas()? {
            tracing::warn!(%problem, "a schema of workflows has a problem");
        }
        engine.shared.interrupt_left()?;
        engine.clean();
        Ok(engine)
    }

    /// By the schemas as they were at the last check.
    pub(crate) fn joints_of(&self, definition: &Value) -> Vec<Joint> {
        joints(definition, |name| self.shared.records.schema(name))
    }

    pub(crate) fn busy_runs(&self) -> Vec<BusyRun> {
        let live = self.shared.live.lock();
        let busy = live.iter().map(|(run, live)| BusyRun {
            run: run.clone(),
            workspace: live.workspace.clone(),
            worktree: live.worktree.clone(),
            name: live.name.clone(),
        });
        busy.collect()
    }

    pub(crate) fn keep(
        &self,
        id: Option<&WorkflowId>,
        owner: &Owner,
        definition: &Value,
    ) -> Result<WorkflowId, Error> {
        let checked = self.can_run(definition, owner)?;
        let id = match id {
            Some(id) => self.shared.table.workflow(id)?.id,
            None => WorkflowId::new(Uuid::new_v4().to_string()),
        };
        self.shared.table.save_workflow(&WorkflowRow {
            id: id.clone(),
            owner: owner.clone(),
            name: checked.definition.name.trim().to_string(),
            definition: json_of(&checked.definition)?,
        })?;
        Ok(id)
    }

    pub(crate) fn begin(
        &self,
        start: &NewRun,
        cwd: PathBuf,
    ) -> Result<RunId, Error> {
        let shared = &self.shared;
        let row = shared.table.workflow(&start.workflow)?;
        let is_of_another = |it: &ProjectId| *it != start.project;
        if row.owner.project.as_ref().is_some_and(is_of_another) {
            return Err(Error::OfAnotherProject);
        }
        if !cwd.is_dir() {
            return Err(Error::NoFolder(cwd));
        }
        let owner = Owner {
            workspace: row.owner.workspace,
            project: Some(start.project.clone()),
        };
        let checked = self.can_run(&row.definition, &owner)?;
        if let Some(problem) = checked.problem_of_input(start.input.as_ref()) {
            return Err(Error::WrongInput(problem));
        }
        // It could have been changed since the user was told the price.
        let most = checked.definition.max_cost_usd();
        if most > start.max_cost_usd + CENT {
            return Err(Error::Dearer(most));
        }

        let mut live = shared.live.lock();
        if shared.is_ending() {
            return Err(Error::Ending);
        }
        let is_same =
            |it: &Live| it.workflow == start.workflow && it.project == start.project;
        if live.values().any(is_same) {
            return Err(Error::Running);
        }

        let id = RunId::new(Uuid::new_v4().to_string());
        let folder = shared.folder(&id);
        let lock = fs::create_dir_all(folder.join(EMPTY))
            .and_then(|()| lock(&folder))
            .map_err(|error| Error::NoRunFolder(Arc::new(error)))?;
        shared.table.add_run(&RunRow {
            id: id.clone(),
            workflow: start.workflow.clone(),
            workspace: owner.workspace.clone(),
            project: start.project.clone(),
            worktree: start.worktree.clone(),
            name: row.name.clone(),
            definition: json_of(&checked.definition)?,
            input: start.input.clone(),
            state: State::Running,
            started: SystemTime::now(),
            ended: None,
            is_archived: false,
            steps: checked.definition.steps.iter().map(waiting).collect(),
        })?;
        let stop = Stop::default();
        let entry = Live {
            workflow: start.workflow.clone(),
            workspace: owner.workspace.clone(),
            project: start.project.clone(),
            worktree: start.worktree.clone(),
            name: row.name,
            stop: stop.clone(),
        };
        live.insert(id.clone(), entry);
        drop(live);
        shared.tell(&owner.workspace);
        tracing::info!(run = %id, workflow = %start.workflow, "a run of a workflow begins");

        let running = Running {
            shared: shared.clone(),
            id: id.clone(),
            owner,
            cwd,
            empty: folder.join(EMPTY),
            folder,
            checked,
            input: start.input.clone(),
            stop,
            lock,
        };
        let spawned = thread::Builder::new()
            .name("workflow".into())
            .spawn(move || running.go());
        if let Err(error) = spawned {
            let why = "The run could not begin";
            shared.table.interrupt_run(&id, why, SystemTime::now())?;
            shared.forget(&id);
            return Err(Error::NotBegun(Arc::new(error)));
        }
        Ok(id)
    }

    pub(crate) fn ask_to_stop(&self, id: &RunId) -> Result<(), Error> {
        if let Some(live) = self.shared.live.lock().get(id) {
            live.stop.stop();
            return Ok(());
        }
        // It says when there is none.
        self.shared.table.run(id)?;
        Err(Error::Ended)
    }

    pub(crate) fn stop_all(&self, workspace: &WorkspaceId) {
        let live = self.shared.live.lock();
        for live in live.values().filter(|it| it.workspace == *workspace) {
            live.stop.stop();
        }
    }

    pub(crate) fn end_within(&self, limit: Duration) {
        let shared = &self.shared;
        let mut live = shared.live.lock();
        shared.is_ending.store(true, Ordering::Relaxed);
        for run in live.values() {
            run.stop.stop();
        }
        let waited =
            shared
                .left
                .wait_while_for(&mut live, |it| !it.is_empty(), limit);
        if waited.timed_out() {
            tracing::warn!(
                count = live.len(),
                "runs did not end with the application"
            );
        }
    }

    /// The messages of a step, in the order in which they came. The first is what Claude was asked.
    /// None when the step was no agent, or when it ended long ago.
    ///
    /// # Errors
    ///
    /// Fails when the file with the messages cannot be read.
    pub fn said(&self, run: &RunId, step: &str) -> Result<Vec<Message>, Error> {
        said::read(&self.shared.folder(run), step)
            .map_err(|error| Error::NotHeard(Arc::new(error)))
    }

    pub(crate) fn carry_out(
        &self,
        step: &Value,
        owner: &Owner,
        cwd: &Path,
        input: Option<Value>,
    ) -> Result<Trial, Error> {
        let refused = Error::WrongStep;
        let step = StepDefinition::deserialize(step)
            .map_err(|error| refused(error.to_string()))?;
        let found = self.shared.bricks.get(&step.brick);
        let (info, settings, brick) =
            found.ok_or_else(|| Error::NoBrick(step.brick.clone()))?;
        if info.is_paid {
            return Err(Error::Paid(step.brick));
        }
        if let Some(problem) = settings.problem(&step.settings) {
            return Err(refused(format!("The settings are not right: {problem}")));
        }
        self.load_schemas()?;
        let shape = |name: &str| {
            let schema = self.shared.records.schema(name);
            let schema = schema.ok_or_else(|| Error::NoSchema(name.to_string()))?;
            Shape::new(name, schema).map_err(refused)
        };
        let output = shape(&step.output)?;
        let taken = step.input.as_deref().map(shape).transpose()?;
        if let (Some(shape), Some(value)) = (&taken, &input)
            && let Some(problem) = shape.problem(value)
        {
            return Err(refused(format!("The input is not right: {problem}")));
        }
        let plan = Plan {
            settings: &step.settings,
            input: taken.as_ref(),
            output: &output,
            owner,
        };
        let cwd = cwd.to_path_buf();
        let work = Work::new(input, cwd.clone(), cwd, Stop::default(), |_| {});
        let (given, error) = match brick.run(&plan, &work) {
            Ok(given) => {
                let problem = output.problem(&given);
                (Some(given), problem)
            }
            Err(error) => (None, Some(error)),
        };
        Ok(Trial {
            output: given,
            error,
            content: work.content.into_inner(),
        })
    }

    /// Reads the schemas again, the user could have changed them. Returns what is wrong with them.
    pub(crate) fn load_schemas(&self) -> Result<Vec<record::Error>, Error> {
        let loaded = self.shared.records.load_schemas(&self.shared.schemas)?;
        Ok(loaded.problems)
    }

    pub(crate) fn checked(
        &self,
        definition: &Value,
        owner: &Owner,
    ) -> Result<Result<Checked, Vec<Problem>>, Error> {
        for problem in self.load_schemas()? {
            // It was told at the start, and what of it matters here is told by the check.
            tracing::debug!(%problem, "a schema of workflows has a problem");
        }
        let schema = |name: &str| self.shared.records.schema(name);
        Ok(check(definition, owner, &self.shared.bricks, schema))
    }

    fn can_run(&self, definition: &Value, owner: &Owner) -> Result<Checked, Error> {
        self.checked(definition, owner)?.map_err(Error::CannotRun)
    }

    /// Deletes what was said in old runs.
    fn clean(&self) {
        let shared = self.shared.clone();
        let cleaning = move || {
            let old = SystemTime::now().checked_sub(KEPT);
            let old = old.unwrap_or(SystemTime::UNIX_EPOCH);
            let runs = match shared.table.runs_ended_before(old) {
                Ok(runs) => runs,
                Err(error) => {
                    let error = &error as &dyn std::error::Error;
                    tracing::warn!(error, "old runs are not cleaned");
                    return;
                }
            };
            for run in runs {
                // Only a folder that the engine has made has such a name.
                let folder = shared.folder(&run);
                if Uuid::parse_str(run.as_str()).is_err() || !folder.is_dir() {
                    continue;
                }
                match fs::remove_dir_all(&folder) {
                    Ok(()) => {
                        tracing::info!(%run, "the messages of an old run are deleted");
                    }
                    Err(error) => {
                        tracing::warn!(%run, %error, "an old run is not cleaned");
                    }
                }
            }
        };
        let spawned = thread::Builder::new()
            .name("clean runs".into())
            .spawn(cleaning);
        if let Err(error) = spawned {
            tracing::warn!(%error, "old runs are not cleaned");
        }
    }
}

fn json_of(definition: &Definition) -> Result<Value, Error> {
    serde_json::to_value(definition)
        .map_err(|error| Error::NotWritten(Arc::new(error)))
}

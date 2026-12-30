//! The engine: starts and stops runs, and knows which of them this process carries out.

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
use domain::{
    BackendError, BrickInfo, BusyRun, Joint, ProjectId, Result, RunId, SchemaInfo,
    State, Trial, WorkflowId, WorkflowProblem, WorkspaceId, WorktreeId,
};
use parking_lot::{Condvar, Mutex};
use record::{Owner, Records};
use serde::Deserialize;
use serde_json::Value;
use store::{RunRow, Store, WorkflowRow};
use uuid::Uuid;

use crate::{
    agent::{Agent, ClaudeSource},
    brick::{Brick, Bricks, Plan, Work},
    check::{Checked, check, joints},
    definition::{Definition, Step},
    fetch::Fetch,
    run::Running,
    said,
    shape::Shape,
    shared::{Changed, Live, Shared, lock, waiting},
    stop::Stop,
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
    pub store: Store,
    /// Where the outputs go, with the schemas of both.
    pub records: Records,
    /// The folder of the schemas.
    pub schemas: PathBuf,
    /// The folder of the templates of pages.
    pub pages: PathBuf,
    /// The folder where each run has its own.
    pub runs: PathBuf,
    pub claude: ClaudeSource,
    /// Gives the value of a variable of the environment.
    pub variables: Variables,
    /// Is told of each change of a run, by the threads of the run. It only passes that on.
    pub changed: Changed,
    /// Is told once of the end of each run.
    pub ended: Changed,
}

/// Gives the value of a variable of the environment.
pub type Variables = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct Start {
    pub workflow: WorkflowId,
    pub project: ProjectId,
    pub worktree: Option<WorktreeId>,
    /// That of the worktree, or the main one.
    pub cwd: PathBuf,
    pub input: Option<Value>,
    /// The most that the user has agreed to pay for it.
    pub max_cost_usd: f64,
}

/// Runs go on without it, until [`Engine::end`].
pub struct Engine {
    shared: Arc<Shared>,
}

impl Engine {
    /// Tells the runs that an earlier process left in the middle that they are over. None of them goes
    /// on, that would cost money nobody has agreed to.
    ///
    /// # Errors
    ///
    /// Fails when the schemas or the runs cannot be read.
    pub fn open(setup: Setup) -> Result<Self> {
        let agent = Agent {
            claude: setup.claude,
            records: setup.records.clone(),
            pages: setup.pages,
        };
        let fetch = Fetch {
            variables: setup.variables,
        };
        Self::with_bricks(
            vec![Box::new(agent), Box::new(fetch)],
            (setup.store, setup.records),
            setup.schemas,
            setup.runs,
            [setup.changed, setup.ended],
        )
    }

    fn with_bricks(
        bricks: Vec<Box<dyn Brick>>,
        (store, records): (Store, Records),
        schemas: PathBuf,
        runs: PathBuf,
        [changed, ended]: [Changed; 2],
    ) -> Result<Self> {
        let shared = Shared {
            store,
            records,
            bricks: Bricks::new(bricks),
            schemas,
            runs,
            changed,
            ended,
            live: Mutex::new(HashMap::new()),
            left: Condvar::new(),
            is_ending: AtomicBool::new(false),
        };
        let engine = Self {
            shared: Arc::new(shared),
        };
        for problem in engine.load_schemas()? {
            tracing::warn!(%problem, "a schema of workflows has a problem");
        }
        engine.shared.interrupt_left()?;
        engine.clean();
        Ok(engine)
    }

    #[must_use]
    pub fn bricks(&self) -> Vec<BrickInfo> {
        self.shared.bricks.infos()
    }

    /// All that is wrong with a workflow, by the schemas and the pages as they are now.
    ///
    /// # Errors
    ///
    /// Fails when the schemas cannot be read. What is wrong with the definition is no error.
    pub fn check(
        &self,
        definition: &Value,
        owner: &Owner,
    ) -> Result<Vec<WorkflowProblem>> {
        Ok(self.checked(definition, owner)?.err().unwrap_or_default())
    }

    /// The schemas that a step can name, as their files are now.
    ///
    /// # Errors
    ///
    /// Fails when the folder of the schemas cannot be read.
    pub fn schemas(&self) -> Result<Vec<SchemaInfo>> {
        self.load_schemas()?;
        Ok(self.shared.records.known_schemas())
    }

    /// From which others each step of a definition can take its input, by the schemas as they were at
    /// the last check.
    #[must_use]
    pub fn joints(&self, definition: &Value) -> Vec<Joint> {
        joints(definition, |name| self.shared.records.schema(name))
    }

    /// The runs that this process carries out, of all workspaces.
    #[must_use]
    pub fn busy(&self) -> Vec<BusyRun> {
        let live = self.shared.live.lock();
        let busy = live.iter().map(|(run, live)| BusyRun {
            run: run.clone(),
            workspace: live.workspace.clone(),
            worktree: live.worktree.clone(),
            name: live.name.clone(),
        });
        busy.collect()
    }

    /// Keeps a workflow that can run, a new one or in place of `id`. A run that goes on is not changed
    /// by it.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when the workflow cannot run, [`domain::ErrorKind::NotFound`]
    /// when there is no workflow `id` or no such workspace.
    pub fn save(
        &self,
        id: Option<&WorkflowId>,
        owner: &Owner,
        definition: &Value,
    ) -> Result<WorkflowId> {
        let checked = self.can_run(definition, owner)?;
        let id = match id {
            Some(id) => self.shared.store.workflow(id)?.id,
            None => WorkflowId::new(Uuid::new_v4().to_string()),
        };
        self.shared.store.save_workflow(&WorkflowRow {
            id: id.clone(),
            owner: owner.clone(),
            name: checked.definition.name.trim().to_string(),
            definition: json_of(&checked.definition)?,
        })?;
        Ok(id)
    }

    /// Starts a run and does not wait for it. A workflow runs only once at a time in a project, so a
    /// second click does not pay for it again.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when the workflow runs in the project already, belongs to
    /// another one, cannot run, does not take the input, can cost more than was agreed, or when
    /// Aigent is ending. [`domain::ErrorKind::NotFound`] when the workflow or the folder is gone.
    pub fn start(&self, start: &Start) -> Result<RunId> {
        let shared = &self.shared;
        let row = shared.store.workflow(&start.workflow)?;
        let is_of_another = |it: &ProjectId| *it != start.project;
        if row.owner.project.as_ref().is_some_and(is_of_another) {
            return Err(BackendError::refused(
                "The workflow belongs to another project",
            ));
        }
        if !start.cwd.is_dir() {
            let what = format!("The folder {}", start.cwd.display());
            return Err(BackendError::not_found(what));
        }
        let owner = Owner {
            workspace: row.owner.workspace,
            project: Some(start.project.clone()),
        };
        let checked = self.can_run(&row.definition, &owner)?;
        if let Some(problem) = checked.problem_of_input(start.input.as_ref()) {
            return Err(BackendError::refused(problem));
        }
        // It could have been changed since the user was told the price.
        let most = checked.definition.max_cost_usd();
        if most > start.max_cost_usd + CENT {
            return Err(BackendError::refused(format!(
                "The workflow can cost {most:.2} USD by now, which nobody has agreed to"
            )));
        }

        let mut live = shared.live.lock();
        if shared.is_ending() {
            return Err(BackendError::refused("Aigent is ending"));
        }
        let is_same =
            |it: &Live| it.workflow == start.workflow && it.project == start.project;
        if live.values().any(is_same) {
            return Err(BackendError::refused("The workflow is running already"));
        }

        let id = RunId::new(Uuid::new_v4().to_string());
        let folder = shared.folder(&id);
        let lock = fs::create_dir_all(folder.join(EMPTY))
            .and_then(|()| lock(&folder))
            .map_err(|error| {
                let what = "The folder of the run could not be made";
                BackendError::failed(what, error)
            })?;
        shared.store.add_run(&RunRow {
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
        shared.tell(&owner.workspace, &id);
        tracing::info!(run = %id, workflow = %start.workflow, "a run of a workflow begins");

        let running = Running {
            shared: shared.clone(),
            id: id.clone(),
            owner,
            cwd: start.cwd.clone(),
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
            shared.store.interrupt_run(&id, why, SystemTime::now())?;
            shared.forget(&id);
            return Err(BackendError::failed(why, error));
        }
        Ok(id)
    }

    /// Asks the run to stop and does not wait: what a step has cost is known a while after.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when the run has ended already,
    /// [`domain::ErrorKind::NotFound`] when there is none.
    pub fn stop(&self, id: &RunId) -> Result<()> {
        if let Some(live) = self.shared.live.lock().get(id) {
            live.stop.stop();
            return Ok(());
        }
        // It says when there is none.
        self.shared.store.run(id)?;
        Err(BackendError::refused("The run has already ended"))
    }

    /// Stops all runs of a workspace, such as one that is removed.
    pub fn stop_all(&self, workspace: &WorkspaceId) {
        let live = self.shared.live.lock();
        for live in live.values().filter(|it| it.workspace == *workspace) {
            live.stop.stop();
        }
    }

    /// The application ends. Stops all runs and waits for them, not longer than `limit`. They say why
    /// they are over, as those do that had no time for it, see [`Engine::open`].
    pub fn end(&self, limit: Duration) {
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
    pub fn said(&self, run: &RunId, step: &str) -> Result<Vec<Message>> {
        said::read(&self.shared.folder(run), step).map_err(|error| {
            BackendError::failed("What the step has said cannot be read", error)
        })
    }

    /// Carries out one step that is not saved, for its editor. Only one that costs nothing.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when the step costs money or its settings or input are not
    /// right, [`domain::ErrorKind::NotFound`] when there is no such brick or schema. A step that
    /// fails is a [`Trial`] too.
    pub fn try_step(
        &self,
        step: &Value,
        owner: &Owner,
        cwd: &Path,
        input: Option<Value>,
    ) -> Result<Trial> {
        let refused = |reason: String| BackendError::refused(reason);
        let step =
            Step::deserialize(step).map_err(|error| refused(error.to_string()))?;
        let found = self.shared.bricks.get(&step.brick);
        let (info, settings, brick) = found.ok_or_else(|| {
            BackendError::not_found(format!("The brick {}", step.brick))
        })?;
        if info.is_paid {
            return Err(refused(format!(
                "A step of {} costs money, start the workflow to try it",
                step.brick
            )));
        }
        if let Some(problem) = settings.problem(&step.settings) {
            return Err(refused(format!("The settings are not right: {problem}")));
        }
        self.load_schemas()?;
        let shape = |name: &str| {
            let schema = self.shared.records.schema(name);
            let schema = schema.ok_or_else(|| {
                BackendError::not_found(format!("The schema {name}"))
            })?;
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
    fn load_schemas(&self) -> Result<Vec<record::Error>> {
        let loaded = self.shared.records.load_schemas(&self.shared.schemas)?;
        Ok(loaded.problems)
    }

    fn checked(
        &self,
        definition: &Value,
        owner: &Owner,
    ) -> Result<std::result::Result<Checked, Vec<WorkflowProblem>>> {
        for problem in self.load_schemas()? {
            // It was told at the start, and what of it matters here is told by the check.
            tracing::debug!(%problem, "a schema of workflows has a problem");
        }
        let schema = |name: &str| self.shared.records.schema(name);
        Ok(check(definition, owner, &self.shared.bricks, schema))
    }

    fn can_run(&self, definition: &Value, owner: &Owner) -> Result<Checked> {
        self.checked(definition, owner)?.map_err(|problems| {
            let problems: Vec<_> =
                problems.iter().map(ToString::to_string).collect();
            BackendError::refused(format!(
                "The workflow cannot run. {}",
                problems.join("; ")
            ))
        })
    }

    /// Deletes what was said in old runs.
    fn clean(&self) {
        let shared = self.shared.clone();
        let cleaning = move || {
            let old = SystemTime::now().checked_sub(KEPT);
            let old = old.unwrap_or(SystemTime::UNIX_EPOCH);
            let runs = match shared.store.runs_ended_before(old) {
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

fn json_of(definition: &Definition) -> Result<Value> {
    serde_json::to_value(definition).map_err(|error| {
        BackendError::failed("The workflow could not be written down", error)
    })
}

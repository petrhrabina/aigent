//! The workflows and their runs. What a workflow looks like is known by the crate `workflow`, here it
//! is a JSON. What the steps have said is in files, not here.

use std::time::{Duration, SystemTime};

use db::Changed;
use domain::{
    BackendError, ProjectId, Result, RunId, State, WorkflowId, WorkspaceId,
    WorktreeId,
};
use record::Owner;
use rusqlite::{Connection, OptionalExtension, Row, params, types::Type};
use serde_json::Value;

use crate::{database::Store, fault::Attempt, views::RUNS};

#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowRow {
    pub id: WorkflowId,
    pub owner: Owner,
    pub name: String,
    pub definition: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunRow {
    pub id: RunId,
    /// It can be gone since, or have another definition.
    pub workflow: WorkflowId,
    pub workspace: WorkspaceId,
    pub project: ProjectId,
    pub worktree: Option<WorktreeId>,
    pub name: String,
    /// The workflow as it was when the run began.
    pub definition: Value,
    pub input: Option<Value>,
    pub state: State,
    pub started: SystemTime,
    pub ended: Option<SystemTime>,
    pub is_archived: bool,
    /// In the order of the definition.
    pub steps: Vec<StepRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StepRow {
    pub step: String,
    pub state: State,
    pub started: Option<SystemTime>,
    pub ended: Option<SystemTime>,
    pub cost_usd: f64,
    pub output: Option<Value>,
    /// Why it has failed, in words for the user.
    pub error: Option<String>,
}

const WORKFLOW: &str =
    "SELECT id, workspace, project, name, definition FROM workflow";
const RUN: &str =
    "SELECT id, workflow, workspace, project, worktree, name, definition,
                       input, state, started, ended, archived FROM run";

impl Store {
    /// Keeps the workflow, in place of the one with its id.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such workspace, or the workflow is of
    /// another one.
    pub fn save_workflow(&self, workflow: &WorkflowRow) -> Result<()> {
        let row = workflow.clone();
        self.write("The workflow could not be saved", move |it| {
            let changed = it.execute(
                "INSERT INTO workflow (id, workspace, project, name, definition)
                 SELECT ?1, id, ?3, ?4, ?5 FROM workspace WHERE id = ?2
                 ON CONFLICT (id) DO UPDATE SET project = excluded.project,
                     name = excluded.name, definition = excluded.definition
                 WHERE workspace = excluded.workspace",
                params![
                    row.id.as_str(),
                    row.owner.workspace.as_str(),
                    row.owner.project.as_ref().map(ProjectId::as_str),
                    row.name,
                    row.definition.to_string(),
                ],
            )?;
            if changed == 0 {
                let what = format!("The workspace {}", row.owner.workspace);
                return Err(BackendError::not_found(what).into());
            }
            Ok(())
        })
    }

    /// Those of the workspace and of its projects, by their names.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn workflows(&self, workspace: &WorkspaceId) -> Result<Vec<WorkflowRow>> {
        self.read("The workflows could not be read", |it| {
            it.prepare(&format!(
                "{WORKFLOW} WHERE workspace = ?1 ORDER BY name, id"
            ))?
            .query_map([workspace.as_str()], workflow)?
            .collect()
        })
    }

    /// One workflow by its id.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such workflow, or its workspace is gone.
    pub fn workflow(&self, id: &WorkflowId) -> Result<WorkflowRow> {
        let found = self.read("The workflow could not be read", |it| {
            let sql = format!("{WORKFLOW} WHERE id = ?1 AND workspace IS NOT NULL");
            it.query_row(&sql, [id.as_str()], workflow).optional()
        })?;
        found.ok_or_else(|| BackendError::not_found(format!("The workflow {id}")))
    }

    /// Forgets the workflow. Its runs stay.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such workflow.
    pub fn remove_workflow(&self, id: &WorkflowId) -> Result<()> {
        let id = id.clone();
        self.write("The workflow could not be removed", move |it| {
            let sql = "DELETE FROM workflow WHERE id = ?1";
            if it.execute(sql, [id.as_str()])? == 0 {
                let what = format!("The workflow {id}");
                return Err(BackendError::not_found(what).into());
            }
            Ok(())
        })
    }

    /// Adds a run that begins, with all its steps.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such workspace.
    pub fn add_run(&self, run: &RunRow) -> Result<()> {
        let row = run.clone();
        self.write("The run could not be saved", move |it| {
            let count = it.execute(
                "INSERT INTO run (id, workflow, workspace, project, worktree, name, definition,
                                  input, state, started, ended, archived)
                 SELECT ?1, ?2, id, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12
                 FROM workspace WHERE id = ?3",
                params![
                    row.id.as_str(),
                    row.workflow.as_str(),
                    row.workspace.as_str(),
                    row.project.as_str(),
                    row.worktree.as_ref().map(WorktreeId::as_str),
                    row.name,
                    row.definition.to_string(),
                    row.input.as_ref().map(Value::to_string),
                    name_of(row.state),
                    milliseconds(row.started),
                    row.ended.map(milliseconds),
                    row.is_archived,
                ],
            )?;
            if count == 0 {
                let what = format!("The workspace {}", row.workspace);
                return Err(BackendError::not_found(what).into());
            }
            for (position, step) in row.steps.iter().enumerate() {
                it.execute(
                    "INSERT INTO run_step (run, position, step, state) VALUES (?1, ?2, ?3, ?4)",
                    params![row.id.as_str(), position, step.step, name_of(step.state)],
                )?;
                set_step(it, &row.id, step)?;
            }
            Ok(())
        })?;
        self.tell_of_run(Some(run.workspace.clone()));
        Ok(())
    }

    /// Writes what is new of a step.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such run.
    pub fn set_run_step(&self, run: &RunId, step: &StepRow) -> Result<()> {
        let (id, step) = (run.clone(), step.clone());
        let what_failed = "The state of the run could not be saved";
        let workspace = self.write(what_failed, move |it| {
            set_step(it, &id, &step)?;
            workspace_of(it, &id)
        })?;
        self.tell_of_run(workspace);
        Ok(())
    }

    /// Writes how and when the run has ended.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such run.
    pub fn end_run(&self, run: &RunId, state: State, at: SystemTime) -> Result<()> {
        let id = run.clone();
        let what_failed = "The end of the run could not be saved";
        let workspace = self.write(what_failed, move |it| {
            it.execute(
                "UPDATE run SET state = ?2, ended = ?3 WHERE id = ?1",
                params![id.as_str(), name_of(state), milliseconds(at)],
            )?;
            workspace_of(it, &id)
        })?;
        self.tell_of_run(workspace);
        Ok(())
    }

    /// Ends a run that nobody carries out any more: the steps that ran have failed because of `why`,
    /// or the first one that has not begun. `at` is the last time it is known to have run.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such run.
    pub fn interrupt_run(
        &self,
        run: &RunId,
        why: &str,
        at: SystemTime,
    ) -> Result<()> {
        let (id, why, at) = (run.clone(), why.to_string(), milliseconds(at));
        let what_failed = "The end of the run could not be saved";
        let workspace = self.write(what_failed, move |it| {
            let id = id.as_str();
            let running = it.execute(
                "UPDATE run_step SET state = 'failed', error = ?2, ended = max(started, ?3)
                 WHERE run = ?1 AND state = 'running'",
                params![id, why, at],
            )?;
            if running == 0 {
                it.execute(
                    "UPDATE run_step SET state = 'failed', error = ?2
                     WHERE run = ?1 AND position =
                         (SELECT min(position) FROM run_step WHERE run = ?1 AND state = 'waiting')
                         AND NOT EXISTS
                         (SELECT 1 FROM run_step WHERE run = ?1 AND state = 'failed')",
                    params![id, why],
                )?;
            }
            it.execute(
                "UPDATE run SET ended = max(started, ?2), state = iif(EXISTS
                     (SELECT 1 FROM run_step WHERE run = ?1 AND state = 'failed'), 'failed', 'done')
                 WHERE id = ?1",
                params![id, at],
            )?;
            workspace_of(it, &RunId::new(id))
        })?;
        self.tell_of_run(workspace);
        Ok(())
    }

    /// The runs that have not ended by what is written here.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn running_runs(&self) -> Result<Vec<RunId>> {
        self.run_ids("SELECT id FROM run WHERE state = 'running'", None)
    }

    /// The runs that have ended before `time`.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn runs_ended_before(&self, time: SystemTime) -> Result<Vec<RunId>> {
        self.run_ids("SELECT id FROM run WHERE ended < ?1", Some(time))
    }

    fn run_ids(&self, sql: &str, time: Option<SystemTime>) -> Result<Vec<RunId>> {
        self.read("The runs could not be read", |it| {
            it.prepare(sql)?
                .query_map(
                    rusqlite::params_from_iter(time.map(milliseconds)),
                    |row| Ok(RunId::new(row.get::<_, String>(0)?)),
                )?
                .collect()
        })
    }

    /// The runs of all projects, the newest first, the archived ones too. Their steps have no outputs,
    /// those can be large and only [`Store::run`] reads them.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn runs(&self, workspace: &WorkspaceId) -> Result<Vec<RunRow>> {
        self.read("The runs could not be read", |it| {
            let sql = format!(
                "{RUN} WHERE workspace = ?1 ORDER BY started DESC, rowid DESC"
            );
            let mut runs = it
                .prepare(&sql)?
                .query_map([workspace.as_str()], run)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut steps = it.prepare(&steps_sql("NULL"))?;
            for run in &mut runs {
                run.steps = steps
                    .query_map([run.id.as_str()], step)?
                    .collect::<rusqlite::Result<_>>()?;
            }
            Ok(runs)
        })
    }

    /// One run with the outputs of its steps.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such run, or its workspace is gone.
    pub fn run(&self, id: &RunId) -> Result<RunRow> {
        let found = self.read("The run could not be read", |it| {
            let sql = format!("{RUN} WHERE id = ?1 AND workspace IS NOT NULL");
            let found = it.query_row(&sql, [id.as_str()], run).optional()?;
            let Some(mut run) = found else {
                return Ok(None);
            };
            run.steps = it
                .prepare(&steps_sql("output"))?
                .query_map([id.as_str()], step)?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Some(run))
        })?;
        found.ok_or_else(|| BackendError::not_found(format!("The run {id}")))
    }

    /// Puts away a run that has ended.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when it has not ended yet, [`domain::ErrorKind::NotFound`]
    /// when there is no such run.
    pub fn archive_run(&self, id: &RunId) -> Result<()> {
        let id = id.clone();
        self.write("The run could not be archived", move |it| {
            let changed = it.execute(
                "UPDATE run SET archived = 1 WHERE id = ?1 AND state <> 'running'",
                [id.as_str()],
            )?;
            if changed > 0 {
                return Ok(());
            }
            let sql = "SELECT 1 FROM run WHERE id = ?1";
            let error = if it.prepare(sql)?.exists([id.as_str()])? {
                BackendError::refused("The run has not ended yet")
            } else {
                BackendError::not_found(format!("The run {id}"))
            };
            Err(error.into())
        })
    }

    /// A run of a workspace that is removed has nobody to be told to.
    fn tell_of_run(&self, workspace: Option<WorkspaceId>) {
        if workspace.is_some() {
            self.tell(&Changed {
                views: [RUNS.to_string()].into(),
                workspace: workspace.map(|it| it.to_string()),
            });
        }
    }
}

fn set_step(connection: &Connection, run: &RunId, step: &StepRow) -> Attempt<()> {
    connection.execute(
        "UPDATE run_step SET state = ?3, started = ?4, ended = ?5, cost_usd = ?6,
             output = ?7, error = ?8
         WHERE run = ?1 AND step = ?2",
        params![
            run.as_str(),
            step.step,
            name_of(step.state),
            step.started.map(milliseconds),
            step.ended.map(milliseconds),
            step.cost_usd,
            step.output.as_ref().map(Value::to_string),
            step.error,
        ],
    )?;
    Ok(())
}

fn workspace_of(
    connection: &Connection,
    run: &RunId,
) -> Attempt<Option<WorkspaceId>> {
    let sql = "SELECT workspace FROM run WHERE id = ?1";
    let found: Option<Option<String>> = connection
        .query_row(sql, [run.as_str()], |row| row.get(0))
        .optional()?;
    match found {
        Some(workspace) => Ok(workspace.map(WorkspaceId::new)),
        None => Err(BackendError::not_found(format!("The run {run}")).into()),
    }
}

fn steps_sql(output: &str) -> String {
    format!(
        "SELECT step, state, started, ended, cost_usd, {output}, error FROM run_step
         WHERE run = ?1 ORDER BY position"
    )
}

fn workflow(row: &Row) -> rusqlite::Result<WorkflowRow> {
    Ok(WorkflowRow {
        id: WorkflowId::new(row.get::<_, String>(0)?),
        owner: Owner {
            workspace: WorkspaceId::new(row.get::<_, String>(1)?),
            project: row.get::<_, Option<String>>(2)?.map(ProjectId::new),
        },
        name: row.get(3)?,
        definition: json(4, &row.get::<_, String>(4)?)?,
    })
}

fn run(row: &Row) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: RunId::new(row.get::<_, String>(0)?),
        workflow: WorkflowId::new(row.get::<_, String>(1)?),
        workspace: WorkspaceId::new(row.get::<_, String>(2)?),
        project: ProjectId::new(row.get::<_, String>(3)?),
        worktree: row.get::<_, Option<String>>(4)?.map(WorktreeId::new),
        name: row.get(5)?,
        definition: json(6, &row.get::<_, String>(6)?)?,
        input: optional_json(row, 7)?,
        state: state(row, 8)?,
        started: time(row.get(9)?),
        ended: row.get::<_, Option<u64>>(10)?.map(time),
        is_archived: row.get(11)?,
        steps: Vec::new(),
    })
}

fn step(row: &Row) -> rusqlite::Result<StepRow> {
    Ok(StepRow {
        step: row.get(0)?,
        state: state(row, 1)?,
        started: row.get::<_, Option<u64>>(2)?.map(time),
        ended: row.get::<_, Option<u64>>(3)?.map(time),
        cost_usd: row.get(4)?,
        output: optional_json(row, 5)?,
        error: row.get(6)?,
    })
}

/// The states as they are written, templates read them too.
const STATES: [(State, &str); 5] = [
    (State::Waiting, "waiting"),
    (State::Running, "running"),
    (State::Done, "done"),
    (State::Failed, "failed"),
    (State::Cancelled, "cancelled"),
];

fn name_of(state: State) -> &'static str {
    let known = STATES.iter().find(|(it, _)| *it == state);
    known.expect("each state has a name").1
}

fn state(row: &Row, column: usize) -> rusqlite::Result<State> {
    let name: String = row.get(column)?;
    let known = STATES.iter().find(|(_, it)| *it == name);
    known.map(|(state, _)| *state).ok_or_else(|| {
        let reason = format!("there is no state {name}");
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, reason.into())
    })
}

fn optional_json(row: &Row, column: usize) -> rusqlite::Result<Option<Value>> {
    let text: Option<String> = row.get(column)?;
    text.map(|text| json(column, &text)).transpose()
}

fn json(column: usize, text: &str) -> rusqlite::Result<Value> {
    serde_json::from_str(text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, error.into())
    })
}

/// Since 1970, a time before that is the beginning.
fn milliseconds(time: SystemTime) -> u64 {
    let since = time.duration_since(SystemTime::UNIX_EPOCH);
    let since = since.map_or(0, |since| since.as_millis());
    u64::try_from(since).unwrap_or(u64::MAX)
}

fn time(milliseconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(milliseconds)
}

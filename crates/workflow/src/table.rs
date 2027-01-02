//! The rows of workflows and their runs. What a workflow looks like is not known here, it is a JSON. What
//! the steps have said is in files.

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use db::{Changed, Database};
use project::ProjectId;
use rusqlite::{Connection, OptionalExtension, Row, params, types::Type};
use serde_json::{Value, json};

use workspace::WorkspaceId;
use worktree::WorktreeId;

use crate::{Error, RunId, State, WorkflowId};

/// The view of the runs that pages read.
const RUNS: &str = "runs";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorkflowRow {
    pub(crate) id: WorkflowId,
    pub(crate) workspace: WorkspaceId,
    pub(crate) name: String,
    pub(crate) definition: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunRow {
    pub(crate) id: RunId,
    /// It can be gone since, or have another definition.
    pub(crate) workflow: WorkflowId,
    pub(crate) workspace: WorkspaceId,
    /// Only old runs have one.
    pub(crate) project: Option<ProjectId>,
    pub(crate) worktree: Option<WorktreeId>,
    pub(crate) name: String,
    /// The workflow as it was when the run began.
    pub(crate) definition: Value,
    pub(crate) input: Option<Value>,
    pub(crate) state: State,
    pub(crate) started: SystemTime,
    pub(crate) ended: Option<SystemTime>,
    pub(crate) is_archived: bool,
    /// In the order of the definition.
    pub(crate) steps: Vec<StepRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StepRow {
    pub(crate) step: String,
    pub(crate) state: State,
    pub(crate) started: Option<SystemTime>,
    pub(crate) ended: Option<SystemTime>,
    pub(crate) cost_usd: f64,
    pub(crate) output: Option<Value>,
    /// Why it has failed, in words for the user.
    pub(crate) error: Option<String>,
}

const WORKFLOW: &str = "SELECT id, workspace, name, definition FROM workflow";
const RUN: &str =
    "SELECT id, workflow, workspace, project, worktree, name, definition,
                       input, state, started, ended, archived FROM run";

/// The tables. Copies are the same ones.
#[derive(Clone)]
pub(crate) struct Table(pub(crate) Database);

impl Table {
    /// Keeps the workflow, in place of the one with its id.
    pub(crate) fn save_workflow(&self, workflow: &WorkflowRow) -> Result<(), Error> {
        let row = workflow.clone();
        self.0.write(move |it| {
            let changed = it.execute(
                "INSERT INTO workflow (id, workspace, name, definition)
                 SELECT ?1, id, ?3, ?4 FROM workspace WHERE id = ?2
                 ON CONFLICT (id) DO UPDATE SET
                     name = excluded.name, definition = excluded.definition
                 WHERE workspace = excluded.workspace",
                params![
                    row.id.as_str(),
                    row.workspace.as_str(),
                    row.name,
                    row.definition.to_string(),
                ],
            )?;
            if changed == 0 {
                return Err(Error::NoWorkspace(row.workspace));
            }
            Ok(())
        })
    }

    /// Those of the workspace, by their names.
    pub(crate) fn workflows(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Vec<WorkflowRow>, Error> {
        Ok(self.0.read(|it| {
            it.prepare(&format!(
                "{WORKFLOW} WHERE workspace = ?1 ORDER BY name, id"
            ))?
            .query_map([workspace.as_str()], workflow)?
            .collect()
        })?)
    }

    /// One workflow by its id.
    pub(crate) fn workflow(&self, id: &WorkflowId) -> Result<WorkflowRow, Error> {
        let found = self.0.read(|it| {
            let sql = format!("{WORKFLOW} WHERE id = ?1 AND workspace IS NOT NULL");
            it.query_row(&sql, [id.as_str()], workflow).optional()
        })?;
        found.ok_or_else(|| Error::NoWorkflow(id.clone()))
    }

    /// Forgets the workflow. Its runs stay.
    pub(crate) fn remove_workflow(&self, id: &WorkflowId) -> Result<(), Error> {
        let id = id.clone();
        self.0.write(move |it| {
            let sql = "DELETE FROM workflow WHERE id = ?1";
            if it.execute(sql, [id.as_str()])? == 0 {
                return Err(Error::NoWorkflow(id));
            }
            Ok(())
        })
    }

    /// Adds a run that begins, with all its steps and the pages that it is given.
    pub(crate) fn add_run(
        &self,
        run: &RunRow,
        pages: &BTreeMap<String, String>,
    ) -> Result<(), Error> {
        let row = run.clone();
        let pages = (!pages.is_empty()).then(|| json!(pages).to_string());
        self.0.write(move |it| {
            let count = it.execute(
                "INSERT INTO run (id, workflow, workspace, project, worktree, name, definition,
                                  input, state, started, ended, archived, pages)
                 SELECT ?1, ?2, id, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13
                 FROM workspace WHERE id = ?3",
                params![
                    row.id.as_str(),
                    row.workflow.as_str(),
                    row.workspace.as_str(),
                    row.project.as_ref().map(ProjectId::as_str),
                    row.worktree.as_ref().map(WorktreeId::as_str),
                    row.name,
                    row.definition.to_string(),
                    row.input.as_ref().map(Value::to_string),
                    name_of(row.state),
                    milliseconds(row.started),
                    row.ended.map(milliseconds),
                    row.is_archived,
                    pages,
                ],
            )?;
            if count == 0 {
                return Err(Error::NoWorkspace(row.workspace));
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
    pub(crate) fn set_run_step(
        &self,
        run: &RunId,
        step: &StepRow,
    ) -> Result<(), Error> {
        let (id, step) = (run.clone(), step.clone());
        let workspace = self.0.write(move |it| {
            set_step(it, &id, &step)?;
            workspace_of(it, &id)
        })?;
        self.tell_of_run(workspace);
        Ok(())
    }

    /// Writes how and when the run has ended.
    pub(crate) fn end_run(
        &self,
        run: &RunId,
        state: State,
        at: SystemTime,
    ) -> Result<(), Error> {
        let id = run.clone();
        let workspace = self.0.write(move |it| {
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
    pub(crate) fn interrupt_run(
        &self,
        run: &RunId,
        why: &str,
        at: SystemTime,
    ) -> Result<(), Error> {
        let (id, why, at) = (run.clone(), why.to_string(), milliseconds(at));
        let workspace = self.0.write(move |it| {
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
    pub(crate) fn running_runs(&self) -> Result<Vec<RunId>, Error> {
        self.run_ids("SELECT id FROM run WHERE state = 'running'", None)
    }

    /// The runs that have ended before `time`.
    pub(crate) fn runs_ended_before(
        &self,
        time: SystemTime,
    ) -> Result<Vec<RunId>, Error> {
        self.run_ids("SELECT id FROM run WHERE ended < ?1", Some(time))
    }

    fn run_ids(
        &self,
        sql: &str,
        time: Option<SystemTime>,
    ) -> Result<Vec<RunId>, Error> {
        Ok(self.0.read(|it| {
            it.prepare(sql)?
                .query_map(
                    rusqlite::params_from_iter(time.map(milliseconds)),
                    |row| Ok(RunId::new(row.get::<_, String>(0)?)),
                )?
                .collect()
        })?)
    }

    /// The runs of the workspace, the newest first, the archived ones too. Their steps have no outputs,
    /// those can be large and only [`Table::run`] reads them.
    pub(crate) fn runs(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Vec<RunRow>, Error> {
        Ok(self.0.read(|it| {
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
        })?)
    }

    /// One run with the outputs of its steps.
    pub(crate) fn run(&self, id: &RunId) -> Result<RunRow, Error> {
        let found = self.0.read(|it| {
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
        found.ok_or_else(|| Error::NoRun(id.clone()))
    }

    /// Puts away a run that has ended.
    pub(crate) fn archive_run(&self, id: &RunId) -> Result<(), Error> {
        let id = id.clone();
        self.0.write(move |it| {
            let changed = it.execute(
                "UPDATE run SET archived = 1 WHERE id = ?1 AND state <> 'running'",
                [id.as_str()],
            )?;
            if changed > 0 {
                return Ok(());
            }
            let sql = "SELECT 1 FROM run WHERE id = ?1";
            let error = if it.prepare(sql)?.exists([id.as_str()])? {
                Error::NotEnded
            } else {
                Error::NoRun(id)
            };
            Err(error)
        })
    }

    /// A run of a workspace that is removed has nobody to be told to.
    fn tell_of_run(&self, workspace: Option<WorkspaceId>) {
        if workspace.is_some() {
            self.0.tell(&Changed {
                views: [RUNS.to_string()].into(),
                workspace: workspace.map(|it| it.to_string()),
            });
        }
    }
}

fn set_step(
    connection: &Connection,
    run: &RunId,
    step: &StepRow,
) -> Result<(), Error> {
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
) -> Result<Option<WorkspaceId>, Error> {
    let sql = "SELECT workspace FROM run WHERE id = ?1";
    let found: Option<Option<String>> = connection
        .query_row(sql, [run.as_str()], |row| row.get(0))
        .optional()?;
    match found {
        Some(workspace) => Ok(workspace.map(WorkspaceId::new)),
        None => Err(Error::NoRun(run.clone())),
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
        workspace: WorkspaceId::new(row.get::<_, String>(1)?),
        name: row.get(2)?,
        definition: json_at(3, &row.get::<_, String>(3)?)?,
    })
}

fn run(row: &Row) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: RunId::new(row.get::<_, String>(0)?),
        workflow: WorkflowId::new(row.get::<_, String>(1)?),
        workspace: WorkspaceId::new(row.get::<_, String>(2)?),
        project: row.get::<_, Option<String>>(3)?.map(ProjectId::new),
        worktree: row.get::<_, Option<String>>(4)?.map(WorktreeId::new),
        name: row.get(5)?,
        definition: json_at(6, &row.get::<_, String>(6)?)?,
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
    text.map(|text| json_at(column, &text)).transpose()
}

fn json_at(column: usize, text: &str) -> rusqlite::Result<Value> {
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

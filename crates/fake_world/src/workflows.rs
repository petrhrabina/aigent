//! Workflows by the rules of the engine. Their runs are played, see `simulation`.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;
use project::ProjectId;
use record::{Owner, SchemaInfo};
use serde_json::Value;
use workflow::{
    BrickInfo, BusyRun, Engine, Error, Joint, NewRun, News, Problem, Run, RunId,
    State, Trial, Workflow, WorkflowId,
};
use workspace::WorkspaceId;

use crate::simulation::{Simulation, written};
use crate::{Data, FakeWorld, RunRecord};

/// What a server says when a step is tried.
const ANSWER: &str = r#"{
  "author": { "name": "Jana" },
  "description": "The discount is taken twice.",
  "labels": ["bug", "orders"],
  "title": "The total is wrong"
}"#;

impl FakeWorld {
    pub(crate) fn add_run(
        &self,
        workflow: &str,
        project: &ProjectId,
        cwd: Option<&str>,
        age: Duration,
        stopped_after: Option<Duration>,
        archived: bool,
    ) {
        let started = self.now().saturating_sub(age);
        let mut data = self.data();
        let workspace = data
            .project(project)
            .and_then(|project| data.workspace_over(&project.main))
            .map(|(workspace, _)| workspace.id.clone());
        let (Ok(workspace), Some(simulation)) =
            (workspace, Simulation::find(workflow))
        else {
            panic!(
                "the mock world has a run of the unknown {workflow} or {project}"
            );
        };
        let worktree = data
            .worktrees
            .iter()
            .find(|worktree| cwd.is_some_and(|cwd| worktree.cwd == Path::new(cwd)))
            .map(|worktree| worktree.id.clone());
        let mut run = RunRecord {
            id: RunId::new(data.new_id("run")),
            simulation,
            workspace,
            project: project.clone(),
            worktree,
            started,
            stopped_after,
            archived,
            input: None,
            is_end_told: false,
        };
        run.is_end_told = self.state(&run) != State::Running;
        data.runs.push(run);
    }

    pub(crate) fn snapshot(&self, record: &RunRecord) -> Run {
        let elapsed = self.now().saturating_sub(record.started);
        let snapshot = record.simulation.snapshot(elapsed, record.stopped_after);
        Run {
            id: record.id.clone(),
            workflow: record.simulation.workflow.clone(),
            project: record.project.clone(),
            worktree: record.worktree.clone(),
            started: SystemTime::now() - elapsed,
            elapsed: snapshot.elapsed,
            expected: Some(snapshot.expected),
            state: snapshot.state,
            input: None,
            steps: snapshot.steps,
            archived: record.archived,
        }
    }

    pub(crate) fn state(&self, record: &RunRecord) -> State {
        let elapsed = self.now().saturating_sub(record.started);
        record
            .simulation
            .snapshot(elapsed, record.stopped_after)
            .state
    }

    /// Tells of the runs that go on, and once of the end of each.
    pub(crate) fn tell_runs(&self) {
        let mut data = self.data();
        for run in data.runs.iter_mut().filter(|run| !run.is_end_told) {
            run.is_end_told = self.state(run) != State::Running;
            let (workspace, id) = (run.workspace.clone(), run.id.clone());
            self.runs_changed.send(&News::Run {
                workspace: workspace.clone(),
            });
            if run.is_end_told {
                self.runs_changed.send(&News::Ended { workspace, run: id });
            }
        }
    }
}

fn index_of(data: &Data, id: &WorkspaceId) -> Result<usize, Error> {
    let mut workspaces = data.workspaces.iter();
    let index = workspaces.position(|(workspace, _)| workspace.id == *id);
    index.ok_or_else(|| Error::NoWorkspace(id.clone()))
}

fn run_mut<'a>(data: &'a mut Data, id: &RunId) -> Result<&'a mut RunRecord, Error> {
    let run = data.runs.iter_mut().find(|run| run.id == *id);
    run.ok_or_else(|| Error::NoRun(id.clone()))
}

impl FakeWorld {
    fn checked(&self, definition: &Value) -> Result<workflow::Definition, Error> {
        let checked = self.checker.check(definition, written::schema);
        checked.map_err(Error::CannotRun)
    }
}

/// Why the workflow does not take this input.
fn wrong_input(workflow: &Workflow, given: Option<&Value>) -> Option<String> {
    match (&workflow.input, given) {
        (Some(input), Some(given)) => {
            let required = input.schema["required"].as_array();
            let mut names = required.into_iter().flatten();
            let missing = names.find(|it| {
                it.as_str().is_some_and(|name| given.get(name).is_none())
            })?;
            let name = &input.name;
            Some(format!(
                "The input does not fit the schema {name}: {missing} is missing"
            ))
        }
        (Some(input), None) => {
            Some(format!("The workflow needs the input {}", input.name))
        }
        (None, Some(_)) => Some("The workflow takes no input".to_string()),
        (None, None) => None,
    }
}

/// Where the run would work, or why it cannot.
fn check_place(data: &Data, new: &NewRun) -> Result<(), Error> {
    let Some(id) = &new.worktree else {
        return Ok(());
    };
    let mut worktrees = data.worktrees.iter();
    let worktree = worktrees
        .find(|it| it.id == *id)
        .ok_or_else(|| worktree::Error::Unknown(id.clone()))?;
    if worktree.project.as_ref() != Some(&new.project) {
        return Err(Error::WorktreeOfAnother);
    }
    if worktree.missing {
        return Err(Error::NoFolder(worktree.cwd.clone()));
    }
    Ok(())
}

impl Engine for FakeWorld {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.runs_changed.subscribe()
    }

    fn bricks(&self) -> Vec<BrickInfo> {
        self.checker.bricks()
    }

    fn schemas(&self) -> Result<Vec<SchemaInfo>, Error> {
        let schemas = written::schemas().into_iter();
        let schemas = schemas.map(|(name, schema)| SchemaInfo {
            name: name.to_string(),
            schema,
        });
        Ok(schemas.collect())
    }

    fn workflows(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Listing<Arc<Workflow>, Error>, Error> {
        let data = self.answer();
        let (_, simulations) = &data.workspaces[index_of(&data, workspace)?];
        let workflows = simulations.iter().map(|it| it.workflow.clone());
        Ok(workflows.collect::<Vec<_>>().into())
    }

    fn definition(&self, id: &WorkflowId) -> Result<Value, Error> {
        let data = self.answer();
        let found = data.simulations().find(|it| it.workflow.id == *id);
        let found = found.map(|it| it.definition.as_ref().clone());
        found.ok_or_else(|| Error::NoWorkflow(id.clone()))
    }

    fn check(&self, _: &Owner, definition: &Value) -> Result<Vec<Problem>, Error> {
        let checked = self.checker.check(definition, written::schema);
        Ok(checked.err().unwrap_or_default())
    }

    fn joints(&self, definition: &Value) -> Vec<Joint> {
        self.checker.joints(definition, written::schema)
    }

    fn save(
        &self,
        owner: &Owner,
        id: Option<&WorkflowId>,
        definition: &Value,
    ) -> Result<WorkflowId, Error> {
        let checked = self.checked(definition)?;
        let mut data = self.answer();
        let index = index_of(&data, &owner.workspace)?;
        let id = match id {
            Some(id) => id.clone(),
            None => WorkflowId::new(data.new_id("workflow")),
        };
        let project = owner.project.clone();
        let saved = Simulation::of(id.as_str(), project, definition, &checked);
        let simulations = &mut data.workspaces[index].1;
        match simulations.iter_mut().find(|it| it.workflow.id == id) {
            Some(known) => *known = saved,
            None => simulations.push(saved),
        }
        Ok(id)
    }

    fn remove(&self, id: &WorkflowId) -> Result<(), Error> {
        for (_, simulations) in &mut self.answer().workspaces {
            simulations.retain(|it| it.workflow.id != *id);
        }
        Ok(())
    }

    /// Asks nobody: the answer is always the same issue, and the output is a sample.
    fn try_step(
        &self,
        _: &Owner,
        step: &Value,
        _: Option<&Value>,
    ) -> Result<Trial, Error> {
        let name = step["brick"].as_str().unwrap_or_default();
        let bricks = self.checker.bricks();
        let brick = bricks.iter().find(|it| it.name == name);
        let brick = brick.ok_or_else(|| Error::NoBrick(name.to_string()))?;
        if brick.is_paid {
            return Err(Error::Paid(name.to_string()));
        }
        let output = step["output"].as_str().and_then(written::schema);
        Ok(Trial {
            output: output.map(|it| written::sample_of(&it)),
            content: Some(ANSWER.to_string()),
            error: None,
        })
    }

    fn runs(&self, workspace: &WorkspaceId) -> Result<Listing<Run, Error>, Error> {
        let data = self.answer();
        index_of(&data, workspace)?;
        let runs = data.runs.iter().filter(|run| run.workspace == *workspace);
        let mut runs: Vec<_> = runs.collect();
        runs.sort_by_key(|run| std::cmp::Reverse(run.started));
        let runs = runs.into_iter().map(|run| self.snapshot(run));
        Ok(runs.collect::<Vec<_>>().into())
    }

    fn run(&self, id: &RunId) -> Result<Run, Error> {
        let data = self.answer();
        let run = data.runs.iter().find(|run| run.id == *id);
        let run = run.map(|run| Run {
            input: run.input.clone(),
            ..self.snapshot(run)
        });
        run.ok_or_else(|| Error::NoRun(id.clone()))
    }

    fn busy(&self) -> Vec<BusyRun> {
        let data = self.data();
        let busy = data.runs.iter();
        let busy = busy.filter(|run| self.state(run) == State::Running);
        let busy = busy.map(|run| BusyRun {
            run: run.id.clone(),
            workspace: run.workspace.clone(),
            worktree: run.worktree.clone(),
            name: run.simulation.workflow.name.clone(),
        });
        busy.collect()
    }

    fn start(&self, new: &NewRun) -> Result<RunId, Error> {
        let mut data = self.answer();
        let project = data.projects.iter().find(|it| it.id == new.project);
        let project = project
            .ok_or_else(|| project::Error::Unknown(new.project.clone()))?
            .clone();
        if project.archived {
            return Err(Error::Archived);
        }
        let main: &Path = &project.main;
        let mut workspaces = data.workspaces.iter();
        let found = workspaces.find(|(it, _)| it.cwd == main);
        let (workspace, simulations) = found.ok_or(Error::OfAnotherWorkspace)?;
        let workspace = workspace.id.clone();
        let mut simulations = simulations.iter();
        let simulation = simulations
            .find(|it| it.workflow.id == new.workflow)
            .cloned()
            .ok_or_else(|| Error::NoWorkflow(new.workflow.clone()))?;
        let workflow = &simulation.workflow;
        let is_of_another = |it: &project::ProjectId| project.id != *it;
        if workflow.project.as_ref().is_some_and(is_of_another) {
            return Err(Error::OfAnotherProject);
        }
        if let Some(problem) = wrong_input(workflow, new.input.as_ref()) {
            return Err(Error::WrongInput(problem));
        }
        let most = workflow.max_cost_usd();
        if most > new.max_cost_usd {
            return Err(Error::Dearer(most));
        }
        check_place(&data, new)?;
        let is_running = data.runs.iter().any(|run| {
            run.project == new.project
                && run.simulation.workflow.id == new.workflow
                && self.state(run) == State::Running
        });
        if is_running {
            return Err(Error::Running);
        }

        let id = RunId::new(data.new_id("run"));
        data.runs.push(RunRecord {
            id: id.clone(),
            simulation,
            workspace,
            project: project.id,
            worktree: new.worktree.clone(),
            started: self.now(),
            stopped_after: None,
            archived: false,
            input: new.input.clone(),
            is_end_told: false,
        });
        drop(data);
        self.tell_runs();
        Ok(id)
    }

    fn stop(&self, id: &RunId) -> Result<(), Error> {
        let mut data = self.answer();
        let now = self.now();
        let run = run_mut(&mut data, id)?;
        if self.state(run) != State::Running {
            return Err(Error::Ended);
        }
        run.stopped_after = Some(now.saturating_sub(run.started));
        drop(data);
        self.tell_runs();
        Ok(())
    }

    fn archive(&self, id: &RunId) -> Result<(), Error> {
        let mut data = self.answer();
        let run = run_mut(&mut data, id)?;
        if self.state(run) == State::Running {
            return Err(Error::NotEnded);
        }
        run.archived = true;
        Ok(())
    }

    fn forget(&self, _: &WorkspaceId) {}

    fn end(&self) {}
}

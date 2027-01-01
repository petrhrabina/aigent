//! Workflows and their runs in the database.

use std::path::{Path, PathBuf};

use record::{Owner, Records};
use serde_json::json;
use tempfile::TempDir;
use workspace::{LocalStore, Store as _};

use super::*;

struct World {
    folder: TempDir,
    table: Table,
}

impl World {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let table = open(&folder.path().join("aigent.db"));
        Self { folder, table }
    }

    fn database(&self) -> PathBuf {
        self.folder.path().join("aigent.db")
    }

    fn records(&self) -> Records {
        Records::new(self.table.0.clone())
    }

    fn workspaces(&self) -> LocalStore {
        LocalStore::new(self.table.0.clone())
    }

    fn workspace(&self, name: &str) -> WorkspaceId {
        let cwd = Path::new("/code").join(name);
        self.workspaces().add_as(name, &cwd).unwrap().id
    }
}

fn open(path: &Path) -> Table {
    Table(Database::open(path).unwrap())
}

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn workflow(workspace: &WorkspaceId, id: &str) -> WorkflowRow {
    WorkflowRow {
        id: WorkflowId::new(id),
        workspace: workspace.clone(),
        name: format!("Workflow {id}"),
        definition: json!({ "steps": [] }),
    }
}

fn step(name: &str, state: State) -> StepRow {
    StepRow {
        step: name.to_string(),
        state,
        started: None,
        ended: None,
        cost_usd: 0.0,
        output: None,
        error: None,
    }
}

fn run(workspace: &WorkspaceId, id: &str, started: u64) -> RunRow {
    RunRow {
        id: RunId::new(id),
        workflow: WorkflowId::new("w"),
        workspace: workspace.clone(),
        project: None,
        worktree: None,
        name: "Research".to_string(),
        definition: json!({ "instructions": "secret" }),
        input: Some(json!({ "id": 1 })),
        state: State::Running,
        started: at(started),
        ended: None,
        is_archived: false,
        steps: vec![step("a", State::Waiting), step("b", State::Waiting)],
    }
}

fn done(name: &str) -> StepRow {
    StepRow {
        started: Some(at(11)),
        ended: Some(at(12)),
        cost_usd: 0.25,
        output: Some(json!({ "secret": true })),
        ..step(name, State::Done)
    }
}

#[test]
fn a_workflow_is_kept_changed_and_removed() {
    let world = World::new();
    let (shop, other) = (world.workspace("shop"), world.workspace("other"));
    let table = &world.table;
    let mut row = workflow(&shop, "a");
    table.save_workflow(&row).unwrap();
    table.save_workflow(&workflow(&other, "b")).unwrap();
    row.definition = json!({ "steps": [1] });
    table.save_workflow(&row).unwrap();
    assert_eq!(table.workflows(&shop).unwrap(), [row.clone()]);
    assert_eq!(table.workflow(&row.id).unwrap(), row);

    // It cannot be taken to another workspace, nor be of none.
    assert!(table.save_workflow(&workflow(&other, "a")).is_err());
    let nowhere = WorkspaceId::new("nowhere");
    let error = table.save_workflow(&workflow(&nowhere, "c")).unwrap_err();
    assert!(matches!(error, Error::NoWorkspace(_)), "{error}");

    table.remove_workflow(&row.id).unwrap();
    for result in [
        table.remove_workflow(&row.id),
        table.workflow(&row.id).map(drop),
    ] {
        assert!(matches!(result, Err(Error::NoWorkflow(_))));
    }
}

#[test]
fn a_run_is_kept_step_after_step() {
    let world = World::new();
    let shop = world.workspace("shop");
    let table = &world.table;
    let mut row = run(&shop, "r", 10);
    table.add_run(&row, &BTreeMap::new()).unwrap();
    table
        .add_run(&run(&shop, "newer", 20), &BTreeMap::new())
        .unwrap();
    assert_eq!(table.run(&row.id).unwrap(), row);
    let refused = table.archive_run(&row.id).unwrap_err();
    assert!(matches!(refused, Error::NotEnded), "{refused}");

    row.steps[0] = done("a");
    table.set_run_step(&row.id, &row.steps[0]).unwrap();
    // Also after a restart.
    let table = open(&world.database());
    assert_eq!(table.run(&row.id).unwrap(), row);
    assert_eq!(table.running_runs().unwrap().len(), 2);

    table.end_run(&row.id, State::Cancelled, at(15)).unwrap();
    table.archive_run(&row.id).unwrap();
    (row.state, row.ended, row.is_archived) = (State::Cancelled, Some(at(15)), true);
    let runs = table.runs(&shop).unwrap();
    assert_eq!(runs[0].id, RunId::new("newer"));
    row.steps[0].output = None;
    assert_eq!(runs[1], row, "the list has no outputs");
    assert_eq!(table.runs_ended_before(at(16)).unwrap(), [row.id]);
    assert_eq!(table.runs_ended_before(at(15)).unwrap(), []);

    let nobody = RunId::new("nobody");
    for result in [
        table.archive_run(&nobody),
        table.set_run_step(&nobody, &done("a")),
        table.end_run(&nobody, State::Done, at(1)),
        table.run(&nobody).map(drop),
    ] {
        assert!(matches!(result, Err(Error::NoRun(_))));
    }
}

#[test]
fn an_interrupted_run_says_so_on_a_step() {
    let world = World::new();
    let shop = world.workspace("shop");
    let table = &world.table;
    let running = |name| StepRow {
        started: Some(at(12)),
        ..step(name, State::Running)
    };
    for (id, steps, states, ended) in [
        (
            "in the middle",
            [done("a"), running("b")],
            [State::Done, State::Failed],
            Some(at(30)),
        ),
        (
            "between",
            [done("a"), step("b", State::Waiting)],
            [State::Done, State::Failed],
            None,
        ),
        (
            "after a failure",
            [step("a", State::Failed), step("b", State::Waiting)],
            [State::Failed, State::Waiting],
            None,
        ),
        (
            "at the end",
            [done("a"), done("b")],
            [State::Done, State::Done],
            Some(at(12)),
        ),
    ] {
        let mut row = run(&shop, id, 10);
        row.steps = steps.into();
        table.add_run(&row, &BTreeMap::new()).unwrap();
        table.interrupt_run(&row.id, "It ended", at(30)).unwrap();
        let after = table.run(&row.id).unwrap();
        let known: Vec<_> = after.steps.iter().map(|it| it.state).collect();
        assert_eq!(known, states, "{id}");
        let last = usize::from(states[0] != State::Failed);
        assert_eq!(after.steps[last].ended, ended, "{id}");
        let is_done = states == [State::Done, State::Done];
        assert_eq!(after.state == State::Done, is_done, "{id}");
        assert_eq!(after.ended, Some(at(30)));
    }
    assert_eq!(table.running_runs().unwrap(), []);
}

#[test]
fn a_page_reads_runs_and_nothing_private_of_them() {
    let world = World::new();
    let shop = world.workspace("shop");
    let row = run(&shop, "r", 0);
    world.table.add_run(&row, &BTreeMap::new()).unwrap();
    world.table.set_run_step(&row.id, &done("a")).unwrap();
    world.table.set_run_step(&row.id, &done("b")).unwrap();
    world.table.end_run(&row.id, State::Done, at(3600)).unwrap();
    let workspace = shop.as_str();
    let expected = [
        "r",
        "w",
        workspace,
        "",
        "Research",
        "done",
        "1970-01-01 00:00:00",
        "1970-01-01 01:00:00",
        "0.5",
    ];
    let mut queries = world
        .records()
        .queries(Owner {
            workspace: shop.clone(),
            project: None,
        })
        .unwrap();
    let runs = queries.rows("select * from runs", 9).unwrap().rows;
    let read: Vec<_> = runs[0].iter().map(ToString::to_string).collect();
    assert_eq!(
        (runs.len(), &read[..]),
        (1, &expected.map(str::to_string)[..])
    );
    for sql in [
        "select * from run",
        "select output from run_step",
        "with runs as (select output from run_step) select * from runs",
        "with runs as (select error from run_step) select * from runs",
        "with runs as (select definition from run) select * from runs",
        "with runs as (select input from run) select * from runs",
        "with runs as (select definition from workflow) select * from runs",
    ] {
        let error = queries.rows(sql, 9).unwrap_err().to_string();
        assert!(!error.contains("secret"), "{sql}: {error}");
    }
}

#[test]
fn workflows_and_runs_wait_for_a_workspace_that_was_removed() {
    let world = World::new();
    let shop = world.workspace("shop");
    let table = &world.table;
    table.save_workflow(&workflow(&shop, "w")).unwrap();
    table
        .add_run(&run(&shop, "r", 10), &BTreeMap::new())
        .unwrap();
    world.workspaces().remove(&shop).unwrap();
    assert!(table.workflow(&WorkflowId::new("w")).is_err());
    assert!(table.run(&RunId::new("r")).is_err());
    // It can end meanwhile.
    table
        .end_run(&RunId::new("r"), State::Failed, at(11))
        .unwrap();

    let again = world.workspace("shop");
    assert_eq!(table.workflows(&again).unwrap().len(), 1);
    let runs = table.runs(&again).unwrap();
    assert_eq!(runs[0].state, State::Failed);
}

//! Workflows and their runs in the database.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[allow(dead_code, reason = "the other tests use the rest")]
mod support;

use std::time::{Duration, SystemTime};

use domain::{ErrorKind, ProjectId, RunId, State, WorkflowId};
use record::Owner;
use serde_json::json;
use store::{RunRow, StepRow, Store, WorkflowRow};
use support::World;
use workspace::Store as _;

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn workflow(owner: &Owner, id: &str) -> WorkflowRow {
    WorkflowRow {
        id: WorkflowId::new(id),
        owner: owner.clone(),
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

fn run(owner: &Owner, id: &str, started: u64) -> RunRow {
    RunRow {
        id: RunId::new(id),
        workflow: WorkflowId::new("w"),
        workspace: owner.workspace.clone(),
        project: ProjectId::new("p"),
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
    let store = &world.store;
    let mut row = workflow(&shop, "a");
    store.save_workflow(&row).unwrap();
    store.save_workflow(&workflow(&other, "b")).unwrap();
    row.definition = json!({ "steps": [1] });
    store.save_workflow(&row).unwrap();
    assert_eq!(store.workflows(&shop.workspace).unwrap(), [row.clone()]);
    assert_eq!(store.workflow(&row.id).unwrap(), row);

    // It cannot be taken to another workspace, nor be of none.
    assert!(store.save_workflow(&workflow(&other, "a")).is_err());
    let nowhere = Owner {
        workspace: domain::WorkspaceId::new("nowhere"),
        project: None,
    };
    let error = store.save_workflow(&workflow(&nowhere, "c")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);

    store.remove_workflow(&row.id).unwrap();
    for result in [
        store.remove_workflow(&row.id),
        store.workflow(&row.id).map(drop),
    ] {
        assert_eq!(result.unwrap_err().kind, ErrorKind::NotFound);
    }
}

#[test]
fn a_run_is_kept_step_after_step() {
    let world = World::new();
    let shop = world.workspace("shop");
    let store = &world.store;
    let mut row = run(&shop, "r", 10);
    store.add_run(&row).unwrap();
    store.add_run(&run(&shop, "newer", 20)).unwrap();
    assert_eq!(store.run(&row.id).unwrap(), row);
    let refused = store.archive_run(&row.id).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Refused);

    row.steps[0] = done("a");
    store.set_run_step(&row.id, &row.steps[0]).unwrap();
    // Also after a restart.
    let store = Store::open(&world.database()).unwrap();
    assert_eq!(store.run(&row.id).unwrap(), row);
    assert_eq!(store.running_runs().unwrap().len(), 2);

    store.end_run(&row.id, State::Cancelled, at(15)).unwrap();
    store.archive_run(&row.id).unwrap();
    (row.state, row.ended, row.is_archived) = (State::Cancelled, Some(at(15)), true);
    let runs = store.runs(&shop.workspace).unwrap();
    assert_eq!(runs[0].id, RunId::new("newer"));
    row.steps[0].output = None;
    assert_eq!(runs[1], row, "the list has no outputs");
    assert_eq!(store.runs_ended_before(at(16)).unwrap(), [row.id]);
    assert_eq!(store.runs_ended_before(at(15)).unwrap(), []);

    let nobody = RunId::new("nobody");
    for result in [
        store.archive_run(&nobody),
        store.set_run_step(&nobody, &done("a")),
        store.end_run(&nobody, State::Done, at(1)),
        store.run(&nobody).map(drop),
    ] {
        assert_eq!(result.unwrap_err().kind, ErrorKind::NotFound);
    }
}

#[test]
fn an_interrupted_run_says_so_on_a_step() {
    let world = World::new();
    let shop = world.workspace("shop");
    let store = &world.store;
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
        store.add_run(&row).unwrap();
        store.interrupt_run(&row.id, "It ended", at(30)).unwrap();
        let after = store.run(&row.id).unwrap();
        let known: Vec<_> = after.steps.iter().map(|it| it.state).collect();
        assert_eq!(known, states, "{id}");
        let last = usize::from(states[0] != State::Failed);
        assert_eq!(after.steps[last].ended, ended, "{id}");
        let is_done = states == [State::Done, State::Done];
        assert_eq!(after.state == State::Done, is_done, "{id}");
        assert_eq!(after.ended, Some(at(30)));
    }
    assert_eq!(store.running_runs().unwrap(), []);
}

#[test]
fn a_page_reads_runs_and_nothing_private_of_them() {
    let world = World::new();
    let shop = world.workspace("shop");
    let row = run(&shop, "r", 0);
    world.store.add_run(&row).unwrap();
    world.store.set_run_step(&row.id, &done("a")).unwrap();
    world.store.set_run_step(&row.id, &done("b")).unwrap();
    world.store.end_run(&row.id, State::Done, at(3600)).unwrap();
    let workspace = shop.workspace.as_str();
    let expected = [
        "r",
        "w",
        workspace,
        "p",
        "Research",
        "done",
        "1970-01-01 00:00:00",
        "1970-01-01 01:00:00",
        "0.5",
    ];
    let mut queries = world.records().queries(shop.clone()).unwrap();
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
    let store = &world.store;
    store.save_workflow(&workflow(&shop, "w")).unwrap();
    store.add_run(&run(&shop, "r", 10)).unwrap();
    world.workspaces().remove(&shop.workspace).unwrap();
    assert!(store.workflow(&WorkflowId::new("w")).is_err());
    assert!(store.run(&RunId::new("r")).is_err());
    // It can end meanwhile.
    store
        .end_run(&RunId::new("r"), State::Failed, at(11))
        .unwrap();

    let again = world.workspace("shop");
    assert_eq!(store.workflows(&again.workspace).unwrap().len(), 1);
    let runs = store.runs(&again.workspace).unwrap();
    assert_eq!(runs[0].state, State::Failed);
}

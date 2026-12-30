//! How the engine goes through the steps, with bricks that do what the test wants.

use std::{sync::mpsc, time::Instant};

use domain::ErrorKind;
use serde_json::json;
use tempfile::TempDir;
use workspace::LocalStore;

use super::*;
use crate::brick::Wrong;

const LIMIT: Duration = Duration::from_secs(30);

/// Gives an empty output once the test lets it, or fails, by its settings.
struct Act {
    /// The ids of the steps that wait, with what lets them go on.
    waiting: Mutex<mpsc::Sender<mpsc::Sender<()>>>,
}

impl Brick for Act {
    fn info(&self) -> BrickInfo {
        BrickInfo {
            name: "act".to_string(),
            description: String::new(),
            settings: json!({ "type": "string" }),
            is_paid: false,
        }
    }

    fn check(&self, _: &Plan) -> Vec<Wrong> {
        Vec::new()
    }

    fn run(&self, plan: &Plan, work: &Work) -> std::result::Result<Value, String> {
        *work.cost_usd.lock() = 0.5;
        match plan.settings.as_str().unwrap() {
            "wait" => {
                let (go, may_go) = mpsc::channel();
                let stopped = go.clone();
                work.stop.on_stop(move || {
                    if stopped.send(()).is_err() {
                        println!("the step has ended already");
                    }
                });
                self.waiting.lock().send(go).unwrap();
                may_go.recv_timeout(LIMIT).unwrap();
                if work.stop.is_stopped() {
                    Err("It was stopped".to_string())
                } else {
                    Ok(json!({}))
                }
            }
            "fail" => Err("It cannot".to_string()),
            "panic" => panic!("the test wants it"),
            _ => Ok(json!({})),
        }
    }
}

struct Test {
    folder: TempDir,
    store: Store,
    owner: Owner,
    engine: Engine,
    waiting: mpsc::Receiver<mpsc::Sender<()>>,
}

fn engine_over(
    folder: &Path,
    store: &Store,
) -> (Engine, mpsc::Receiver<mpsc::Sender<()>>) {
    let (sender, waiting) = mpsc::channel();
    let act = Act {
        waiting: Mutex::new(sender),
    };
    let engine = Engine::with_bricks(
        vec![Box::new(act)],
        (store.clone(), Records::new(store.database().clone())),
        folder.join("schema"),
        folder.join("runs"),
        [Box::new(|_, _| {}), Box::new(|_, _| {})],
    );
    (engine.unwrap(), waiting)
}

impl Test {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("schema")).unwrap();
        let schema = json!({ "type": "object", "properties": { "a": {} } });
        let path = folder.path().join("schema/any.json");
        fs::write(path, schema.to_string()).unwrap();
        let store = Store::open(&folder.path().join("aigent.db")).unwrap();
        let row = LocalStore::new(store.database().clone())
            .add_as("app", folder.path())
            .unwrap();
        let (engine, waiting) = engine_over(folder.path(), &store);
        Self {
            owner: Owner {
                workspace: row.id,
                project: None,
            },
            folder,
            store,
            engine,
            waiting,
        }
    }

    /// Each step is its id, what it does, and the steps it waits for.
    fn save(&self, steps: &[(&str, &str, &[&str])]) -> WorkflowId {
        let steps: Vec<_> = steps
            .iter()
            .map(|(id, does, from)| {
                json!({ "id": id, "brick": "act", "settings": does, "from": from,
                    "output": "any" })
            })
            .collect();
        let definition = json!({ "name": "Test", "steps": steps });
        self.engine.save(None, &self.owner, &definition).unwrap()
    }

    fn start(&self, workflow: &WorkflowId, project: &str) -> Result<RunId> {
        self.engine.start(&Start {
            workflow: workflow.clone(),
            project: ProjectId::new(project),
            worktree: None,
            cwd: self.folder.path().to_path_buf(),
            input: None,
            max_cost_usd: 0.0,
        })
    }

    fn next_waiting(&self) -> mpsc::Sender<()> {
        self.waiting.recv_timeout(LIMIT).unwrap()
    }

    fn end_of(&self, run: &RunId) -> RunRow {
        let started = Instant::now();
        loop {
            let row = self.store.run(run).unwrap();
            // It is written before the engine forgets it.
            if row.state != State::Running && self.engine.stop(run).is_err() {
                return row;
            }
            assert!(started.elapsed() < LIMIT, "{row:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn states(row: &RunRow) -> Vec<State> {
    row.steps.iter().map(|it| it.state).collect()
}

#[test]
fn only_so_many_steps_run_at_once() {
    let test = Test::new();
    let workflow = test.save(&[
        ("a", "wait", &[]),
        ("b", "wait", &[]),
        ("c", "wait", &[]),
        ("d", "wait", &[]),
        ("e", "wait", &[]),
        ("f", "give", &["a", "b", "c", "d", "e"]),
    ]);
    let run = test.start(&workflow, "p").unwrap();
    let first: Vec<_> = (0..4).map(|_| test.next_waiting()).collect();
    let of_state = |state: State| {
        let row = test.store.run(&run).unwrap();
        states(&row).into_iter().filter(|it| *it == state).count()
    };
    assert_eq!((of_state(State::Running), of_state(State::Waiting)), (4, 2));
    assert!(test.waiting.try_recv().is_err());

    first[0].send(()).unwrap();
    let fifth = test.next_waiting();
    assert_eq!((of_state(State::Running), of_state(State::Done)), (4, 1));
    for go in first[1..].iter().chain([&fifth]) {
        go.send(()).unwrap();
    }
    let row = test.end_of(&run);
    assert_eq!(
        (states(&row), row.state),
        (vec![State::Done; 6], State::Done)
    );
    let last = row.steps[5].started.unwrap();
    assert!(row.steps[..5].iter().all(|it| it.ended.unwrap() <= last));
}

#[test]
fn after_a_failure_what_runs_ends_and_nothing_else_begins() {
    for (does, reason) in [("fail", "It cannot"), ("panic", "has a fault")] {
        let test = Test::new();
        let workflow = test.save(&[
            ("a", "wait", &[]),
            ("b", does, &[]),
            ("after_a", "give", &["a"]),
            ("after_b", "give", &["b"]),
        ]);
        let run = test.start(&workflow, "p").unwrap();
        let go = test.next_waiting();
        let started = Instant::now();
        while test.store.run(&run).unwrap().steps[1].state != State::Failed {
            assert!(started.elapsed() < LIMIT);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(test.store.run(&run).unwrap().state, State::Running);
        go.send(()).unwrap();
        let row = test.end_of(&run);
        let expected = [State::Done, State::Failed, State::Waiting, State::Waiting];
        assert_eq!((states(&row), row.state), (expected.into(), State::Failed));
        let error = row.steps[1].error.as_deref().unwrap();
        assert!(error.contains(reason), "{error}");
        assert_eq!(row.steps[1].cost_usd, 0.5, "a failed step is paid for too");
        // The lock and the folder of the run are free.
        assert!(
            !test
                .folder
                .path()
                .join(format!("runs/{run}/empty"))
                .exists()
        );
    }
}

#[test]
fn a_workflow_runs_once_at_a_time_in_a_project() {
    let test = Test::new();
    let workflow = test.save(&[("a", "wait", &[])]);
    let run = test.start(&workflow, "p").unwrap();
    let go = test.next_waiting();
    let error = test.start(&workflow, "p").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused);
    let other = test.start(&workflow, "q").unwrap();
    let go_other = test.next_waiting();
    // A change of the workflow does not reach the runs.
    let changed = json!({ "name": "New", "steps": [{ "id": "z", "brick": "act",
        "settings": "give", "output": "any" }] });
    test.engine
        .save(Some(&workflow), &test.owner, &changed)
        .unwrap();
    go.send(()).unwrap();
    assert_eq!(test.end_of(&run).steps[0].step, "a");
    let again = test.start(&workflow, "p").unwrap();
    assert_eq!(test.end_of(&again).steps[0].step, "z");

    test.engine.stop_all(&test.owner.workspace);
    assert_eq!(test.end_of(&other).state, State::Cancelled);
    // It has heard of the stop first.
    drop(go_other);

    let missing = WorkflowId::new("nothing");
    let error = test.start(&missing, "p").unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
    let error = test.engine.stop(&RunId::new("nothing")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
}

#[test]
fn another_engine_leaves_a_run_that_goes_on() {
    let test = Test::new();
    let workflow = test.save(&[("a", "wait", &[])]);
    let run = test.start(&workflow, "p").unwrap();
    let go = test.next_waiting();
    // Another Aigent over the same home folder starts.
    drop(engine_over(test.folder.path(), &test.store));
    assert_eq!(test.store.run(&run).unwrap().state, State::Running);
    go.send(()).unwrap();
    assert_eq!(test.end_of(&run).state, State::Done);
}

#[test]
fn what_was_said_long_ago_is_deleted_and_the_run_stays() {
    let test = Test::new();
    let workflow = test.save(&[("a", "give", &[])]);
    let runs = [10, 40].map(|days| {
        let run = test.start(&workflow, "p").unwrap();
        test.end_of(&run);
        let ended = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        test.store.end_run(&run, State::Done, ended).unwrap();
        run
    });
    let folder = |run: &RunId| test.folder.path().join(format!("runs/{run}"));
    assert!(folder(&runs[0]).is_dir() && folder(&runs[1]).is_dir());
    drop(engine_over(test.folder.path(), &test.store));
    let started = Instant::now();
    while folder(&runs[1]).exists() {
        assert!(started.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(folder(&runs[0]).is_dir());
    assert_eq!(test.store.run(&runs[1]).unwrap().state, State::Done);
    assert_eq!(test.engine.said(&runs[1], "a").unwrap(), []);
}

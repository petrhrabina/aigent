//! How the engine goes through the steps, with bricks that do what the test wants.

use std::{collections::BTreeMap, sync::mpsc, time::Instant};

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::brick::Wrong;
use crate::{BrickInfo, table::StepRow};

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
    database: Database,
    workspace: WorkspaceId,
    engine: LocalEngine,
    waiting: mpsc::Receiver<mpsc::Sender<()>>,
}

fn engine_over(
    folder: &Path,
    database: &Database,
) -> (LocalEngine, mpsc::Receiver<mpsc::Sender<()>>) {
    let (sender, waiting) = mpsc::channel();
    let act = Act {
        waiting: Mutex::new(sender),
    };
    let environment = process::Environment::inherited();
    let setup = Setup {
        database: database.clone(),
        records: Records::new(database.clone()),
        worktrees: worktree::LocalStore::new(
            database.clone(),
            workspace::LocalStore::new(database.clone()),
            fs::Watches::new().unwrap(),
            environment,
        ),
        folders: Folders {
            schemas: folder.join("schema"),
            pages: folder.join("pages"),
            runs: folder.join("runs"),
        },
        claude: Arc::new(|| Err("No test asks Claude".to_string())),
        variables: Box::new(|_| None),
    };
    let pages = Pages {
        records: setup.records.clone(),
        folder: setup.folders.pages.clone(),
        workspaces: workspace::LocalStore::new(database.clone()),
        projects: project::LocalStore::new(database.clone()),
    };
    let pages = Arc::new(pages);
    let engine = LocalEngine::with_bricks(vec![Box::new(act)], pages, setup);
    (engine.unwrap(), waiting)
}

impl Test {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("schema")).unwrap();
        let schema = json!({ "type": "object", "properties": { "a": {} } });
        let path = folder.path().join("schema/any.json");
        fs::write(path, schema.to_string()).unwrap();
        let database = Database::open(&folder.path().join("aigent.db")).unwrap();
        let row = workspace::LocalStore::new(database.clone())
            .add_as("app", folder.path())
            .unwrap();
        let (engine, waiting) = engine_over(folder.path(), &database);
        Self {
            workspace: row.id,
            folder,
            database,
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
        self.engine
            .keep(None, &self.workspace, &definition)
            .unwrap()
    }

    /// `folder` is that of a worktree, without it the run is in the main one.
    fn start(
        &self,
        workflow: &WorkflowId,
        folder: Option<&str>,
    ) -> Result<RunId, Error> {
        let new = NewRun {
            workflow: workflow.clone(),
            worktree: folder.map(worktree::WorktreeId::new),
            input: None,
            max_cost_usd: 0.0,
        };
        self.engine.begin(&new, self.folder.path().to_path_buf())
    }

    fn row(&self, run: &RunId) -> RunRow {
        self.engine.shared.table.run(run).unwrap()
    }

    fn next_waiting(&self) -> mpsc::Sender<()> {
        self.waiting.recv_timeout(LIMIT).unwrap()
    }

    fn end_of(&self, run: &RunId) -> RunRow {
        let started = Instant::now();
        loop {
            let row = self.row(run);
            // It is written before the engine forgets it.
            if row.state != State::Running && self.engine.ask_to_stop(run).is_err() {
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
    let run = test.start(&workflow, None).unwrap();
    let first: Vec<_> = (0..4).map(|_| test.next_waiting()).collect();
    let of_state = |state: State| {
        let row = test.row(&run);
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
        let run = test.start(&workflow, None).unwrap();
        let go = test.next_waiting();
        let started = Instant::now();
        while test.row(&run).steps[1].state != State::Failed {
            assert!(started.elapsed() < LIMIT);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(test.row(&run).state, State::Running);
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
fn a_workflow_runs_once_at_a_time_in_a_folder() {
    let test = Test::new();
    let workflow = test.save(&[("a", "wait", &[])]);
    let run = test.start(&workflow, None).unwrap();
    let go = test.next_waiting();
    let error = test.start(&workflow, None).unwrap_err();
    assert!(matches!(error, Error::Running), "{error}");
    let other = test.start(&workflow, Some("/other")).unwrap();
    let go_other = test.next_waiting();
    // A change of the workflow does not reach the runs.
    let changed = json!({ "name": "New", "steps": [{ "id": "z", "brick": "act",
        "settings": "give", "output": "any" }] });
    test.engine
        .keep(Some(&workflow), &test.workspace, &changed)
        .unwrap();
    go.send(()).unwrap();
    assert_eq!(test.end_of(&run).steps[0].step, "a");
    let again = test.start(&workflow, None).unwrap();
    assert_eq!(test.end_of(&again).steps[0].step, "z");

    test.engine.stop_all(&test.workspace);
    assert_eq!(test.end_of(&other).state, State::Cancelled);
    // It has heard of the stop first.
    drop(go_other);

    let missing = WorkflowId::new("nothing");
    let error = test.start(&missing, None).unwrap_err();
    assert!(matches!(error, Error::NoWorkflow(_)), "{error}");
    let error = test.engine.ask_to_stop(&RunId::new("nothing")).unwrap_err();
    assert!(matches!(error, Error::NoRun(_)), "{error}");
}

#[test]
fn another_engine_leaves_a_run_that_goes_on() {
    let test = Test::new();
    let workflow = test.save(&[("a", "wait", &[])]);
    let run = test.start(&workflow, None).unwrap();
    let go = test.next_waiting();
    // Another Aigent over the same home folder starts.
    drop(engine_over(test.folder.path(), &test.database));
    assert_eq!(test.row(&run).state, State::Running);
    go.send(()).unwrap();
    assert_eq!(test.end_of(&run).state, State::Done);
}

#[test]
fn what_was_said_long_ago_is_deleted_and_the_run_stays() {
    let test = Test::new();
    let workflow = test.save(&[("a", "give", &[])]);
    let runs = [10, 40].map(|days| {
        let run = test.start(&workflow, None).unwrap();
        test.end_of(&run);
        let ended = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        test.engine
            .shared
            .table
            .end_run(&run, State::Done, ended)
            .unwrap();
        run
    });
    let folder = |run: &RunId| test.folder.path().join(format!("runs/{run}"));
    assert!(folder(&runs[0]).is_dir() && folder(&runs[1]).is_dir());
    drop(engine_over(test.folder.path(), &test.database));
    let started = Instant::now();
    while folder(&runs[1]).exists() {
        assert!(started.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(folder(&runs[0]).is_dir());
    assert_eq!(test.row(&runs[1]).state, State::Done);
    assert_eq!(test.engine.said(&runs[1], "a").unwrap(), []);
}

/// One that was killed has written nothing about its end.
#[test]
fn a_run_of_a_process_that_was_killed_is_over_and_does_not_go_on() {
    let test = Test::new();
    let workflow = test.save(&[("a", "give", &[])]);
    let run = test.start(&workflow, None).unwrap();
    let ended = test.end_of(&run);
    let killed = RunRow {
        id: RunId::new("0d6a5b0e-6f0c-4b53-9c3e-6a4e1a0f7a11"),
        state: State::Running,
        ended: None,
        steps: vec![StepRow {
            state: State::Running,
            ended: None,
            ..ended.steps[0].clone()
        }],
        ..ended
    };
    test.engine
        .shared
        .table
        .add_run(&killed, &BTreeMap::new())
        .unwrap();
    let (engine, waiting) = engine_over(test.folder.path(), &test.database);
    let row = test.row(&killed.id);
    assert_eq!(
        (row.state, states(&row)),
        (State::Failed, vec![State::Failed])
    );
    let error = row.steps[0].error.as_deref().unwrap();
    assert!(error.contains("Aigent has ended"), "{error}");
    let stopped = engine.ask_to_stop(&killed.id).unwrap_err();
    assert!(matches!(stopped, Error::Ended), "{stopped}");
    assert!(waiting.try_recv().is_err(), "nothing began");
}

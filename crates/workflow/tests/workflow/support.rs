//! A home folder with schemas and pages, and an engine over it.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use claude_agent::{Claude, Message, Settings};
use domain::{BackendError, ProjectId, RunId, State, WorkflowId};
use futures::executor::block_on;
use record::{Owner, Records};
use serde_json::{Value, json};
use store::{RunRow, Store};
use tempfile::TempDir;
use workflow::{ClaudeSource, Engine, Setup, Start};
use workspace::LocalStore;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(60);

/// The value of the variable `TOKEN`.
pub const SECRET: &str = "s3cr3t-0f-the-test";

pub struct World {
    folder: TempDir,
    pub store: Store,
    /// The project `p` of a workspace.
    pub owner: Owner,
    /// How many times Claude was asked for.
    pub asked: Arc<Mutex<usize>>,
}

/// The names of properties with their types, all of them required.
pub fn shape(properties: &[(&str, Value)]) -> Value {
    let names: Vec<_> = properties.iter().map(|(name, _)| *name).collect();
    let properties: serde_json::Map<_, _> = properties
        .iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect();
    json!({ "type": "object", "properties": properties, "required": names })
}

pub fn text() -> Value {
    json!({ "type": "string" })
}

pub fn texts() -> Value {
    json!({ "type": "array", "items": text() })
}

pub fn whole() -> Value {
    json!({ "type": "integer" })
}

impl World {
    pub fn new(schemas: &[(&str, Value)]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["app", "schema", "pages", "runs", "claude"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        for (name, schema) in schemas {
            let path = folder.path().join(format!("schema/{name}.json"));
            fs::write(path, schema.to_string()).unwrap();
        }
        let store = Store::open(&folder.path().join("aigent.db")).unwrap();
        let row = LocalStore::new(store.database().clone())
            .add_as("app", &folder.path().join("app"))
            .unwrap();
        Self {
            owner: Owner {
                workspace: row.id,
                project: Some(ProjectId::new("p")),
            },
            folder,
            store,
            asked: Arc::default(),
        }
    }

    pub fn records(&self) -> Records {
        Records::new(self.store.database().clone())
    }

    pub fn root(&self) -> PathBuf {
        self.folder.path().canonicalize().unwrap()
    }

    pub fn cwd(&self) -> PathBuf {
        self.root().join("app")
    }

    pub fn page(&self, name: &str, template: &str) {
        let path = self.root().join(format!("pages/{name}.mdx"));
        fs::write(path, template).unwrap();
    }

    /// The application starts.
    pub fn open(&self) -> Engine {
        let setup = Setup {
            store: self.store.clone(),
            records: self.records(),
            schemas: self.root().join("schema"),
            pages: self.root().join("pages"),
            runs: self.root().join("runs"),
            claude: self.claude(),
            variables: Box::new(|name| {
                (name == "TOKEN").then(|| SECRET.to_string())
            }),
            changed: Box::new(|_, _| {}),
            ended: Box::new(|_, _| {}),
        };
        Engine::open(setup).unwrap()
    }

    fn claude(&self) -> ClaudeSource {
        let running: Mutex<Option<Claude>> = Mutex::default();
        let (config, asked) = (self.root().join("claude"), self.asked.clone());
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../claude_agent/src/testing.ts");
        Arc::new(move || {
            *asked.lock().unwrap() += 1;
            let mut running = running.lock().unwrap();
            if let Some(claude) = &*running {
                return Ok(claude.clone());
            }
            let settings = Settings {
                claude_code: Some(stand_in.clone()),
                env: vec![("CLAUDE_CONFIG_DIR".into(), config.clone().into())],
                ..Settings::default()
            };
            let claude = block_on(Claude::start(settings)).map_err(|error| {
                BackendError::failed("Claude did not start", error)
            })?;
            Ok(running.insert(claude).clone())
        })
    }

    pub fn save(&self, engine: &Engine, definition: &Value) -> WorkflowId {
        engine.save(None, &self.owner, definition).unwrap()
    }

    pub fn start(&self, engine: &Engine, workflow: &WorkflowId) -> RunId {
        self.start_with(engine, workflow, None).unwrap()
    }

    pub fn start_with(
        &self,
        engine: &Engine,
        workflow: &WorkflowId,
        input: Option<Value>,
    ) -> domain::Result<RunId> {
        engine.start(&Start {
            workflow: workflow.clone(),
            project: ProjectId::new("p"),
            worktree: None,
            cwd: self.cwd(),
            input,
            max_cost_usd: 10.0,
        })
    }

    /// Saves the steps as a workflow, runs it and waits for its end.
    pub fn run(&self, engine: &Engine, steps: &Value) -> RunRow {
        let definition = json!({ "name": "Test", "steps": steps });
        let workflow = self.save(engine, &definition);
        self.end_of(&self.start(engine, &workflow))
    }

    pub fn end_of(&self, run: &RunId) -> RunRow {
        self.wait(run, |it| it.state != State::Running)
    }

    pub fn wait(&self, run: &RunId, is_there: impl Fn(&RunRow) -> bool) -> RunRow {
        let started = Instant::now();
        loop {
            let row = self.store.run(run).unwrap();
            if is_there(&row) {
                return row;
            }
            assert!(started.elapsed() < LIMIT, "{row:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

pub fn states(row: &RunRow) -> Vec<State> {
    row.steps.iter().map(|it| it.state).collect()
}

/// What Claude has answered in the step, and what it was asked.
pub fn conversation(
    engine: &Engine,
    run: &RunId,
    step: &str,
) -> (String, Vec<String>) {
    let messages = engine.said(run, step).unwrap();
    let asked = match messages.first() {
        Some(Message::User(asked)) => asked.message.content.text(),
        other => panic!("the first message is not the question: {other:?}"),
    };
    let answers = messages.iter().filter_map(|message| match message {
        Message::Assistant(answer) => Some(answer.text()),
        _ => None,
    });
    (asked, answers.collect())
}

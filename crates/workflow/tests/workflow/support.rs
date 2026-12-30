//! A home folder with schemas and pages, and an engine over it.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use claude_agent::{Claude, Message, Settings};
use db::Database;
use futures::executor::block_on;
use process::Environment;
use project::{ProjectId, Store as _};
use record::{Owner, Records};
use root::Roots;
use serde_json::{Value, json};
use tempfile::TempDir;
use workflow::{
    ClaudeSource, Engine as _, Error, Folders, LocalEngine, NewRun, Run, RunId,
    Setup, State, WorkflowId,
};

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(60);

/// The value of the variable `TOKEN`.
pub const SECRET: &str = "s3cr3t-0f-the-test";

pub struct World {
    folder: TempDir,
    database: Database,
    /// A project of a workspace.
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
        let database = Database::open(&folder.path().join("aigent.db")).unwrap();
        let main = folder.path().canonicalize().unwrap().join("app");
        let workspaces = workspace::LocalStore::new(database.clone());
        let row = workspaces.add_as("app", &main).unwrap();
        let projects = project::LocalStore::new(database.clone());
        let project = projects.add(&main, "Returns", "").unwrap();
        Self {
            owner: Owner {
                workspace: row.id,
                project: Some(project.id),
            },
            folder,
            database,
            asked: Arc::default(),
        }
    }

    pub fn records(&self) -> Records {
        Records::new(self.database.clone())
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

    pub fn projects(&self) -> project::LocalStore {
        project::LocalStore::new(self.database.clone())
    }

    pub fn project(&self) -> ProjectId {
        self.owner.project.clone().unwrap()
    }

    /// The application starts.
    pub fn open(&self) -> LocalEngine {
        let environment = Environment::inherited();
        let setup = Setup {
            database: self.database.clone(),
            records: self.records(),
            worktrees: worktree::LocalStore::new(
                self.database.clone(),
                self.projects(),
                workspace::LocalStore::new(self.database.clone()),
                Roots::new(root::IDLE, environment.clone()),
                environment,
            ),
            folders: Folders {
                schemas: self.root().join("schema"),
                pages: self.root().join("pages"),
                runs: self.root().join("runs"),
            },
            claude: self.claude(),
            variables: Box::new(|name| {
                (name == "TOKEN").then(|| SECRET.to_string())
            }),
        };
        LocalEngine::open(setup).unwrap()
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
            let claude = block_on(Claude::start(settings))
                .map_err(|error| error.to_string())?;
            Ok(running.insert(claude).clone())
        })
    }

    pub fn save(&self, engine: &LocalEngine, definition: &Value) -> WorkflowId {
        engine.save(&self.owner, None, definition).unwrap()
    }

    pub fn start(&self, engine: &LocalEngine, workflow: &WorkflowId) -> RunId {
        self.start_with(engine, workflow, None).unwrap()
    }

    pub fn start_with(
        &self,
        engine: &LocalEngine,
        workflow: &WorkflowId,
        input: Option<Value>,
    ) -> Result<RunId, Error> {
        engine.start(&NewRun {
            workflow: workflow.clone(),
            project: self.project(),
            worktree: None,
            input,
            max_cost_usd: 10.0,
        })
    }

    /// Saves the steps as a workflow, runs it and waits for its end.
    pub fn run(&self, engine: &LocalEngine, steps: &Value) -> Run {
        let definition = json!({ "name": "Test", "steps": steps });
        let workflow = self.save(engine, &definition);
        end_of(engine, &self.start(engine, &workflow))
    }
}

pub fn end_of(engine: &LocalEngine, run: &RunId) -> Run {
    wait(engine, run, |it| it.state != State::Running)
}

pub fn wait(
    engine: &LocalEngine,
    run: &RunId,
    is_there: impl Fn(&Run) -> bool,
) -> Run {
    let started = Instant::now();
    loop {
        let found = engine.run(run).unwrap();
        if is_there(&found) {
            return found;
        }
        assert!(started.elapsed() < LIMIT, "{found:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

pub fn states(row: &Run) -> Vec<State> {
    row.steps.iter().map(|it| it.state).collect()
}

/// What Claude has answered in the step, and what it was asked.
pub fn conversation(
    engine: &LocalEngine,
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

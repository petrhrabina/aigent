//! A home folder with schemas and pages, and an engine over it.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use claude_agent::{Claude, Message, Settings};
use db::Database;
use fs::Watches;
use futures::executor::block_on;
use process::Environment;
use project::{ProjectId, Store as _};
use record::{Owner, Records};
use serde_json::{Value, json};
use tempfile::TempDir;
use workflow::{
    ClaudeSource, Engine as _, Error, Folders, LocalEngine, NewRun, Run, RunId,
    Setup, State, WorkflowId,
};
use workspace::WorkspaceId;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(60);

/// The value of the variable `TOKEN`.
pub const SECRET: &str = "s3cr3t-0f-the-test";

pub struct World {
    folder: TempDir,
    database: Database,
    pub workspace: WorkspaceId,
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
        Self {
            workspace: row.id,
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

    /// A page of each project.
    pub fn page_of_projects(&self, name: &str, template: &str) {
        fs::create_dir_all(self.root().join("pages/projects")).unwrap();
        self.page(&format!("projects/{name}"), template);
    }

    pub fn projects(&self) -> project::LocalStore {
        project::LocalStore::new(self.database.clone())
    }

    /// Makes a project of the workspace.
    pub fn project(&self, name: &str, description: &str) -> ProjectId {
        let added = self.projects().add(&self.cwd(), name, description);
        added.unwrap().id
    }

    /// For whom the workspace writes records.
    pub fn owner(&self) -> Owner {
        Owner {
            workspace: self.workspace.clone(),
            project: None,
        }
    }

    /// Changes the database as an older Aigent could have left it.
    pub fn write(&self, sql: &str) {
        let sql = sql.to_string();
        let written = self.database.write(move |it| {
            it.execute_batch(&sql)?;
            Ok::<_, Error>(())
        });
        written.unwrap();
    }

    /// The only value that the query has, from the database itself.
    pub fn read(&self, sql: &str) -> Option<String> {
        let read = self
            .database
            .read(|it| it.query_row(sql, [], |row| row.get(0)));
        read.unwrap()
    }

    /// The application starts.
    pub fn open(&self) -> LocalEngine {
        let environment = Environment::inherited();
        let setup = Setup {
            database: self.database.clone(),
            records: self.records(),
            worktrees: worktree::LocalStore::new(
                self.database.clone(),
                workspace::LocalStore::new(self.database.clone()),
                Watches::new().unwrap(),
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
            .join("../../sidecar/claude/src/testing.ts");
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
        engine.save(&self.workspace, None, definition).unwrap()
    }

    /// Saves the steps as a workflow, runs it and waits for its end.
    pub fn run(&self, engine: &LocalEngine, steps: &Value) -> Run {
        let definition = json!({ "name": "Test", "steps": steps });
        let workflow = self.save(engine, &definition);
        end_of(engine, &start(engine, &workflow))
    }
}

pub fn start(engine: &LocalEngine, workflow: &WorkflowId) -> RunId {
    start_with(engine, workflow, None).unwrap()
}

/// In the main folder.
pub fn start_with(
    engine: &LocalEngine,
    workflow: &WorkflowId,
    input: Option<Value>,
) -> Result<RunId, Error> {
    engine.start(&NewRun {
        workflow: workflow.clone(),
        worktree: None,
        input,
        max_cost_usd: 10.0,
    })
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

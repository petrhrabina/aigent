//! Workflows and their runs in the words of the window. The crate `workflow` does the work.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use claude_agent::{Claude, Message};
use domain::{
    Agent, BackendError, BackendEvent, BrickInfo, BusyRun, Call, EventSender, Item,
    ItemContent, Joint, Listing, NewRun, ProjectId, Result, Run, RunId, SchemaInfo,
    State, Step, StepRun, Tokens, Tool, ToolCall, ToolState, ToolUse, Trial,
    Workflow, WorkflowId, WorkflowProblem, WorkspaceId, WorktreeId,
};
use paths::Directory;
use process::Environment;
use record::{Owner, Records};
use serde::Deserialize;
use serde_json::Value;
use store::{RunRow, StepRow, Store};
use workflow::{ClaudeSource, Definition, Engine, Setup, Start};
use worktree::Tenant;

use crate::transcript::TranscriptReader;

/// How long the end of the application waits for the runs. Claude tells in it what they have cost.
const TO_END: Duration = Duration::from_secs(6);

/// The brick whose steps have an agent.
const AGENT: &str = "agent";

pub(crate) struct Workflows {
    engine: Engine,
    store: Store,
}

impl Tenant for Workflows {
    fn objection(&self, cwd: &Path) -> Option<String> {
        let runs = self.busy();
        let is_there = |id: &WorktreeId| Path::new(id.as_str()) == cwd;
        let run = runs
            .iter()
            .find(|it| it.worktree.as_ref().is_some_and(is_there));
        run.map(|it| format!("The workflow {} runs in it, stop it first", it.name))
    }

    fn leave(&self, _: &Path) -> bool {
        false
    }
}

impl Workflows {
    pub fn open(
        store: Store,
        records: Records,
        claude: Option<impl Fn() -> Result<Claude> + Send + Sync + 'static>,
        events: EventSender,
        environment: Environment,
    ) -> Result<Self> {
        let folder = |made: std::io::Result<PathBuf>| {
            made.map_err(|error| {
                BackendError::failed("The folder of workflows cannot be used", error)
            })
        };
        let claude: ClaudeSource = match claude {
            Some(claude) => Arc::new(claude),
            None => Arc::new(|| Err(BackendError::not_offered("Claude"))),
        };
        let engine = Engine::open(Setup {
            store: store.clone(),
            records,
            schemas: folder(Directory::schema_directory())?,
            pages: folder(Directory::pages_directory())?,
            runs: folder(Directory::runs_directory())?,
            claude,
            variables: Box::new(move |name| environment.text(name)),
            changed: Box::new({
                let events = events.clone();
                move |workspace, run| {
                    let (workspace, run) = (workspace.clone(), run.clone());
                    events.send(&BackendEvent::RunChanged { workspace, run });
                }
            }),
            ended: Box::new(move |workspace, run| {
                let (workspace, run) = (workspace.clone(), run.clone());
                events.send(&BackendEvent::RunEnded { workspace, run });
            }),
        })?;
        Ok(Self { engine, store })
    }

    pub fn list(&self, workspace: &WorkspaceId) -> Result<Listing<Arc<Workflow>>> {
        let mut listing = Listing::default();
        let schemas = self.engine.schemas()?;
        for row in self.store.workflows(workspace)? {
            match read(&row.name, &row.definition) {
                Ok(it) => {
                    let mut workflow = workflow(row.id, &it);
                    workflow.project = row.owner.project;
                    let input = workflow.input.as_ref().map(|it| &it.name);
                    let known = schemas.iter().find(|it| Some(&it.name) == input);
                    // Without its schema the check says so, and the run does not begin.
                    workflow.input = known.cloned().or(workflow.input);
                    listing.items.push(Arc::new(workflow));
                }
                Err(problem) => listing.problems.push(problem),
            }
        }
        Ok(listing)
    }

    pub fn bricks(&self) -> Vec<BrickInfo> {
        self.engine.bricks()
    }

    pub fn schemas(&self) -> Result<Vec<SchemaInfo>> {
        self.engine.schemas()
    }

    pub fn joints(&self, definition: &Value) -> Vec<Joint> {
        self.engine.joints(definition)
    }

    pub fn busy(&self) -> Vec<BusyRun> {
        self.engine.busy()
    }

    pub fn definition(&self, id: &WorkflowId) -> Result<Value> {
        Ok(self.store.workflow(id)?.definition)
    }

    pub fn workspace_of(&self, id: &WorkflowId) -> Result<WorkspaceId> {
        Ok(self.store.workflow(id)?.owner.workspace)
    }

    pub fn check(
        &self,
        workspace: &WorkspaceId,
        project: Option<&ProjectId>,
        definition: &Value,
    ) -> Result<Vec<WorkflowProblem>> {
        self.engine.check(definition, &owner(workspace, project))
    }

    pub fn save(
        &self,
        workspace: &WorkspaceId,
        project: Option<&ProjectId>,
        id: Option<&WorkflowId>,
        definition: &Value,
    ) -> Result<WorkflowId> {
        self.engine.save(id, &owner(workspace, project), definition)
    }

    pub fn remove(&self, id: &WorkflowId) -> Result<()> {
        self.store.remove_workflow(id)
    }

    pub fn try_step(
        &self,
        workspace: &WorkspaceId,
        project: Option<&ProjectId>,
        cwd: &Path,
        step: &Value,
        input: Option<&Value>,
    ) -> Result<Trial> {
        let owner = owner(workspace, project);
        self.engine.try_step(step, &owner, cwd, input.cloned())
    }

    pub fn start(&self, new: &NewRun, cwd: PathBuf) -> Result<RunId> {
        self.engine.start(&Start {
            workflow: new.workflow.clone(),
            project: new.project.clone(),
            worktree: new.worktree.clone(),
            cwd,
            input: new.input.clone(),
            max_cost_usd: new.max_cost_usd,
        })
    }

    pub fn stop(&self, id: &RunId) -> Result<()> {
        self.engine.stop(id)
    }

    pub fn stop_all(&self, workspace: &WorkspaceId) {
        self.engine.stop_all(workspace);
    }

    pub fn archive(&self, id: &RunId) -> Result<()> {
        self.store.archive_run(id)
    }

    pub fn end(&self) {
        self.engine.end(TO_END);
    }

    pub fn runs(&self, workspace: &WorkspaceId) -> Result<Listing<Run>> {
        let mut listing = Listing::default();
        for row in self.store.runs(workspace)? {
            match read(&row.name, &row.definition) {
                Ok(definition) => listing.items.push(run(row, &definition)),
                Err(problem) => listing.problems.push(problem),
            }
        }
        Ok(listing)
    }

    /// With what the agents have said and done.
    pub fn run(&self, id: &RunId) -> Result<Run> {
        let row = self.store.run(id)?;
        let definition = read(&row.name, &row.definition)?;
        let input = row.input.clone();
        let mut run = run(row, &definition);
        run.input = input;
        for (step, of_step) in run.steps.iter_mut().zip(&definition.steps) {
            let end = step.end();
            let Some(call) = step.calls.first_mut() else {
                continue;
            };
            let messages = self.engine.said(id, &of_step.id)?;
            call.tokens = tokens(&messages);
            let reader = TranscriptReader::stored(&messages);
            call.prompt =
                reader.items().iter().find_map(|item| match &item.content {
                    ItemContent::User(text) => Some(text.clone()),
                    _ => None,
                });
            call.tools = tools(reader.items(), run.started, end);
        }
        Ok(run)
    }
}

fn owner(workspace: &WorkspaceId, project: Option<&ProjectId>) -> Owner {
    Owner {
        workspace: workspace.clone(),
        project: project.cloned(),
    }
}

/// It was right when it was saved, a newer version of the application can think otherwise.
fn read(name: &str, definition: &Value) -> Result<Definition> {
    Definition::deserialize(definition).map_err(|error| {
        let what = format!("The workflow {name} cannot be read");
        BackendError::failed(what, error)
    })
}

fn workflow(id: WorkflowId, definition: &Definition) -> Workflow {
    let is_last = |step: &&workflow::Step| {
        let mut others = definition.steps.iter();
        !others.any(|other| other.needs().any(|it| it == step.id))
    };
    let results = definition.steps.iter().filter(is_last);
    let results: Vec<_> = results.map(|it| it.output.as_str()).collect();
    Workflow {
        id,
        name: definition.name.clone(),
        description: definition.description.clone(),
        result: results.join(", "),
        project: None,
        input: definition.input.as_ref().map(|name| SchemaInfo {
            name: name.clone(),
            schema: Value::Null,
        }),
        steps: definition.steps.iter().map(step).collect(),
    }
}

fn step(step: &workflow::Step) -> Step {
    let setting = |name: &str| {
        let value = step.settings[name].as_str();
        value.unwrap_or_default().to_string()
    };
    let agent = (step.brick == AGENT).then(|| Agent {
        name: step.id.clone(),
        model: setting("model"),
        effort: setting("effort"),
        max_cost_usd: step.max_cost_usd(),
    });
    Step {
        name: step.id.clone(),
        description: match step.description.as_str() {
            "" => step.brick.clone(),
            description => description.to_string(),
        },
        needs: step.needs().map(str::to_string).collect(),
        agents: agent.into_iter().collect(),
    }
}

fn run(row: RunRow, definition: &Definition) -> Run {
    let now = SystemTime::now();
    let steps = row.steps.into_iter().zip(&definition.steps);
    let steps = steps.map(|(step, of)| step_run(step, of, row.started, now));
    Run {
        id: row.id,
        workflow: Arc::new(workflow(row.workflow, definition)),
        project: row.project,
        worktree: row.worktree,
        started: row.started,
        elapsed: between(row.started, row.ended.unwrap_or(now)),
        expected: None,
        state: row.state,
        input: None,
        steps: steps.collect(),
        archived: row.is_archived,
    }
}

fn step_run(
    row: StepRow,
    step: &workflow::Step,
    run_started: SystemTime,
    now: SystemTime,
) -> StepRun {
    let started = row.started.unwrap_or(run_started);
    let ended = match row.state {
        State::Running => now,
        _ => row.ended.unwrap_or(started),
    };
    let (start, elapsed) = (between(run_started, started), between(started, ended));
    // An agent of a workflow is asked once.
    let has_call = step.brick == AGENT && row.started.is_some();
    let call = has_call.then(|| Call {
        agent: 0,
        start,
        elapsed,
        cost_usd: row.cost_usd,
        tokens: Tokens::default(),
        prompt: None,
        tools: Vec::new(),
        is_done: row.state != State::Running,
    });
    StepRun {
        state: row.state,
        start,
        elapsed,
        calls: call.into_iter().collect(),
        output: row.output,
        error: row.error,
    }
}

/// The clock of the computer can be moved back meanwhile.
fn between(from: SystemTime, to: SystemTime) -> Duration {
    to.duration_since(from).unwrap_or(Duration::ZERO)
}

/// The last message has the sum. Without it, as after a crash, it is that of the answers.
fn tokens(messages: &[Message]) -> Tokens {
    let of = |usage: &claude_agent::Usage| Tokens {
        input: usage.input_tokens.unwrap_or(0)
            + usage.cache_creation_input_tokens.unwrap_or(0),
        output: usage.output_tokens.unwrap_or(0),
        cached: usage.cache_read_input_tokens.unwrap_or(0),
    };
    let end = messages.iter().rev().find_map(|message| match message {
        Message::Result(result) => Some(of(&result.usage)),
        _ => None,
    });
    end.unwrap_or_else(|| {
        // Pieces of one answer repeat its numbers, the last piece has the final ones.
        let mut answers: Vec<(&str, Tokens)> = Vec::new();
        for message in messages {
            let Message::Assistant(answer) = message else {
                continue;
            };
            let (id, spent) =
                (answer.message.id.as_str(), of(&answer.message.usage));
            match answers.last_mut() {
                Some((last, tokens)) if *last == id => *tokens = spent,
                _ => answers.push((id, spent)),
            }
        }
        answers.into_iter().map(|(_, tokens)| tokens).sum()
    })
}

/// The tools of the agent, `end` is the end of its step from the start of the run.
fn tools(items: &[Arc<Item>], started: SystemTime, end: Duration) -> Vec<ToolCall> {
    let mut calls = Vec::new();
    add_tools(items, started, end, &mut calls);
    calls.sort_by_key(|it| it.start);
    calls
}

fn add_tools(
    items: &[Arc<Item>],
    started: SystemTime,
    end: Duration,
    calls: &mut Vec<ToolCall>,
) {
    for item in items {
        match &item.content {
            ItemContent::Tool(tool) => {
                let start = item.time.map(|time| between(started, time));
                calls.push(tool_call(tool, start.unwrap_or(end), end));
            }
            ItemContent::Subagent(agent) => {
                add_tools(&agent.items, started, end, calls);
            }
            _ => {}
        }
    }
}

fn tool_call(tool: &ToolUse, start: Duration, end: Duration) -> ToolCall {
    let known = [Tool::Read, Tool::Grep, Tool::Bash, Tool::StructuredOutput];
    let kind = known.into_iter().find(|it| it.name() == tool.name);
    let input = match (kind, tool.subject.as_str()) {
        (Some(_), "") => tool.input.clone(),
        (Some(_), subject) => subject.to_string(),
        (None, subject) => format!("{} {subject}", tool.name),
    };
    ToolCall {
        tool: kind.unwrap_or(Tool::Other),
        input,
        output: tool.output.clone(),
        is_error: tool.state == ToolState::Failed,
        language: tool.language.clone(),
        start,
        elapsed: tool.elapsed.unwrap_or(end.saturating_sub(start)),
    }
}

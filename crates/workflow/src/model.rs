//! What the window knows of workflows, their runs and what agents did in them.

use std::fmt;
use std::iter::Sum;
use std::ops::Add;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use project::ProjectId;
use record::SchemaInfo;
use serde_json::Value;
use workspace::WorkspaceId;
use worktree::WorktreeId;

db::id! {
    /// Of a workflow.
    WorkflowId
}

db::id! {
    /// Of a run.
    RunId
}

/// A workflow, as far as the window draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Workflow {
    /// Its id.
    pub id: WorkflowId,
    /// The name, which need not be the only one.
    pub name: String,
    /// What it is for, in the words of the user.
    pub description: String,
    /// What comes out of it in the end.
    pub result: String,
    /// The only project that it runs over, `None` is any one of its workspace.
    pub project: Option<ProjectId>,
    /// What it is given at the start of a run. The workflow of a [`Run`] has only the name of the schema.
    pub input: Option<SchemaInfo>,
    /// A step is always in the list after the steps it waits for.
    pub steps: Vec<Step>,
}

/// A step of a workflow.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The id of the step, which the user sees.
    pub name: String,
    /// What it does, or its brick.
    pub description: String,
    /// The names of the steps it waits for. Steps that do not wait for each other run at the same
    /// time.
    pub needs: Vec<String>,
    /// The agents of the step. Empty when the step is just a script.
    pub agents: Vec<Agent>,
}

/// An agent of a step.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    /// That of its step.
    pub name: String,
    /// The name of the model.
    pub model: String,
    /// How much it thinks.
    pub effort: String,
    /// The most it may cost in one run.
    pub max_cost_usd: f64,
}

/// How far a run or a step is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Only for a step, a run never waits.
    Waiting,
    /// It goes on.
    Running,
    /// It has ended well.
    Done,
    /// It has ended with an error.
    Failed,
    /// The user has stopped it.
    Cancelled,
}

/// A snapshot of a run at one moment. It has only what has already happened.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Its id.
    pub id: RunId,
    /// The workflow as it was when the run began.
    pub workflow: Arc<Workflow>,
    /// Over which project.
    pub project: ProjectId,
    /// `None` when it runs in the main folder.
    pub worktree: Option<WorktreeId>,
    /// When it began.
    pub started: SystemTime,
    /// How long it ran, or how long it has been running.
    pub elapsed: Duration,
    /// An estimate of the whole length, so that the time axis does not stretch during the run.
    pub expected: Option<Duration>,
    /// How far it is.
    pub state: State,
    /// What it was given at the start. Only [`crate::Engine::run`] reads it.
    pub input: Option<Value>,
    /// In the same order as `Workflow::steps`.
    pub steps: Vec<StepRun>,
    /// It is put away.
    pub archived: bool,
}

/// A step of a run.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRun {
    /// How far it is.
    pub state: State,
    /// From the start of the run.
    pub start: Duration,
    /// How long it ran, or how long it has been running.
    pub elapsed: Duration,
    /// What its agents were asked.
    pub calls: Vec<Call>,
    /// What it gave. Only [`crate::Engine::run`] reads it.
    pub output: Option<Value>,
    /// Why it has failed, in words for the user.
    pub error: Option<String>,
}

/// One call of an agent, a step can ask it more times.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// The index of the agent in `Step::agents`.
    pub agent: usize,
    /// From the start of the run.
    pub start: Duration,
    /// How long it took, or how long it is taking.
    pub elapsed: Duration,
    /// What it has cost by the prices of the API.
    pub cost_usd: f64,
    /// Known only after the end.
    pub tokens: Tokens,
    /// What it was asked, as far as it is known. Only [`crate::Engine::run`] reads it.
    pub prompt: Option<String>,
    /// What it has used. Only [`crate::Engine::run`] reads them.
    pub tools: Vec<ToolCall>,
    /// It has ended, in whatever way.
    pub is_done: bool,
}

/// How much an agent has read and written.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tokens {
    /// Read, but for the cached ones.
    pub input: u64,
    /// Written.
    pub output: u64,
    /// Read for less.
    pub cached: u64,
}

/// A kind of step that a workflow is put together from.
#[derive(Clone, Debug, PartialEq)]
pub struct BrickInfo {
    /// By this name steps know it.
    pub name: String,
    /// What it does, for the user.
    pub description: String,
    /// The JSON Schema of its settings, by which they are filled in.
    pub settings: Value,
    /// Whether a run of it can cost money.
    pub is_paid: bool,
}

/// One thing for which a workflow cannot run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The id of the step, `None` when it is of the whole workflow.
    pub step: Option<String>,
    /// Where it is in the step or in the workflow, such as `settings/url`. Empty when it is all of it.
    pub field: String,
    /// In a sentence without its capital letter and full stop.
    pub message: String,
}

/// Whether a step can take its input from another one, or from the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joint {
    /// The id of the step that takes it.
    pub step: String,
    /// The id of the other one, or `run`.
    pub from: String,
    /// Why it cannot, in a sentence without its capital letter and full stop.
    pub problem: Option<String>,
}

/// A run that goes on now, and would end with the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusyRun {
    /// Its id.
    pub run: RunId,
    /// That of its project.
    pub workspace: WorkspaceId,
    /// Where it works, `None` is the main folder.
    pub worktree: Option<WorktreeId>,
    /// That of its workflow.
    pub name: String,
}

/// A step that was tried while it was being written.
#[derive(Clone, Debug, PartialEq)]
pub struct Trial {
    /// What the step gives.
    pub output: Option<Value>,
    /// The whole answer from which the output was taken, to choose its parts by.
    pub content: Option<String>,
    /// Why there is no output, or why it is not right.
    pub error: Option<String>,
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(step) = &self.step {
            write!(formatter, "The step {step}: ")?;
        }
        if !self.field.is_empty() {
            write!(formatter, "{}: ", self.field)?;
        }
        formatter.write_str(&self.message)
    }
}

/// A tool that an agent has used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    /// Reads a file.
    Read,
    /// Looks for a text in files.
    Grep,
    /// Runs a command.
    Bash,
    /// Gives the output of the step.
    StructuredOutput,
    /// The name is at the start of the input.
    Other,
}

/// One use of a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    /// Which one.
    pub tool: Tool,
    /// What it was called with.
    pub input: String,
    /// `None` while the tool runs.
    pub output: Option<String>,
    /// It has ended with an error.
    pub is_error: bool,
    /// The language of the output, for its highlighting.
    pub language: String,
    /// From the start of the run or of the thread.
    pub start: Duration,
    /// How long it ran.
    pub elapsed: Duration,
}

impl Tool {
    /// As Claude knows it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "Read",
            Self::Grep => "Grep",
            Self::Bash => "Bash",
            Self::StructuredOutput => "StructuredOutput",
            Self::Other => "Tool",
        }
    }
}

impl Workflow {
    /// The most that one run can cost: each step is carried out at most once.
    #[must_use]
    pub fn max_cost_usd(&self) -> f64 {
        let agents = self.steps.iter().flat_map(|step| &step.agents);
        agents.map(|agent| agent.max_cost_usd).sum()
    }
}

impl Run {
    /// What it has cost so far.
    #[must_use]
    pub fn cost_usd(&self) -> f64 {
        self.steps.iter().map(StepRun::cost_usd).sum()
    }

    /// What the run cost by the time `time` from its start. The price of a call grows evenly.
    #[must_use]
    pub fn cost_at(&self, time: Duration) -> f64 {
        self.steps
            .iter()
            .flat_map(|step| &step.calls)
            .filter(|call| !call.elapsed.is_zero())
            .map(|call| {
                let ran = time.saturating_sub(call.start).min(call.elapsed);
                call.cost_usd * ran.div_duration_f64(call.elapsed)
            })
            .sum()
    }

    /// The length of the time axis.
    #[must_use]
    pub fn length(&self) -> Duration {
        match self.expected {
            Some(expected) if self.state == State::Running => {
                expected.max(self.elapsed)
            }
            _ => self.elapsed,
        }
    }

    /// The step the run failed on, and why.
    #[must_use]
    pub fn failure(&self) -> Option<(&Step, &str)> {
        self.workflow
            .steps
            .iter()
            .zip(&self.steps)
            .find_map(|(step, run)| Some((step, run.error.as_deref()?)))
    }
}

impl StepRun {
    /// What its agents have cost so far.
    #[must_use]
    pub fn cost_usd(&self) -> f64 {
        self.calls.iter().map(|call| call.cost_usd).sum()
    }

    /// The end from the start of the run.
    #[must_use]
    pub fn end(&self) -> Duration {
        self.start + self.elapsed
    }
}

impl Call {
    /// The end from the start of the run.
    #[must_use]
    pub fn end(&self) -> Duration {
        self.start + self.elapsed
    }
}

impl Add for Tokens {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            input: self.input + other.input,
            output: self.output + other.output,
            cached: self.cached + other.cached,
        }
    }
}

impl Sum for Tokens {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), Add::add)
    }
}

/// What the user wants to run.
#[derive(Clone, Debug)]
pub struct NewRun {
    /// Which workflow.
    pub workflow: WorkflowId,
    /// Over which project.
    pub project: ProjectId,
    /// Where, `None` is the main folder.
    pub worktree: Option<WorktreeId>,
    /// What the workflow is given at the start, when it takes something.
    pub input: Option<Value>,
    /// The most that the user has agreed to pay. When the workflow can cost more by now, it is refused.
    pub max_cost_usd: f64,
}

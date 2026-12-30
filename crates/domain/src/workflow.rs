//! Workflows, their runs and what agents did in them.

use std::fmt;
use std::iter::Sum;
use std::ops::Add;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::{ProjectId, RunId, WorkflowId, WorkspaceId, WorktreeId};

#[derive(Clone, Debug, PartialEq)]
pub struct Workflow {
    pub id: WorkflowId,
    pub name: String,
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

/// A JSON Schema of the user, which is also a kind of records.
#[derive(Clone, Debug, PartialEq)]
pub struct SchemaInfo {
    pub name: String,
    pub schema: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub name: String,
    pub description: String,
    /// The names of the steps it waits for. Steps that do not wait for each other run at the same
    /// time.
    pub needs: Vec<String>,
    /// The agents of the step. Empty when the step is just a script.
    pub agents: Vec<Agent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub name: String,
    pub model: String,
    pub effort: String,
    /// The most it may cost in one run.
    pub max_cost_usd: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Only for a step, a run never waits.
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
}

/// A snapshot of a run at one moment. It has only what has already happened.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub id: RunId,
    pub workflow: Arc<Workflow>,
    pub project: ProjectId,
    /// `None` when it runs in the main folder.
    pub worktree: Option<WorktreeId>,
    pub started: SystemTime,
    pub elapsed: Duration,
    /// An estimate of the whole length, so that the time axis does not stretch during the run.
    pub expected: Option<Duration>,
    pub state: State,
    /// What it was given at the start. Only [`crate::Backend::run`] reads it.
    pub input: Option<Value>,
    /// In the same order as `Workflow::steps`.
    pub steps: Vec<StepRun>,
    pub archived: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StepRun {
    pub state: State,
    /// From the start of the run.
    pub start: Duration,
    pub elapsed: Duration,
    pub calls: Vec<Call>,
    /// What it gave. Only [`crate::Backend::run`] reads it.
    pub output: Option<Value>,
    pub error: Option<String>,
}

/// One call of an agent, a step can ask it more times.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// The index of the agent in `Step::agents`.
    pub agent: usize,
    /// From the start of the run.
    pub start: Duration,
    pub elapsed: Duration,
    pub cost_usd: f64,
    /// Known only after the end.
    pub tokens: Tokens,
    /// What it was asked, as far as it is known. Only [`crate::Backend::run`] reads it.
    pub prompt: Option<String>,
    pub tools: Vec<ToolCall>,
    pub is_done: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cached: u64,
}

/// A kind of step that a workflow is put together from.
#[derive(Clone, Debug, PartialEq)]
pub struct BrickInfo {
    pub name: String,
    pub description: String,
    /// The JSON Schema of its settings, by which they are filled in.
    pub settings: Value,
    /// Whether a run of it can cost money.
    pub is_paid: bool,
}

/// Why a workflow cannot run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowProblem {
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
    pub run: RunId,
    pub workspace: WorkspaceId,
    pub worktree: Option<WorktreeId>,
    /// That of its workflow.
    pub name: String,
}

/// A step that was tried while it was being written.
#[derive(Clone, Debug, PartialEq)]
pub struct Trial {
    pub output: Option<Value>,
    /// The whole answer from which the output was taken, to choose its parts by.
    pub content: Option<String>,
    /// Why there is no output, or why it is not right.
    pub error: Option<String>,
}

impl fmt::Display for WorkflowProblem {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    Read,
    Grep,
    Bash,
    StructuredOutput,
    /// The name is at the start of the input.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub tool: Tool,
    pub input: String,
    /// `None` while the tool runs.
    pub output: Option<String>,
    pub is_error: bool,
    /// The language of the output, for its highlighting.
    pub language: String,
    /// From the start of the run or of the thread.
    pub start: Duration,
    pub elapsed: Duration,
}

impl Tool {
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
    #[must_use]
    pub fn cost_usd(&self) -> f64 {
        self.calls.iter().map(|call| call.cost_usd).sum()
    }

    #[must_use]
    pub fn end(&self) -> Duration {
        self.start + self.elapsed
    }
}

impl Call {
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

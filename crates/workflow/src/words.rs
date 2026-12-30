//! The rows and the definitions in the words of the window.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use claude_agent::Message;
use record::SchemaInfo;
use serde::Deserialize;
use serde_json::Value;
use transcript::{Item, ItemContent, ToolState, ToolUse};

use crate::agent::AGENT;
use crate::table::{RunRow, StepRow};
use crate::{
    Agent, Call, Definition, Error, Run, State, Step, StepDefinition, StepRun,
    Tokens, Tool, ToolCall, Workflow, WorkflowId,
};

pub(crate) fn read(name: &str, definition: &Value) -> Result<Definition, Error> {
    Definition::deserialize(definition).map_err(|error| Error::NotRead {
        name: name.to_string(),
        source: Arc::new(error),
    })
}

pub(crate) fn workflow(id: WorkflowId, definition: &Definition) -> Workflow {
    let is_last = |step: &&StepDefinition| {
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

fn step(step: &StepDefinition) -> Step {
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

pub(crate) fn run(row: RunRow, definition: &Definition) -> Run {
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
    step: &StepDefinition,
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
pub(crate) fn tokens(messages: &[Message]) -> Tokens {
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
pub(crate) fn tools(
    items: &[Arc<Item>],
    started: SystemTime,
    end: Duration,
) -> Vec<ToolCall> {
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

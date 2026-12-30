//! What a workflow looks like as JSON.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::{self, AGENT};

/// In `from`, the input of the run itself.
pub(crate) const RUN: &str = "run";

/// A workflow.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// What the user calls it.
    pub name: String,
    /// What it is for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The schema of what the run is given at its start. Without it, it is given nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// Each once, in any order.
    pub steps: Vec<StepDefinition>,
}

/// One step of it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StepDefinition {
    /// Small letters, digits, `_` and `-`. It is also the name of its file.
    pub id: String,
    /// What it does, for the user.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The kind of the step.
    pub brick: String,
    /// By the schema of the brick.
    #[serde(default = "nothing")]
    pub settings: Value,
    /// The steps it waits for and takes its input from, or `run`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<String>,
    /// The schema of the input. Without it, the step only waits for those in `from`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// The schema of the output.
    pub output: String,
    /// Its output becomes a record of the kind `output`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<Record>,
}

/// How an output becomes a record.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// The property of the output that is the key: a record with the same one is replaced. Without it
    /// each run adds another record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

fn nothing() -> Value {
    Value::Object(serde_json::Map::new())
}

impl StepDefinition {
    /// The most it may cost in one run.
    #[must_use]
    pub fn max_cost_usd(&self) -> f64 {
        match self.brick.as_str() {
            AGENT => agent::limit_of(&self.settings),
            _ => 0.0,
        }
    }

    /// The other steps it waits for.
    pub fn needs(&self) -> impl Iterator<Item = &str> {
        self.from.iter().map(String::as_str).filter(|it| *it != RUN)
    }
}

impl Definition {
    /// The most that a run can cost, each step is carried out at most once.
    pub(crate) fn max_cost_usd(&self) -> f64 {
        self.steps.iter().map(StepDefinition::max_cost_usd).sum()
    }

    /// The schema of what the step gives, or of what the run is given.
    pub(crate) fn output_of(&self, id: &str) -> Option<&String> {
        if id == RUN {
            return self.input.as_ref();
        }
        let step = self.steps.iter().find(|it| it.id == id);
        step.map(|it| &it.output)
    }

    /// Puts each step after those it waits for, otherwise they keep their order. What is left over are
    /// the steps in a cycle and those that wait for them. A step that is not there counts as done.
    pub(crate) fn sort(&mut self) -> Vec<String> {
        let mut waiting = std::mem::take(&mut self.steps);
        while !waiting.is_empty() {
            let ready = waiting.iter().position(|step| {
                step.needs()
                    .all(|needed| waiting.iter().all(|it| it.id != needed))
            });
            match ready {
                Some(index) => self.steps.push(waiting.remove(index)),
                None => break,
            }
        }
        let stuck = waiting.iter().map(|it| it.id.clone()).collect();
        self.steps.append(&mut waiting);
        stuck
    }
}

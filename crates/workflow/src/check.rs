//! Whether a workflow can run. All that can be known before a step costs anything is told here.

use std::collections::{BTreeMap, BTreeSet};

use domain::WorkflowProblem;
use serde::Deserialize;
use serde_json::Value;
use store::Owner;

use crate::{
    brick::{Bricks, Plan},
    definition::{Definition, RUN, Step},
    shape::{Shape, join},
};

/// A workflow that can run: a step is after those it waits for, and its schemas are here as they were
/// at the check, whatever happens to their files.
pub(crate) struct Checked {
    pub(crate) definition: Definition,
    shapes: BTreeMap<String, Shape>,
}

impl Checked {
    /// The schema of the name. Each that the definition names is here.
    pub(crate) fn shape(&self, name: &str) -> &Shape {
        &self.shapes[name]
    }

    /// Why the run cannot begin with this input.
    pub(crate) fn problem_of_input(&self, input: Option<&Value>) -> Option<String> {
        match (&self.definition.input, input) {
            (None, None) => None,
            (None, Some(_)) => Some("The workflow takes no input".to_string()),
            (Some(name), None) => {
                Some(format!("The workflow needs the input {name}"))
            }
            (Some(name), Some(input)) => {
                let problem = self.shape(name).problem(input)?;
                Some(format!(
                    "The input does not fit the schema {name}: {problem}"
                ))
            }
        }
    }
}

/// `schema` gives the JSON Schema of a name.
pub(crate) fn check(
    definition: &Value,
    owner: &Owner,
    bricks: &Bricks,
    schema: impl Fn(&str) -> Option<Value>,
) -> Result<Checked, Vec<WorkflowProblem>> {
    let mut problems = Problems::default();
    let mut definition = match Definition::deserialize(definition) {
        Ok(definition) => definition,
        Err(error) => {
            problems.add(None, "", error.to_string());
            return Err(problems.0);
        }
    };
    if definition.name.trim().is_empty() {
        problems.add(None, "name", "the workflow needs a name");
    }
    if definition.steps.is_empty() {
        problems.add(None, "steps", "the workflow needs a step");
    }

    let shapes = shapes(&definition, schema, &mut problems);
    let mut ids = BTreeSet::new();
    for step in &definition.steps {
        let id = step.id.as_str();
        let is_plain = |it: char| {
            it.is_ascii_lowercase() || it.is_ascii_digit() || it == '_' || it == '-'
        };
        if id.is_empty() || id == RUN || !id.chars().all(is_plain) {
            let reason = "it can have only small letters without accents, digits, _ and -, and it \
                          is not run";
            problems.add(Some(step), "id", reason);
        }
        if !ids.insert(id) {
            problems.add(Some(step), "id", "another step has the same");
        }
    }
    for step in &definition.steps {
        check_joint(&definition, step, &shapes, &mut problems);
        check_brick(step, owner, bricks, &shapes, &mut problems);
        check_record(step, &shapes, &mut problems);
    }
    let stuck = definition.sort();
    for step in definition.steps.iter().filter(|it| stuck.contains(&it.id)) {
        let reason = format!("the steps wait for each other: {}", stuck.join(", "));
        problems.add(Some(step), "from", reason);
    }

    match problems.0.is_empty() {
        true => Ok(Checked { definition, shapes }),
        false => Err(problems.0),
    }
}

#[derive(Default)]
struct Problems(Vec<WorkflowProblem>);

impl Problems {
    fn add(
        &mut self,
        step: Option<&Step>,
        field: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.0.push(WorkflowProblem {
            step: step.map(|it| it.id.clone()),
            field: field.into(),
            message: message.into(),
        });
    }
}

/// The schemas that the definition names. One that is not there is a problem of each who names it.
fn shapes(
    definition: &Definition,
    schema: impl Fn(&str) -> Option<Value>,
    problems: &mut Problems,
) -> BTreeMap<String, Shape> {
    let of_run = definition.input.iter().map(|name| (None, "input", name));
    let of_steps = definition.steps.iter().flat_map(|step| {
        let input = step.input.iter().map(move |it| (Some(step), "input", it));
        input.chain([(Some(step), "output", &step.output)])
    });
    let mut shapes = BTreeMap::new();
    for (step, field, name) in of_run.chain(of_steps) {
        if shapes.contains_key(name) {
            continue;
        }
        match schema(name).map(|value| Shape::new(name, value)) {
            Some(Ok(shape)) => {
                shapes.insert(name.clone(), shape);
            }
            Some(Err(reason)) => {
                let reason = format!("the schema {name} cannot be used: {reason}");
                problems.add(step, field, reason);
            }
            None => {
                problems.add(step, field, format!("there is no schema {name}"));
            }
        }
    }
    shapes
}

fn check_joint(
    definition: &Definition,
    step: &Step,
    shapes: &BTreeMap<String, Shape>,
    problems: &mut Problems,
) {
    let mut sources = Vec::new();
    let mut known = BTreeSet::new();
    for from in &step.from {
        if !known.insert(from) {
            problems.add(Some(step), "from", format!("{from} is there twice"));
            continue;
        }
        let output = if from == RUN {
            definition.input.as_ref()
        } else {
            let source = definition.steps.iter().find(|it| it.id == *from);
            source.map(|it| &it.output)
        };
        match output {
            Some(output) => sources.push(output),
            None if from == RUN => problems.add(
                Some(step),
                "from",
                "the workflow has no input, so it cannot be taken from the run",
            ),
            None => {
                problems.add(Some(step), "from", format!("there is no step {from}"));
            }
        }
    }
    let Some(input) = &step.input else {
        return;
    };
    if step.from.is_empty() {
        let reason = "it does not say where the input comes from";
        problems.add(Some(step), "from", reason);
        return;
    }
    let sources: Option<Vec<_>> = sources.iter().map(|it| shapes.get(*it)).collect();
    // What is missing has been told already.
    if let (Some(input), Some(sources)) = (shapes.get(input), sources)
        && sources.len() == step.from.len()
    {
        for reason in join(&sources, input) {
            problems.add(Some(step), "input", reason);
        }
    }
}

fn check_brick(
    step: &Step,
    owner: &Owner,
    bricks: &Bricks,
    shapes: &BTreeMap<String, Shape>,
    problems: &mut Problems,
) {
    let Some((_, settings, brick)) = bricks.get(&step.brick) else {
        let reason =
            format!("there is no brick {}, only {}", step.brick, bricks.names());
        problems.add(Some(step), "brick", reason);
        return;
    };
    let wrong = settings.problems(&step.settings);
    if !wrong.is_empty() {
        for (place, reason) in wrong {
            problems.add(Some(step), format!("settings{place}"), reason);
        }
        return;
    }
    let input = step.input.as_ref().map(|it| shapes.get(it));
    let (Some(output), None | Some(Some(_))) = (shapes.get(&step.output), input)
    else {
        return;
    };
    let plan = Plan {
        settings: &step.settings,
        input: input.flatten(),
        output,
        owner,
    };
    for (place, reason) in brick.check(&plan) {
        let field = match place.as_str() {
            "" => "settings".to_string(),
            place => format!("settings/{place}"),
        };
        problems.add(Some(step), field, reason);
    }
}

fn check_record(
    step: &Step,
    shapes: &BTreeMap<String, Shape>,
    problems: &mut Problems,
) {
    let key = step.record.as_ref().and_then(|it| it.key.as_ref());
    let (Some(key), Some(output)) = (key, shapes.get(&step.output)) else {
        return;
    };
    let types = output.types(key, false);
    let is_key = |it: &String| it == "string" || it == "integer";
    if !output.requires(key) || types.is_empty() || !types.iter().all(is_key) {
        let reason = format!(
            "{key} has to be a required text or a whole number in {}",
            step.output
        );
        problems.add(Some(step), "record/key", reason);
    }
}

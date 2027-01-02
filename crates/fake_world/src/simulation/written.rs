//! Workflows that are written down: the definitions of those of the world, and a script made of a
//! definition that a test or a user has saved. Such a run gives samples by the schemas of its steps.

use serde_json::{Map, Value, json};
use workflow::Definition;

use super::script::{AgentScript, Failure, Script, StepScript};

/// How long each step of a saved workflow takes.
const SECONDS: u64 = 2;

/// The schemas of the world.
pub(crate) fn schemas() -> Vec<(&'static str, Value)> {
    let text = || json!({ "type": "string" });
    let texts = || json!({ "type": "array", "items": text() });
    vec![
        (
            "asked",
            json!({ "type": "object",
                "properties": {
                    "page": { "type": "string", "format": "page",
                        "description": "What the change is checked against" },
                    "note": { "type": "string", "description": "What to look at the most" }
                },
                "required": ["page"] }),
        ),
        (
            "findings",
            json!({ "type": "object", "properties": { "title": text(), "findings": texts() },
                "required": ["title", "findings"] }),
        ),
        (
            "issue",
            json!({ "type": "object",
                "properties": { "title": text(), "text": text(), "labels": texts() },
                "required": ["title", "text"] }),
        ),
        (
            "issue_ref",
            json!({ "type": "object",
                "properties": { "number": { "type": "integer", "minimum": 1,
                    "description": "The number of the issue" } },
                "required": ["number"] }),
        ),
        (
            "note",
            json!({ "type": "object", "properties": { "text": text() },
                "required": ["text"] }),
        ),
    ]
}

pub(crate) fn schema(name: &str) -> Option<Value> {
    let mut schemas = schemas().into_iter();
    schemas.find(|(it, _)| *it == name).map(|(_, value)| value)
}

/// A script as a definition that the check accepts. Of more agents of a step only the first is in it.
pub(crate) fn definition_of(script: &Script) -> Value {
    let id = |name: &str| name.to_lowercase().replace(' ', "-");
    let steps = script.steps.iter().map(|step| {
        let from: Vec<_> = step.needs.iter().map(|it| id(it)).collect();
        let (brick, settings) = match step.agents.first() {
            Some(agent) => (
                "agent",
                json!({ "instructions": step.description, "model": agent.model,
                    "effort": agent.effort }),
            ),
            None => (
                "fetch",
                json!({ "url": format!("https://example.com/{}", id(step.name)) }),
            ),
        };
        json!({ "id": id(step.name), "description": step.description, "brick": brick,
            "from": from, "output": "note", "settings": settings })
    });
    json!({ "name": script.name, "description": script.description,
        "steps": steps.collect::<Vec<_>>() })
}

/// Lives as long as the process, as the scripts of the world do. A world of a test does not save many.
fn kept(text: &str) -> &'static str {
    text.to_string().leak()
}

pub(crate) fn script_of(id: &str, definition: &Definition) -> &'static Script {
    let steps = definition.steps.iter().map(|step| {
        let agents: &'static [AgentScript] = match step.brick.as_str() {
            "agent" => {
                let setting = |name: &str| {
                    kept(step.settings[name].as_str().unwrap_or_default())
                };
                Box::leak(Box::new([AgentScript {
                    name: kept(&step.id),
                    max_cost_usd: step.max_cost_usd(),
                    model: setting("model"),
                    effort: setting("effort"),
                }]))
            }
            _ => &[],
        };
        let needs: Vec<_> = step.needs().map(kept).collect();
        let output = schema(&step.output)
            .map(|it| -> &'static Value { Box::leak(Box::new(sample_of(&it))) });
        StepScript {
            name: kept(&step.id),
            description: match step.description.as_str() {
                "" => kept(&step.brick),
                description => kept(description),
            },
            needs: needs.leak(),
            seconds: SECONDS,
            cost_usd: agents.iter().map(|_| 0.02).sum(),
            agents,
            output,
        }
    });
    let steps: Vec<_> = steps.collect();
    let is_to_fail = |step: &&workflow::StepDefinition| {
        let settings = step.settings.to_string();
        settings.contains("fail")
    };
    let fails = definition.steps.iter().find(is_to_fail);
    let last = definition.steps.last();
    Box::leak(Box::new(Script {
        id: kept(id),
        name: kept(&definition.name),
        description: kept(&definition.description),
        result: kept(last.map_or("", |it| it.output.as_str())),
        steps: steps.leak(),
        input: definition.input.as_deref().and_then(|name| {
            let schema: &'static Value = Box::leak(Box::new(schema(name)?));
            Some((kept(name), schema))
        }),
        fails: fails.map(|step| Failure {
            step: kept(&step.id),
            error: "The step was told to fail",
        }),
    }))
}

/// Something that fits a plain schema.
pub(crate) fn sample_of(schema: &Value) -> Value {
    if let Some(first) = schema["enum"].get(0) {
        return first.clone();
    }
    match schema["type"].as_str() {
        Some("string") => json!("A sample"),
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(true),
        Some("array") => json!([sample_of(&schema["items"])]),
        Some("object") => {
            let fields = schema["properties"].as_object();
            let fields = fields.into_iter().flatten();
            let samples = fields.map(|(name, it)| (name.clone(), sample_of(it)));
            Value::Object(samples.collect::<Map<_, _>>())
        }
        _ => Value::Null,
    }
}

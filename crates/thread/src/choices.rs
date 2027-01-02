//! What one can choose for the Claude of a thread, and what was chosen: how it is written in the database and
//! how Claude Code names it.
//!
//! The models are those that Claude Code has told of the last time it started, so that they can be chosen
//! before it runs. They and the last chosen model and effort are in the database under [`KEY`], those of another account than the usual
//! one with its folder after it.

use std::sync::Arc;

use claude_agent::{About, PermissionMode};
use db::Database;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use settings::SystemText;

use crate::{ChatOptions, Error, Mode, Model};

/// Of the state in the database.
pub(crate) const KEY: &str = "claude";

/// The modes with their names in Claude Code.
const MODES: [(Mode, PermissionMode, &str); 6] = [
    (Mode::Ask, PermissionMode::Default, "default"),
    (
        Mode::AcceptEdits,
        PermissionMode::AcceptEdits,
        "acceptEdits",
    ),
    (Mode::Plan, PermissionMode::Plan, "plan"),
    (Mode::Auto, PermissionMode::Auto, "auto"),
    (Mode::DontAsk, PermissionMode::DontAsk, "dontAsk"),
    (
        Mode::Bypass,
        PermissionMode::BypassPermissions,
        "bypassPermissions",
    ),
];

pub(crate) fn mode_named(name: &str) -> Option<Mode> {
    let mode = MODES.iter().find(|(_, _, it)| *it == name);
    if mode.is_none() {
        tracing::warn!(name, "Claude has a mode that this version does not know");
    }
    mode.map(|(mode, ..)| *mode)
}

pub(crate) fn sdk_mode(mode: Mode) -> PermissionMode {
    let found = MODES.iter().find(|(it, ..)| *it == mode);
    found.map_or(PermissionMode::Default, |(_, it, _)| *it)
}

/// As it is written with a thread. `None` when nothing was chosen.
pub(crate) fn written(options: &ChatOptions) -> Option<Value> {
    let ChatOptions {
        mode,
        model,
        effort,
        system,
    } = options;
    let system = system.as_ref().map(SystemText::as_str);
    let mode = MODES.iter().find(|(it, ..)| it == mode).map(|it| it.2);
    (*options != ChatOptions::default())
        .then(|| json!({ "mode": mode, "model": model, "effort": effort, "system": system }))
}

pub(crate) fn read(written: &Value) -> ChatOptions {
    let text = |name: &str| written[name].as_str().map(str::to_string);
    ChatOptions {
        mode: text("mode")
            .and_then(|it| mode_named(&it))
            .unwrap_or_default(),
        model: text("model"),
        effort: text("effort"),
        system: text("system").map(SystemText::new),
    }
}

/// The model that Claude Code means by this name: one of its own, or the whole name of it, or its short name
/// where Claude Code has only the whole one. The default one is there by its own name only, or for the whole
/// name of a model that is not in the list otherwise.
pub(crate) fn model_named<'a>(models: &'a [Model], name: &str) -> Option<&'a Model> {
    let others = || models.iter().filter(|it| it.value != Model::DEFAULT);
    let is_resolved = |it: &&Model| it.resolved.as_deref() == Some(name);
    let long = format!("claude-{name}-");
    let is_long =
        |it: &&Model| it.resolved.as_ref().is_some_and(|it| it.starts_with(&long));
    models
        .iter()
        .find(|it| it.value == name)
        .or_else(|| others().find(is_resolved))
        .or_else(|| others().find(is_long))
        .or_else(|| models.iter().find(|it| is_resolved(it) || is_long(it)))
}

/// The name under which Claude Code has the model in its list. One that is there only as the default one keeps
/// its name, the default can be another tomorrow.
pub(crate) fn listed_as(models: &[Model], name: &str) -> String {
    let known = model_named(models, name);
    let known = known.filter(|it| it.value != Model::DEFAULT);
    known.map_or_else(|| name.to_string(), |it| it.value.clone())
}

/// What is known without a running Claude.
#[derive(Clone, Default)]
pub(crate) struct Choices {
    pub models: Arc<Vec<Model>>,
    /// Those that a new thread begins with. It never begins with a mode of another one: what Claude was
    /// allowed there was not allowed here.
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Stored {
    models: Vec<StoredModel>,
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct StoredModel {
    value: String,
    resolved: Option<String>,
    name: String,
    description: String,
    efforts: Vec<String>,
    has_auto: bool,
}

impl Choices {
    /// Without the last ones Claude tells of them again, so what cannot be read is only written down.
    pub fn load(database: &Database, key: &str) -> Self {
        let stored = match database.state(key) {
            Ok(Some(value)) => {
                serde_json::from_value(value).unwrap_or_else(|error| {
                    tracing::error!(%error, "the known models cannot be read");
                    Stored::default()
                })
            }
            Ok(None) => Stored::default(),
            Err(error) => {
                tracing::error!(
                    error = &error as &dyn std::error::Error,
                    "the known models cannot be read"
                );
                Stored::default()
            }
        };
        let models = stored.models.into_iter().map(|it| Model {
            value: it.value,
            resolved: it.resolved,
            name: it.name,
            description: it.description,
            efforts: it.efforts,
            has_auto: it.has_auto,
        });
        Self {
            models: Arc::new(models.collect()),
            model: stored.model,
            effort: stored.effort,
        }
    }

    pub fn save(&self, database: &Database, key: &str) -> Result<(), Error> {
        let models = self.models.iter().map(|it| StoredModel {
            value: it.value.clone(),
            resolved: it.resolved.clone(),
            name: it.name.clone(),
            description: it.description.clone(),
            efforts: it.efforts.clone(),
            has_auto: it.has_auto,
        });
        let stored = Stored {
            models: models.collect(),
            model: self.model.clone(),
            effort: self.effort.clone(),
        };
        Ok(database.set_state(key, &json!(stored))?)
    }

    /// The options of a new thread.
    pub(crate) fn for_new(&self) -> ChatOptions {
        ChatOptions {
            mode: Mode::Ask,
            model: self.model.clone(),
            effort: self.effort.clone(),
            system: None,
        }
    }
}

/// The models that Claude Code tells of, and whether `chosen` is still one of them. Claude Code itself
/// takes any name and adds it to its list, the first message would fail then.
pub(crate) fn models_of(
    about: &About,
    known: &[Model],
    chosen: Option<&str>,
) -> (Vec<Model>, bool) {
    // One that it knows by its name alone and that was not in the list before is only that addition.
    let is_added = |model: &claude_agent::Model| {
        Some(model.value.as_str()) == chosen
            && model
                .resolved_model
                .as_ref()
                .is_none_or(|it| *it == model.value)
            && model.description == ADDED
            && !known
                .iter()
                .any(|it| it.value == model.value && it.description == ADDED)
    };
    let models = about.models.iter().filter(|it| !is_added(it));
    let models: Vec<_> = models
        .map(|it| Model {
            value: it.value.clone(),
            resolved: it.resolved_model.clone(),
            name: match it.display_name.as_str() {
                "" => it.value.clone(),
                name => name.to_string(),
            },
            description: it.description.clone(),
            efforts: it.supported_effort_levels.clone(),
            has_auto: it.supports_auto_mode,
        })
        .collect();
    let is_there =
        chosen.is_none_or(|chosen| model_named(&models, chosen).is_some());
    (models, is_there || about.models.is_empty())
}

/// How Claude Code describes a model that is not among its own.
const ADDED: &str = "Custom model";

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code adds the chosen name to its list, whether there is such a model or not.
    #[test]
    fn a_chosen_model_is_there_unless_it_is_only_that_addition() {
        let about = |description: &str| -> About {
            let chosen = json!({
                "value": "opus", "description": description, "resolvedModel": "opus",
            });
            let models = json!({ "models": [{ "value": "default" }, chosen] });
            serde_json::from_value(models).unwrap()
        };
        let offered = |about: &About, known: &[Model]| {
            let (models, is_there) = models_of(about, known, Some("opus"));
            let values = models.into_iter().map(|it| it.value);
            (values.collect::<Vec<_>>(), is_there)
        };
        let both = ["default", "opus"].map(String::from);
        // Its name can be the whole one.
        let (values, is_there) = offered(&about("Good"), &[]);
        assert_eq!((&values[..], is_there), (&both[..], true));
        let (values, is_there) = offered(&about(ADDED), &[]);
        assert_eq!((&values[..], is_there), (&both[..1], false));
        // One that the settings have added was there before it was chosen.
        let known = models_of(&about(ADDED), &[], None).0;
        let (values, is_there) = offered(&about(ADDED), &known);
        assert_eq!((&values[..], is_there), (&both[..], true));
    }

    /// Also those that were written before there was a text for the system prompt.
    #[test]
    fn what_was_chosen_is_written_and_read() {
        assert_eq!(written(&ChatOptions::default()), None);
        let options = ChatOptions {
            mode: Mode::Plan,
            model: Some("opus".into()),
            effort: Some("high".into()),
            system: Some(SystemText::new("Be brief.")),
        };
        assert_eq!(read(&written(&options).unwrap()), options);
        let old = json!({ "mode": "plan", "model": "opus", "effort": "high" });
        let expected = ChatOptions {
            system: None,
            ..options
        };
        assert_eq!(read(&old), expected);
        // And the models of that time.
        let old = json!({ "models": [{ "value": "opus", "name": "Opus" }] });
        let stored: Stored = serde_json::from_value(old).unwrap();
        assert_eq!(stored.models[0].resolved, None);
    }
}

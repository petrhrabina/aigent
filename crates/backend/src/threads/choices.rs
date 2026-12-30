//! What one can choose for the Claude of a thread, and what was chosen: how it is written in the store and
//! how Claude Code names it.
//!
//! The models are those that Claude Code has told of the last time it started, so that they can be chosen
//! before it runs. They and the last chosen model and effort are in the store under [`KEY`].

use std::sync::Arc;

use claude_agent::{About, PermissionMode};
use domain::{BackendError, ChatOptions, Mode, Model, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use store::Store;

/// Of `ui_state` in the store.
const KEY: &str = "claude";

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

pub(super) fn mode_named(name: &str) -> Option<Mode> {
    let mode = MODES.iter().find(|(_, _, it)| *it == name);
    if mode.is_none() {
        tracing::warn!(name, "Claude has a mode that this version does not know");
    }
    mode.map(|(mode, ..)| *mode)
}

pub(super) fn sdk_mode(mode: Mode) -> PermissionMode {
    let found = MODES.iter().find(|(it, ..)| *it == mode);
    found.map_or(PermissionMode::Default, |(_, it, _)| *it)
}

/// As it is written with a thread. `None` when nothing was chosen.
pub(super) fn written(options: &ChatOptions) -> Option<Value> {
    let ChatOptions {
        mode,
        model,
        effort,
    } = options;
    let mode = MODES.iter().find(|(it, ..)| it == mode).map(|it| it.2);
    (*options != ChatOptions::default())
        .then(|| json!({ "mode": mode, "model": model, "effort": effort }))
}

pub(super) fn read(written: &Value) -> ChatOptions {
    let text = |name: &str| written[name].as_str().map(str::to_string);
    ChatOptions {
        mode: text("mode")
            .and_then(|it| mode_named(&it))
            .unwrap_or_default(),
        model: text("model"),
        effort: text("effort"),
    }
}

/// What is known without a running Claude.
#[derive(Clone, Default)]
pub(super) struct Choices {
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
    name: String,
    description: String,
    efforts: Vec<String>,
    has_auto: bool,
}

impl Choices {
    /// Without the last ones Claude tells of them again, so what cannot be read is only written down.
    pub fn load(store: &Store) -> Self {
        let stored = match store.database().state(KEY) {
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

    pub fn save(&self, store: &Store) -> Result<()> {
        let models = self.models.iter().map(|it| StoredModel {
            value: it.value.clone(),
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
        let database = store.database();
        database.set_state(KEY, &json!(stored)).map_err(|error| {
            BackendError::failed("The known models could not be saved", error)
        })
    }

    /// The options of a new thread.
    pub(crate) fn for_new(&self) -> ChatOptions {
        ChatOptions {
            mode: Mode::Ask,
            model: self.model.clone(),
            effort: self.effort.clone(),
        }
    }
}

/// The models that Claude Code tells of, and whether `chosen` is still one of them. Claude Code itself
/// takes any name and adds it to its list, the first message would fail then.
pub(super) fn models_of(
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
        chosen.is_none_or(|chosen| models.iter().any(|it| it.value == chosen));
    (models, is_there || about.models.is_empty())
}

/// How Claude Code describes a model that is not among its own.
const ADDED: &str = "Custom model";

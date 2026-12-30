//! One turn: what Claude did from a message of the user to the end of its answer.

use std::time::SystemTime;

use crate::{ItemId, Outcome};
use claude_agent::TurnResult;
use serde_json::Value;

#[derive(Debug)]
pub(crate) struct Turn {
    /// The item it began with, mostly the message of the user.
    pub(crate) first: ItemId,
    /// The time of its last item that has one.
    pub(crate) time: Option<SystemTime>,
    pub(crate) is_stopped: bool,
    pub(crate) has_failed: bool,
}

impl Turn {
    pub(crate) fn new(first: ItemId) -> Self {
        Self {
            first,
            time: None,
            is_stopped: false,
            has_failed: false,
        }
    }

    pub(crate) fn outcome(&self) -> Outcome {
        match (self.is_stopped, self.has_failed) {
            (true, _) => Outcome::Stopped,
            (_, true) => Outcome::Failed,
            _ => Outcome::Done,
        }
    }
}

/// The id of the item at the end of the turn that began with `first`.
pub(crate) fn end_of(first: &str) -> ItemId {
    ItemId::new(format!("{first}/end"))
}

pub(crate) fn was_aborted(result: &TurnResult) -> bool {
    let reason = result.other.get("terminal_reason").and_then(Value::as_str);
    reason.is_some_and(|reason| reason.starts_with("aborted"))
}

/// Why the turn has failed, for the user.
pub(crate) fn reason(result: &TurnResult) -> String {
    if !result.errors.is_empty() {
        return result.errors.join("\n");
    }
    match (result.result.as_deref(), result.subtype.as_str()) {
        (Some(text), _) if !text.is_empty() => text.to_string(),
        (_, "error_max_turns") => {
            "Claude has reached the limit of turns".to_string()
        }
        (_, "error_max_budget_usd") => {
            "Claude has reached the limit of what it may cost".to_string()
        }
        (_, subtype) => format!("Claude has ended with {subtype}"),
    }
}

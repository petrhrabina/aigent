//! One turn: what Claude did from a message of the user to the end of its answer.

use std::time::SystemTime;

use claude_agent::TurnResult;
use domain::{ItemId, Outcome};
use serde_json::Value;

#[derive(Debug)]
pub(super) struct Turn {
    /// The item it began with, mostly the message of the user.
    pub(super) first: ItemId,
    /// The time of its last item that has one.
    pub(super) time: Option<SystemTime>,
    pub(super) is_stopped: bool,
    pub(super) has_failed: bool,
}

impl Turn {
    pub(super) fn new(first: ItemId) -> Self {
        Self {
            first,
            time: None,
            is_stopped: false,
            has_failed: false,
        }
    }

    pub(super) fn outcome(&self) -> Outcome {
        match (self.is_stopped, self.has_failed) {
            (true, _) => Outcome::Stopped,
            (_, true) => Outcome::Failed,
            _ => Outcome::Done,
        }
    }
}

/// The id of the item at the end of the turn that began with `first`.
pub(super) fn end_of(first: &str) -> ItemId {
    ItemId::new(format!("{first}/end"))
}

pub(super) fn was_aborted(result: &TurnResult) -> bool {
    let reason = result.other.get("terminal_reason").and_then(Value::as_str);
    reason.is_some_and(|reason| reason.starts_with("aborted"))
}

/// Why the turn has failed, for the user.
pub(super) fn reason(result: &TurnResult) -> String {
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

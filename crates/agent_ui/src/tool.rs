//! What a tool call is, read from what the agent tells about it.

use acp::{ContentBlock, ToolCall, ToolCallContent, ToolCallStatus, ToolKind};
use serde_json::Value;

/// How a tool call is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolClass {
    /// Runs a program.
    Command,
    /// Reads or searches and changes nothing.
    Look,
    /// Changes files.
    Edit,
    /// Asks for the approval of a plan.
    Plan,
    /// Runs a subagent.
    Agent,
    Other,
}

fn meta<'a>(call: &'a ToolCall, name: &str) -> Option<&'a Value> {
    call.meta.as_ref()?.get(name)
}

/// The name the agent knows the tool by.
pub(crate) fn tool_name(call: &ToolCall) -> Option<&str> {
    meta(call, "toolName")?.as_str()
}

/// Whether it is a background task, which goes on after the turn.
pub(crate) fn is_background(call: &ToolCall) -> bool {
    meta(call, "background") == Some(&Value::Bool(true))
}

/// The tool call that started the background task `call`.
pub(crate) fn started_by(call: &ToolCall) -> Option<&str> {
    meta(call, "toolCall")?.as_str()
}

pub(crate) fn class_of(call: &ToolCall) -> ToolClass {
    match call.kind {
        ToolKind::Execute => ToolClass::Command,
        ToolKind::Read | ToolKind::Search | ToolKind::Fetch => ToolClass::Look,
        ToolKind::Edit | ToolKind::Delete | ToolKind::Move => ToolClass::Edit,
        ToolKind::SwitchMode => ToolClass::Plan,
        ToolKind::Think
            if is_background(call)
                || matches!(tool_name(call), Some("Agent" | "Task")) =>
        {
            ToolClass::Agent
        }
        _ => ToolClass::Other,
    }
}

pub(crate) fn is_running(call: &ToolCall) -> bool {
    matches!(
        call.status,
        ToolCallStatus::Pending | ToolCallStatus::InProgress
    )
}

fn input<'a>(call: &'a ToolCall, name: &str) -> Option<&'a str> {
    let text = call.raw_input.as_ref()?.get(name)?.as_str()?;
    (!text.trim().is_empty()).then_some(text)
}

/// The command a tool call runs.
pub(crate) fn command_of(call: &ToolCall) -> Option<&str> {
    input(call, "command")
}

/// What the agent says the command is for.
pub(crate) fn description_of(call: &ToolCall) -> Option<&str> {
    input(call, "description")
}

/// The most lines of an edit that is shown without being asked for.
const SHORT_EDIT: usize = 24;

/// Whether it changes only a few lines, which are read at a glance.
pub(crate) fn is_short_edit(call: &ToolCall) -> bool {
    let diffs = call.content.iter().filter_map(|content| match content {
        ToolCallContent::Diff(diff) => Some(diff),
        _ => None,
    });
    let lines = diffs.map(|diff| {
        let old = diff.old_text.as_deref().unwrap_or_default();
        old.lines().count() + diff.new_text.lines().count()
    });
    let lines: usize = lines.sum();
    class_of(call) == ToolClass::Edit && (1..=SHORT_EDIT).contains(&lines)
}

/// The text of a block of a tool call's content.
pub(crate) fn text_of(block: &ContentBlock) -> String {
    match block {
        ContentBlock::Text(text) => text.text.clone(),
        ContentBlock::ResourceLink(link) => link.uri.clone(),
        ContentBlock::Resource(resource) => {
            let resource = &resource.resource;
            resource
                .text
                .clone()
                .unwrap_or_else(|| resource.uri.clone())
        }
        other => format!("[{}]", other.kind().unwrap_or("content")),
    }
}

/// The texts of the content, without the fences that keep them from being read as Markdown.
pub(crate) fn output_of(call: &ToolCall) -> String {
    let texts = call.content.iter().filter_map(|content| match content {
        ToolCallContent::Content(block) => {
            let text = text_of(&block.content);
            Some(unfenced(&text).to_string())
        }
        _ => None,
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// `text` without the fence around the whole of it, if it has one.
fn unfenced(text: &str) -> &str {
    let ticks = text.len() - text.trim_start_matches('`').len();
    if ticks < 3 {
        return text;
    }
    let (fence, rest) = text.split_at(ticks);
    let inside = rest.trim_end().strip_suffix(fence);
    inside
        .and_then(|inside| inside.split_once('\n'))
        .map_or(text, |(_, inside)| {
            inside.strip_suffix('\n').unwrap_or(inside)
        })
}

#[cfg(test)]
mod tests {
    use acp::ToolCall;
    use serde_json::json;

    use super::{ToolClass, class_of, output_of};

    fn call(value: serde_json::Value) -> ToolCall {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_tool_call_is_classed_by_its_kind_and_name() {
        let class = |kind: &str, meta: serde_json::Value| {
            class_of(&call(
                json!({"toolCallId": "t", "kind": kind, "_meta": meta}),
            ))
        };
        assert_eq!(class("execute", json!({})), ToolClass::Command);
        assert_eq!(class("fetch", json!({})), ToolClass::Look);
        assert_eq!(class("edit", json!({})), ToolClass::Edit);
        assert_eq!(
            class("think", json!({"toolName": "Agent"})),
            ToolClass::Agent
        );
        assert_eq!(
            class("think", json!({"background": true})),
            ToolClass::Agent
        );
        assert_eq!(class("think", json!({})), ToolClass::Other);
    }

    #[test]
    fn the_output_loses_the_fence_around_it() {
        let output = |text: &str| {
            output_of(&call(json!({"toolCallId": "t", "content": [
                {"type": "content", "content": {"type": "text", "text": text}},
            ]})))
        };
        assert_eq!(output("```\none\n```"), "one");
        assert_eq!(output("````\n```\none\n```\n````"), "```\none\n```");
        assert_eq!(output("```\none"), "```\none");
        assert_eq!(output("plain `code`"), "plain `code`");
        assert_eq!(output("``````"), "``````");
        assert_eq!(output("``` é"), "``` é");
    }
}

//! Reads recorded and stored messages and checks that the types take them whole.

use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

use claude_agent::{Block, Content, Message};
use serde_json::Value;

/// Kinds of messages that have a type of their own.
const MESSAGES: [&str; 6] = [
    "assistant",
    "user",
    "stream_event",
    "result",
    "system",
    "rate_limit_event",
];

const BLOCKS: [&str; 4] = ["text", "thinking", "tool_use", "tool_result"];

/// Reads messages of the SDK from a file with JSON on each line. Others, such as those that control
/// a session, are left out. A line may be cut when Claude Code was stopped.
pub fn messages_in(file: &Path) -> impl Iterator<Item = Value> {
    let lines = BufReader::new(File::open(file).unwrap()).lines();

    lines
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .filter(|value| MESSAGES.iter().any(|kind| value["type"] == *kind))
}

/// What is wrong with reading a message, without its content, which may be private.
pub fn problem_with(raw: &Value) -> Option<String> {
    let kind = raw["type"].as_str().unwrap_or_default();
    let message: Message = match serde_json::from_str(&raw.to_string()) {
        Ok(message) => message,
        Err(error) => return Some(format!("{kind}: {error}")),
    };
    let blocks = match &message {
        Message::Other(_) => return Some(format!("{kind}: has another shape")),
        Message::Assistant(answer) => answer.message.content.as_slice(),
        Message::User(user) => blocks_of(&user.message.content),
        _ => &[],
    };
    let nested = blocks.iter().flat_map(|block| match block {
        Block::ToolResult { content, .. } => blocks_of(content),
        _ => &[],
    });

    for block in blocks.iter().chain(nested) {
        if let Block::Other(block) = block
            && let Some(name) = BLOCKS.iter().find(|name| block["type"] == **name)
        {
            return Some(format!("{kind}: the block {name} has another shape"));
        }
    }

    lost(raw, &serde_json::to_value(&message).unwrap())
        .map(|path| format!("{kind}: lost {path}"))
}

fn blocks_of(content: &Content) -> &[Block] {
    match content {
        Content::Blocks(blocks) => blocks,
        Content::Text(_) => &[],
    }
}

/// The first place where the message lost something on the way through the types and back.
fn lost(before: &Value, after: &Value) -> Option<String> {
    match (before, after) {
        (Value::Object(before), Value::Object(after)) => before
            .iter()
            .filter(|(_, value)| !value.is_null())
            .find_map(|(name, value)| match after.get(name) {
                Some(after) => {
                    lost(value, after).map(|path| format!(".{name}{path}"))
                }
                None => Some(format!(".{name}")),
            }),
        (Value::Array(before), Value::Array(after))
            if before.len() == after.len() =>
        {
            before
                .iter()
                .zip(after)
                .find_map(|(before, after)| lost(before, after))
                .map(|path| format!("[]{path}"))
        }
        // `1` may come back as `1.0`.
        (Value::Number(before), Value::Number(after))
            if before.as_f64() == after.as_f64() =>
        {
            None
        }
        _ => (before != after).then(String::new),
    }
}

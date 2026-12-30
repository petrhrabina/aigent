//! What a call of a tool looks like: what it does and to what, and what came out of it.

use std::path::Path;

use crate::{ItemContent, Subagent, ToolState, ToolUse};
use claude_agent::{Block, Content};
use serde_json::Value;

use crate::words::{placeholder, without_reminders};

/// The parameters that say what a tool does it to, the first one that it has.
const SUBJECTS: [&str; 12] = [
    "command",
    "file_path",
    "notebook_path",
    "pattern",
    "url",
    "query",
    "skill",
    "path",
    "subject",
    "description",
    "prompt",
    "name",
];

/// The tools that give a task to another Claude, the older name is still in stored conversations.
const SUBAGENT_TOOLS: [&str; 2] = ["Agent", "Task"];

/// `input` is null while Claude is still writing it.
pub(crate) fn called(name: &str, input: &Value) -> ItemContent {
    let text = |name: &str| input[name].as_str().unwrap_or_default().to_string();
    if SUBAGENT_TOOLS.contains(&name) {
        let kind = text("subagent_type");
        return ItemContent::Subagent(Subagent {
            name: if kind.is_empty() {
                name.to_string()
            } else {
                kind
            },
            task: text("description"),
            prompt: text("prompt"),
            state: ToolState::Running,
            report: None,
            items: Vec::new(),
        });
    }
    ItemContent::Tool(ToolUse {
        name: name.to_string(),
        subject: subject(input),
        input: parameters(name, input),
        state: ToolState::Running,
        output: None,
        language: "text".to_string(),
        elapsed: None,
        edit: None,
    })
}

fn subject(input: &Value) -> String {
    let known = SUBJECTS.iter().find_map(|name| input[*name].as_str());
    let Some(text) = known.or_else(|| first_text(input)) else {
        return String::new();
    };
    // A search has a place too.
    match (input["pattern"].as_str(), input["path"].as_str()) {
        (Some(pattern), Some(path)) => format!("{pattern} in {path}"),
        _ => text.to_string(),
    }
}

/// The first text in the parameters, such as the question in `AskUserQuestion`.
fn first_text(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) => Some(text),
        Value::Array(items) => items.iter().find_map(first_text),
        Value::Object(fields) => {
            let first = |is_question: bool| {
                fields
                    .iter()
                    .filter(|(name, _)| (*name == "question") == is_question)
                    .find_map(|(_, value)| first_text(value))
            };
            first(true).or_else(|| first(false))
        }
        _ => None,
    }
}

/// All that a tool is called with, for a command only the command.
fn parameters(name: &str, input: &Value) -> String {
    let Value::Object(fields) = input else {
        return String::new();
    };
    if let ("Bash", Some(command)) = (name, input["command"].as_str()) {
        return command.to_string();
    }
    let texts = fields.iter().map(|(name, value)| match value {
        Value::String(text) if text.contains('\n') => format!("{name}:\n{text}"),
        Value::String(text) => format!("{name}: {text}"),
        Value::Object(_) | Value::Array(_) => format!("{name}: {value:#}"),
        value => format!("{name}: {value}"),
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// What a tool would do, for the user who has to decide about it: the file and what changes in it, or all
/// that it is called with. Nothing is left out.
#[must_use]
pub fn proposed_text(name: &str, input: &Value) -> String {
    let file = input["file_path"].as_str();
    let changes = |edit: &Value| {
        let part = |sign: &str, name: &str| {
            let lines = edit[name].as_str().unwrap_or_default().lines();
            lines.map(|it| format!("{sign} {it}")).collect::<Vec<_>>()
        };
        let mut lines = [part("-", "old_string"), part("+", "new_string")].concat();
        if edit["replace_all"] == Value::Bool(true) {
            lines.push("(everywhere in the file)".to_string());
        }
        lines.join("\n")
    };
    match (name, file) {
        ("Edit", Some(file)) => format!("{file}\n{}", changes(input)),
        ("MultiEdit", Some(file)) => {
            let edits = input["edits"].as_array().into_iter().flatten();
            let edits = edits.map(changes).collect::<Vec<_>>();
            format!("{file}\n{}", edits.join("\n\n"))
        }
        ("Write", Some(file)) => {
            let content = input["content"].as_str().unwrap_or_default();
            format!("{file}, its whole text:\n{content}")
        }
        _ => parameters(name, input),
    }
}

/// The text to show of what the tool has returned, and its language.
pub(crate) fn output(tool: &ToolUse, text: &str) -> (String, String) {
    let text = without_reminders(text);
    if tool.name == "Read"
        && let Some(numberless) = without_numbers(&text)
    {
        let extension = Path::new(&tool.subject).extension();
        let language = extension.map_or("text".into(), |it| it.to_string_lossy());
        return (numberless, language.into_owned());
    }
    (text, "text".to_string())
}

/// Claude reads files with numbers of lines, `None` when the text is not one.
fn without_numbers(text: &str) -> Option<String> {
    let lines = text.lines().map(|line| {
        let (number, line) = line.split_once(['\t', '→'])?;
        number.trim().parse::<u32>().is_ok().then_some(line)
    });
    let lines = lines.collect::<Option<Vec<_>>>()?;
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(crate) fn text_of(content: &Content) -> String {
    let blocks = match content {
        Content::Text(text) => return text.clone(),
        Content::Blocks(blocks) => blocks,
    };
    let texts = blocks.iter().filter_map(|block| match block {
        // The end of the report of a subagent, by it Claude can write to it again.
        Block::Text { text, .. } if text.starts_with("agentId: ") => None,
        Block::Text { text, .. } => Some(text.clone()),
        Block::Other(block) => Some(match block["tool_name"].as_str() {
            Some(name) => name.to_string(),
            None => placeholder(block),
        }),
        _ => None,
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// The result of a tool that ran at the API. Its shape is up to the tool.
pub(crate) fn text_of_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            let texts = items.iter().map(|item| {
                let parts = ["title", "url", "text"].map(|name| item[name].as_str());
                parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
            });
            texts.collect::<Vec<_>>().join("\n")
        }
        Value::Null => String::new(),
        value => format!("{value:#}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tool(name: &str, input: &Value) -> ToolUse {
        match called(name, input) {
            ItemContent::Tool(tool) => tool,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_row_says_what_the_tool_does_it_to() {
        for (name, input, subject, text) in [
            (
                "Bash",
                json!({ "command": "ls", "description": "List" }),
                "ls",
                "ls",
            ),
            (
                "Grep",
                json!({ "-n": true, "path": "src", "pattern": "a|b" }),
                "a|b in src",
                "-n: true\npath: src\npattern: a|b",
            ),
            (
                "Edit",
                json!({ "file_path": "/a.rs", "new_string": "3", "old_string": "1\n2" }),
                "/a.rs",
                "file_path: /a.rs\nnew_string: 3\nold_string:\n1\n2",
            ),
            (
                "AskUserQuestion",
                json!({ "questions": [{ "header": "Colour", "question": "Which?" }] }),
                "Which?",
                "questions: [\n  {\n    \"header\": \"Colour\",\n    \"question\": \"Which?\"\n  }\n]",
            ),
            ("mcp__host__now", json!({}), "", ""),
            ("Bash", Value::Null, "", ""),
        ] {
            let tool = tool(name, &input);
            assert_eq!(
                (tool.subject.as_str(), tool.input.as_str()),
                (subject, text)
            );
        }
    }

    #[test]
    fn a_change_of_a_file_is_shown_as_what_goes_and_what_comes() {
        for (name, input, expected) in [
            (
                "Edit",
                json!({ "file_path": "/a.rs", "old_string": "1\n2", "new_string": "3" }),
                "/a.rs\n- 1\n- 2\n+ 3",
            ),
            (
                "Edit",
                json!({ "file_path": "/a.rs", "old_string": "1", "new_string": "", "replace_all": true }),
                "/a.rs\n- 1\n(everywhere in the file)",
            ),
            (
                "Write",
                json!({ "file_path": "/a.rs", "content": "1\n2" }),
                "/a.rs, its whole text:\n1\n2",
            ),
            ("Bash", json!({ "command": "ls", "timeout": 5 }), "ls"),
            ("Edit", json!({ "new": 1 }), "new: 1"),
        ] {
            assert_eq!(proposed_text(name, &input), expected);
        }
    }

    #[test]
    fn a_read_file_is_shown_without_what_was_added_for_claude() {
        let read = tool("Read", &json!({ "file_path": "/a/main.rs" }));
        let numbered = "     1→fn main() {\n     2→\t// 1→2\n     3→}\n\n<system-reminder>x</system-reminder>";
        assert_eq!(
            output(&read, numbered),
            ("fn main() {\n\t// 1→2\n}".to_string(), "rs".to_string())
        );
        let tabs = "1\ta\n2\tb";
        assert_eq!(output(&read, tabs).0, "a\nb");
        for other in ["File does not exist.", "", "1\ta\nb"] {
            assert_eq!(
                output(&read, other),
                (other.to_string(), "text".to_string())
            );
        }
    }
}

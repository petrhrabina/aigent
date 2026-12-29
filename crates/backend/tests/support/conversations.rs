//! Conversations of Claude Code in a folder of its own, made up. No test reads those of the person.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

/// When the first made-up conversation begins, each message comes a second after the one before.
const BEGINNING: &str = "2026-01-02T03:04:05Z";

/// The folder with the settings and the conversations of Claude Code, `CLAUDE_CONFIG_DIR`.
pub struct Conversations {
    folder: PathBuf,
}

/// One line of a stored conversation.
pub enum Said<'a> {
    User(&'a str),
    Claude(&'a str),
    /// The tool, its input and its output.
    #[allow(dead_code, reason = "the tests of the window do without")]
    Tool(&'a str, Value, &'a str),
    /// The file that Claude has written, its text before and after.
    #[allow(dead_code, reason = "only the tests of edits need it")]
    Wrote(&'a Path, &'a str, &'a str),
}

impl Conversations {
    pub fn new(folder: PathBuf) -> Self {
        fs::create_dir_all(&folder).unwrap();
        Self { folder }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The file of the conversation of the folder `cwd`, as Claude Code names it.
    pub fn file(&self, cwd: &Path, id: &str) -> PathBuf {
        let letters = cwd.to_str().unwrap().chars();
        let name: String = letters
            .map(|it| if it.is_ascii_alphanumeric() { it } else { '-' })
            .collect();
        let project = self.folder.join("projects").join(name);
        project.join(format!("{id}.jsonl"))
    }

    /// Stores a conversation that was last changed `age` ago.
    pub fn store(&self, cwd: &Path, id: &str, said: &[Said], age: Duration) {
        let lines = lines(cwd, id, said, None);
        self.write(&self.file(cwd, id), &lines, age);
    }

    /// Stores what a subagent of the conversation said.
    #[allow(dead_code, reason = "the tests of the window do without")]
    pub fn store_subagent(&self, cwd: &Path, id: &str, agent: &str, said: &[Said]) {
        let folder = self.file(cwd, id).with_extension("").join("subagents");
        let lines = lines(cwd, id, said, Some(agent));
        let file = folder.join(format!("agent-{agent}.jsonl"));
        self.write(&file, &lines, Duration::ZERO);
    }

    fn write(&self, file: &Path, lines: &[String], age: Duration) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, lines.join("\n") + "\n").unwrap();
        let file = fs::File::options().append(true).open(file).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }
}

/// An id of a conversation or of a message, which Claude Code wants to be a UUID.
pub fn uuid(number: usize) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

fn lines(cwd: &Path, id: &str, said: &[Said], agent: Option<&str>) -> Vec<String> {
    let beginning: jiff::Timestamp = BEGINNING.parse().unwrap();
    let mut lines = Vec::new();
    let mut parent = Value::Null;
    let mut add = |kind: &str, message: Value, result: Option<Value>| {
        let number = lines.len();
        // The same ones in every conversation, they are told apart by it.
        let uuid = uuid(number + 1);
        let time = beginning + Duration::from_secs(number as u64);
        let mut line = json!({
            "type": kind, "uuid": uuid, "parentUuid": parent, "sessionId": id, "cwd": cwd,
            "timestamp": time.to_string(), "isSidechain": agent.is_some(), "agentId": agent,
            "userType": "external", "version": "2.1.358", "gitBranch": "main", "message": message,
        });
        if let Some(result) = result {
            line["toolUseResult"] = result;
        }
        lines.push(line.to_string());
        parent = uuid.into();
    };
    for (number, said) in said.iter().enumerate() {
        let answer = |block: Value| {
            json!({
                "id": format!("msg_{number}"), "type": "message", "role": "assistant",
                "model": "claude", "content": [block], "usage": {},
            })
        };
        let call = format!("toolu_{}{number}", agent.unwrap_or_default());
        let calls = |name: &str, input: &Value| {
            answer(
                json!({ "type": "tool_use", "id": call, "name": name, "input": input }),
            )
        };
        let returns = |output: &str| {
            let result = json!({
                "type": "tool_result", "tool_use_id": call, "content": output,
            });
            json!({ "role": "user", "content": [result] })
        };
        match said {
            Said::User(text) => {
                add("user", json!({ "role": "user", "content": text }), None);
            }
            Said::Claude(text) => {
                let text = answer(json!({ "type": "text", "text": text }));
                add("assistant", text, None);
            }
            Said::Tool(name, input, output) => {
                add("assistant", calls(name, input), None);
                add("user", returns(output), None);
            }
            Said::Wrote(path, before, after) => {
                let input = json!({ "file_path": path, "content": after });
                add("assistant", calls("Write", &input), None);
                let result = json!({
                    "type": "update", "filePath": path, "content": after,
                    "originalFile": before, "structuredPatch": [],
                });
                add("user", returns("It has been updated."), Some(result));
            }
        }
    }
    lines
}

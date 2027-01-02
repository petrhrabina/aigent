//! The types against real messages. `tests/samples/` has one message of each shape from stored
//! conversations and from recordings of the live Claude Code, without anything private: texts and
//! numbers are replaced, and only names from the public types of the SDK are kept.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "support/messages.rs"]
mod messages;

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
};

use claude_agent::{Claude, Event, Message, Options, Settings};

use futures::{StreamExt, executor::block_on};
use messages::{messages_in, problem_with};
use serde_json::{Map, Value, json};

/// Values under these names are data of tools or are named by data, so they may have any shape.
const OPAQUE: [&str; 6] = [
    "input",
    "toolUseResult",
    "tool_use_result",
    "structured_output",
    "wireIngestContext",
    "modelUsage",
];

/// Values under these names say what the message is.
const KINDS: [&str; 4] = ["type", "subtype", "role", "stop_reason"];

fn root(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// Files with conversations in a folder and below, also those of subagents.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let mut files = vec![];

    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();

        if path.is_dir() {
            files.extend(files_in(&path));
        } else if path
            .extension()
            .is_some_and(|extension| extension == "jsonl")
        {
            files.push(path);
        }
    }

    files.sort();
    files
}

fn samples() -> Vec<Value> {
    files_in(&root("tests/samples"))
        .iter()
        .flat_map(|file| messages_in(file))
        .collect()
}

/// Every word of the types of the SDK. They are public, so none of them tells anything.
fn public_words() -> HashSet<String> {
    let types = root(
        "../../sidecar/claude/node_modules/@anthropic-ai/claude-agent-sdk/sdk.d.ts",
    );
    let text = fs::read_to_string(types).expect("run `task sidecar:claude:install`");

    text.split(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_')
        .map(str::to_owned)
        .collect()
}

/// Leaves only the shape.
fn anonymize(value: &Value, name: &str, words: &HashSet<String>) -> Value {
    match value {
        Value::Object(_) if OPAQUE.contains(&name) => json!({ "key": "text" }),
        Value::Array(_) if OPAQUE.contains(&name) => json!(["text"]),
        Value::Object(fields) => {
            let mut result = Map::new();

            for (name, value) in fields {
                if words.contains(name) {
                    result.insert(name.clone(), anonymize(value, name, words));
                } else {
                    result.insert("unknown".to_owned(), json!("text"));
                }
            }

            Value::Object(result)
        }
        Value::Array(items) => {
            let mut result: Vec<Value> = vec![];

            for item in items {
                let item = anonymize(item, "", words);

                if !result.contains(&item) {
                    result.push(item);
                }
            }

            Value::Array(result)
        }
        Value::String(text) if KINDS.contains(&name) && words.contains(text) => {
            value.clone()
        }
        // `text` is a kind of its own.
        Value::String(_) if KINDS.contains(&name) => json!("unknown"),
        Value::String(text) => json!(if text.is_empty() { "" } else { "text" }),
        // The size and the kind of a number matter, its value does not.
        Value::Number(number) if number.is_f64() => json!(1.5),
        Value::Number(number)
            if number
                .as_u64()
                .is_some_and(|number| number > u64::from(u32::MAX)) =>
        {
            json!(5_000_000_000_u64)
        }
        Value::Number(number)
            if number.as_i64().is_some_and(|number| number < 0) =>
        {
            json!(-1)
        }
        Value::Number(_) => json!(1),
        Value::Bool(_) | Value::Null => value.clone(),
    }
}

/// What a message shows: which types are where, and which fields an object has together.
fn features(value: &Value, path: &str, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            let names: Vec<_> = fields.keys().map(String::as_str).collect();

            found.insert(format!("{path} {{{}}}", names.join(",")));
            for (name, value) in fields {
                features(value, &format!("{path}.{name}"), found);
            }
        }
        Value::Array(items) => {
            found.insert(format!("{path} [{}]", items.len().min(2)));
            for item in items {
                features(item, &format!("{path}[{}]", item["type"]), found);
            }
        }
        Value::Bool(_) => {
            found.insert(format!("{path} bool"));
        }
        _ => {
            found.insert(format!("{path} {value}"));
        }
    }
}

/// The messages that show something the ones before them do not.
fn select(
    messages: impl Iterator<Item = Value>,
    words: &HashSet<String>,
) -> Vec<Value> {
    let mut known = BTreeSet::new();
    let mut seen = HashSet::new();
    let mut selected = vec![];

    for message in messages {
        let message = anonymize(&message, "", words);

        if !seen.insert(message.to_string()) {
            continue;
        }

        let mut found = BTreeSet::new();

        features(
            &message,
            message["type"].as_str().unwrap_or_default(),
            &mut found,
        );

        if !found.is_subset(&known) {
            known.append(&mut found);
            selected.push(message);
        }
    }

    selected
}

fn transcripts() -> PathBuf {
    std::env::home_dir().unwrap().join(".claude/projects")
}

#[test]
fn are_read_without_a_loss() {
    let samples = samples();
    let problems: Vec<_> = samples.iter().filter_map(problem_with).collect();
    let kinds: BTreeSet<_> = samples
        .iter()
        .filter_map(|sample| sample["type"].as_str())
        .collect();

    assert_eq!(problems, [] as [String; 0]);
    assert_eq!(
        kinds,
        BTreeSet::from(["assistant", "result", "stream_event", "system", "user"])
    );
}

#[test]
fn have_nothing_private() {
    let words = public_words();

    for sample in samples() {
        assert_eq!(anonymize(&sample, "", &words), sample);
    }
}

#[test]
fn come_the_same_through_the_sdk() {
    let settings = Settings {
        claude_code: Some(root("../../sidecar/claude/src/testing.ts")),
        ..Settings::default()
    };

    block_on(async {
        let claude = Claude::start(settings).await.unwrap();
        let options = Options {
            setting_sources: Some(vec![]),
            ..Options::default()
        };
        let (session, mut events, _) = claude.open(options).await.unwrap();

        for mut sample in samples() {
            session.send(format!("raw {sample}")).await.unwrap();

            let Some(Event::Message(message)) = events.next().await else {
                panic!("{sample} did not come")
            };
            let mut message = serde_json::to_value(message).unwrap();

            // The stand-in gives every message its own ones.
            for value in [&mut sample, &mut message] {
                value["uuid"] = json!("");
                value["session_id"] = json!("");
            }

            let expected: Message = serde_json::from_value(sample).unwrap();
            let message: Message = serde_json::from_value(message).unwrap();

            assert_eq!(message, expected);
            assert!(matches!(
                events.next().await,
                Some(Event::Message(Message::Result(_)))
            ));
        }
    });
}

#[test]
fn an_anonymous_message_tells_only_its_shape() {
    let words = [
        "type",
        "assistant",
        "message",
        "content",
        "input",
        "tool_use",
        "usage",
        "text",
    ];
    let words = words.map(str::to_owned).into();
    let message = json!({
        "type": "assistant",
        "/Users/secret": 1,
        "message": {
            "type": "secret",
            "content": [
                { "type": "tool_use", "input": { "secret": "secret" } },
                { "type": "tool_use", "input": { "another": "secret" } },
                { "type": "text", "text": "secret", "secret": true },
            ],
            "usage": [12, -12, 1.25, 9_999_999_999_u64, null, true, ""],
        },
    });

    assert_eq!(
        anonymize(&message, "", &words),
        json!({
            "type": "assistant",
            "unknown": "text",
            "message": {
                "type": "unknown",
                "content": [
                    { "type": "tool_use", "input": { "key": "text" } },
                    { "type": "text", "text": "text", "unknown": "text" },
                ],
                "usage": [1, -1, 1.5, 5_000_000_000_u64, null, true, ""],
            },
        })
    );
}

/// `task sidecar:claude:samples`
#[test]
#[ignore = "writes to tests/samples"]
fn make_samples() {
    let words = public_words();

    for (name, folder) in [
        ("stored", transcripts()),
        ("live", root("../../sidecar/claude/var/live")),
    ] {
        let files = files_in(&folder);
        let selected =
            select(files.iter().flat_map(|file| messages_in(file)), &words);
        let lines: Vec<_> = selected.iter().map(Value::to_string).collect();

        println!("{name}: {} samples from {} files", lines.len(), files.len());
        fs::write(
            root("tests/samples").join(format!("{name}.jsonl")),
            lines.join("\n") + "\n",
        )
        .unwrap();
    }
}

/// `task sidecar:claude:checks:transcripts`
#[test]
#[ignore = "reads all conversations stored on this computer"]
fn all_transcripts_are_read() {
    let mut count = 0;
    let mut problems = BTreeMap::<String, usize>::new();

    for file in files_in(&transcripts()) {
        for message in messages_in(&file) {
            count += 1;
            if let Some(problem) = problem_with(&message) {
                *problems.entry(problem).or_default() += 1;
            }
        }
    }

    println!("{count} messages");
    assert!(count > 0);
    assert!(problems.is_empty(), "{problems:#?}");
}

//! The real Claude Code, paid for. `task claude_agent:e2e` runs them, `cargo test` leaves them out. They check only
//! what `StandInClaude` cannot prove, with the cheapest settings and nothing from this computer.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "support/messages.rs"]
mod messages;
#[path = "support/recorder.rs"]
mod recorder;

use std::path::{Path, PathBuf};

use claude_agent::{
    Block, Claude, Effort, Event, Message, Options, PermissionMode, Settings,
    SystemPrompt, Tool,
};
use futures::{StreamExt, executor::block_on};
use messages::{messages_in, problem_with};
use recorder::recorder;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
struct City {
    name: String,
}

#[derive(Debug, Deserialize, JsonSchema, PartialEq)]
struct Code {
    code: String,
}

fn options() -> Options {
    Options {
        model: Some("haiku".to_owned()),
        effort: Some(Effort::Low),
        system_prompt: Some(SystemPrompt::Custom(
            "You are used in an automated test. Do exactly what you are told, in few words."
                .to_owned(),
        )),
        builtin_tools: Some(vec![]),
        setting_sources: Some(vec![]),
        strict_mcp_config: true,
        persist_session: Some(false),
        max_turns: Some(5),
        max_budget_usd: Some(0.1),
        ..Options::default()
    }
}

/// Claude Code with a record, which has to fit the types.
async fn start(name: &str) -> (tempfile::TempDir, Claude, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let (program, record) = recorder(folder.path(), name, &[]);
    let claude = Claude::start(Settings {
        claude_code: Some(program),
        ..Settings::default()
    })
    .await
    .unwrap();

    (folder, claude, record)
}

fn check(record: &Path) {
    let problems: Vec<_> = messages_in(record)
        .filter_map(|raw| problem_with(&raw))
        .collect();

    assert_eq!(problems, [] as [String; 0]);
}

#[test]
#[ignore = "paid"]
fn a_task_uses_a_tool_in_rust_and_returns_a_typed_value() {
    block_on(async {
        let (_folder, claude, record) = start("paid_task").await;
        let tool =
            Tool::new("get_code", "Returns the code of a city", |city: City| {
                println!("  tool get_code {}", city.name);
                assert_eq!(city.name, "Brno");
                Ok("XK-4917".to_owned())
            });
        let options = Options {
            tools: vec![tool],
            allowed_tools: vec!["mcp__host__get_code".to_owned()],
            ..options()
        };
        let answer = claude
            .run::<Code>("Return the code of the city Brno.", options)
            .await
            .unwrap();

        println!("  {:?}, {:.4} USD", answer.output, answer.cost_usd);
        assert_eq!(answer.output.code, "XK-4917");
        assert!(answer.cost_usd > 0.0);
        check(&record);
    });
}

/// `FakeApi` takes any schema, only the real one says whether references may stay in it.
#[test]
#[ignore = "paid"]
fn a_task_returns_what_fits_a_schema_from_data() {
    block_on(async {
        let (_folder, claude, record) = start("paid_schema").await;
        let schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": { "day": { "$ref": "#/$defs/day" } },
            "required": ["day"],
            "additionalProperties": false,
            "$defs": { "day": { "type": "string", "format": "date" } },
        });
        let answer = claude
            .run_with_schema(
                "Return the last day of the year 2026.",
                &schema,
                options(),
            )
            .await
            .unwrap();

        println!("  {}, {:.4} USD", answer.output, answer.cost_usd);
        assert_eq!(answer.output, json!({ "day": "2026-12-31" }));
        check(&record);
    });
}

#[test]
#[ignore = "paid"]
fn a_conversation_streams_asks_and_keeps_special_characters() {
    block_on(async {
        let (folder, claude, record) = start("paid_conversation").await;
        let file = folder.path().join("a.txt");
        let (session, mut events, _) = claude
            .open(Options {
                cwd: Some(folder.path().to_owned()),
                builtin_tools: Some(vec!["Write".to_owned()]),
                permission_mode: Some(PermissionMode::Default),
                asks_permission: true,
                include_partial_messages: true,
                ..options()
            })
            .await
            .unwrap();
        let (mut streamed, mut said, mut calls, mut asked) =
            (String::new(), String::new(), vec![], vec![]);

        // The line separator would break the message, if any of the pipes read lines wrong.
        session
            .send(format!(
                "Use Write once to create {} with the text \"hi\".\u{2028}Then reply only with the word walrus.",
                file.display()
            ))
            .await
            .unwrap();

        let result = loop {
            match events.next().await.unwrap() {
                Event::Message(Message::Stream(piece)) => {
                    streamed += piece.text().unwrap_or_default();
                }
                Event::Message(Message::Assistant(answer)) => {
                    if !answer.text().is_empty() {
                        println!("  Claude: {}", answer.text());
                    }
                    said += &answer.text();
                    calls.extend(answer.message.content.into_iter().filter_map(
                        |block| match block {
                            Block::ToolUse { id, .. } => Some(id),
                            _ => None,
                        },
                    ));
                }
                Event::Message(Message::Result(result)) => break result,
                Event::Permission(permission) => {
                    println!(
                        "  asks for a permission to use {}",
                        permission.tool_name
                    );
                    asked.push(permission.tool_use_id.clone());
                    permission.allow();
                }
                Event::Closed(error) => panic!("closed: {error:?}"),
                _ => {}
            }
        };

        println!(
            "  {}, {} turns, {:.4} USD",
            result.subtype, result.num_turns, result.total_cost_usd
        );
        assert!(!result.is_error, "{result:?}");
        assert!(said.to_lowercase().contains("walrus"));
        assert_eq!(streamed, said);
        assert_eq!(asked, calls);
        assert_eq!(std::fs::read_to_string(file).unwrap().trim(), "hi");
        check(&record);
    });
}

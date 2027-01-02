//! The whole way from Rust through the sidecar inside the crate and the SDK. Claude Code is played by
//! `StandInClaude` from `src/testing.ts`, so nothing is paid for. A message says what it does.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::{
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use claude_agent::{
    About, Block, Claude, Effort, Error, Event, Events, Message, Options,
    PermissionMode, Priority, Session, SettingSource, Settings, Tool, TurnResult,
};
use futures::{
    StreamExt,
    channel::oneshot,
    executor::block_on,
    future::{join_all, pending, ready},
    try_join,
};
use process::Environment;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize, JsonSchema, PartialEq)]
struct Count {
    count: u32,
}

#[derive(Deserialize, JsonSchema)]
struct Nothing {}

#[derive(Deserialize, JsonSchema)]
struct Key {
    key: String,
}

fn stand_in() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/claude/src/testing.ts")
}

fn options() -> Options {
    Options {
        setting_sources: Some(vec![]),
        ..Options::default()
    }
}

fn asking() -> Options {
    Options {
        asks_permission: true,
        ..options()
    }
}

async fn start() -> Claude {
    start_with(vec![]).await
}

async fn start_with(env: Vec<(&str, &str)>) -> Claude {
    let env = env
        .into_iter()
        .map(|(name, value)| (name.into(), value.into()));

    Claude::start(Settings {
        claude_code: Some(stand_in()),
        env: env.collect(),
        ..Settings::default()
    })
    .await
    .unwrap()
}

async fn open(options: Options) -> (Session, Events, About) {
    start().await.open(options).await.unwrap()
}

/// Reads to the end of the turn.
async fn end_of_turn(events: &mut Events) -> (String, TurnResult) {
    let mut said = String::new();

    loop {
        match events.next().await.unwrap() {
            Event::Message(Message::Assistant(answer)) => said += &answer.text(),
            Event::Message(Message::Result(result)) => return (said, result),
            Event::Closed(error) => panic!("closed: {error:?}"),
            _ => {}
        }
    }
}

async fn ask(session: &Session, events: &mut Events, text: &str) -> String {
    session.send(text).await.unwrap();
    end_of_turn(events).await.0
}

async fn next_permission(events: &mut Events) -> claude_agent::Permission {
    loop {
        if let Event::Permission(permission) = events.next().await.unwrap() {
            return permission;
        }
    }
}

fn is_running(pid: &str) -> bool {
    Environment::inherited()
        .command("kill")
        .args(["-0", pid])
        .output()
        .unwrap()
        .status
        .success()
}

fn wait_for_end(pid: &str) {
    for _ in 0..500 {
        if !is_running(pid) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }

    panic!("the process {pid} still runs");
}

mod conversation {
    use super::*;

    #[test]
    fn goes_on_over_several_messages() {
        block_on(async {
            let (session, mut events, about) = open(options()).await;

            assert_eq!(about.models[0].value, "fake");

            for text in ["one", "two"] {
                assert_eq!(
                    ask(&session, &mut events, &format!("echo {text}")).await,
                    text
                );
            }
        });
    }

    #[test]
    fn begins_with_what_can_be_chosen() {
        block_on(async {
            let said = r#"{"models":[{"value":"opus","resolvedModel":"claude-opus","supportsAutoMode":true}]}"#;
            let claude = start_with(vec![("STAND_IN_ABOUT", said)]).await;
            let options = Options {
                model: Some("old".to_owned()),
                ..options()
            };
            let (session, _events, about) = claude.open(options).await.unwrap();
            let models: Vec<_> = about
                .models
                .iter()
                .map(|it| {
                    (
                        it.value.as_str(),
                        it.resolved_model.as_deref(),
                        it.supports_auto_mode,
                    )
                })
                .collect();

            assert_eq!(
                models,
                [
                    ("opus", Some("claude-opus"), true),
                    ("old", Some("old"), false)
                ]
            );
            assert!(matches!(
                session.set_model(Some("refused")).await,
                Err(Error::Refused(_))
            ));
        });
    }

    #[test]
    fn keeps_every_character() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;
            let long = "ž".repeat(300_000);

            for text in [
                "a\u{2028}b\u{2029}c",
                "a\nb\r\nc",
                "\0 \"quoted\" \\ 🦭 \\ud83d",
                &long,
            ] {
                assert_eq!(
                    ask(&session, &mut events, &format!("echo {text}")).await,
                    text
                );
            }
        });
    }

    #[test]
    fn takes_blocks_and_a_priority() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;

            session
                .send(json!([{ "type": "text", "text": "echo block" }]))
                .await
                .unwrap();
            assert_eq!(end_of_turn(&mut events).await.0, "block");

            for (priority, expected) in [
                (Priority::Now, "now"),
                (Priority::Next, "next"),
                (Priority::Later, "later"),
            ] {
                session.send_with("priority", priority).await.unwrap();
                assert_eq!(end_of_turn(&mut events).await.0, expected);
            }

            assert_eq!(ask(&session, &mut events, "priority").await, "undefined");
        });
    }

    #[test]
    fn every_message_has_its_own_id() {
        block_on(async {
            let (session, _events, _) = open(options()).await;
            let first = session.send("echo a").await.unwrap();
            let second = session.send("echo b").await.unwrap();

            assert_eq!(first.len(), 36);
            assert_ne!(first, second);
        });
    }

    #[test]
    fn passes_on_messages_of_any_kind() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;
            let raw = json!({ "type": "stream_event", "event": { "delta": { "text": "piece" } } });

            session.send(format!("raw {raw}")).await.unwrap();

            let Some(Event::Message(Message::Stream(piece))) = events.next().await
            else {
                panic!("not a piece")
            };

            assert_eq!(piece.text(), Some("piece"));
            end_of_turn(&mut events).await;
            session
                .send(r#"raw {"type":"news","number":1.5}"#)
                .await
                .unwrap();

            let Some(Event::Message(Message::Other(news))) = events.next().await
            else {
                panic!("not news")
            };

            assert_eq!(news["number"], 1.5);
        });
    }

    #[test]
    fn has_the_options_of_the_sdk() {
        block_on(async {
            let folder = tempfile::tempdir().unwrap();
            let id = "22222222-2222-4222-8222-222222222222";
            let mut options = Options {
                cwd: Some(folder.path().to_owned()),
                model: Some("haiku".to_owned()),
                effort: Some(Effort::Low),
                resume: Some(id.to_owned()),
                permission_mode: Some(PermissionMode::Plan),
                max_turns: Some(7),
                allowed_tools: vec!["Read".to_owned()],
                setting_sources: Some(vec![SettingSource::User]),
                ..options()
            };

            options
                .other
                .insert("env".to_owned(), json!({ "ADDED": "yes" }));

            let (session, mut events, _) = open(options).await;

            for (question, expected) in [
                ("flag model", "haiku"),
                ("flag effort", "low"),
                ("flag permission-mode", "plan"),
                ("flag max-turns", "7"),
                ("flag allowedTools", "Read"),
                ("flag setting-sources", "user"),
                ("flag permission-prompts", "none"),
                ("env ADDED", "yes"),
            ] {
                assert_eq!(
                    ask(&session, &mut events, question).await,
                    expected,
                    "{question}"
                );
            }

            session.send("echo hi").await.unwrap();
            assert_eq!(end_of_turn(&mut events).await.1.session_id, id);
        });
    }

    #[test]
    fn runs_beside_others() {
        block_on(async {
            let claude = start().await;
            let talks = (0..5).map(|number| {
                let claude = claude.clone();

                async move {
                    let (session, mut events, _) =
                        claude.open(options()).await.unwrap();
                    let text = format!("number {number}");

                    assert_eq!(
                        ask(&session, &mut events, &format!("echo {text}")).await,
                        text
                    );
                }
            });

            join_all(talks).await;
        });
    }

    #[test]
    fn ends_with_its_session() {
        block_on(async {
            let claude = start().await;
            let (session, mut events, _) = claude.open(options()).await.unwrap();
            let pid = ask(&session, &mut events, "pid").await;

            assert!(is_running(&pid));
            assert!(format!("{session:?}").contains("Session"));
            drop(session);
            assert!(events.next().await.is_none());
            wait_for_end(&pid);
        });
    }

    #[test]
    fn ends_with_the_last_claude() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;
            let pid = ask(&session, &mut events, "pid").await;
            let sidecar = parent_of(&pid);

            assert!(is_running(&sidecar));
            drop((session, events));
            wait_for_end(&pid);
            wait_for_end(&sidecar);
        });
    }

    #[test]
    fn ends_with_an_error_when_claude_code_crashes() {
        block_on(async {
            let claude = start().await;
            let (session, mut events, _) = claude.open(options()).await.unwrap();

            session.send("crash").await.unwrap();

            let error = loop {
                if let Event::Closed(error) = events.next().await.unwrap() {
                    break error;
                }
            };

            assert!(error.unwrap().contains('3'));
            assert!(events.next().await.is_none());
            assert!(matches!(
                session.send("echo late").await,
                Err(Error::Refused(_))
            ));
            // The others go on.
            assert!(claude.open(options()).await.is_ok());
        });
    }

    #[test]
    fn everything_ends_when_the_sidecar_is_killed() {
        block_on(async {
            let claude = start().await;
            let (session, mut events, _) = claude.open(options()).await.unwrap();
            let pid = ask(&session, &mut events, "pid").await;

            Environment::inherited()
                .command("kill")
                .args(["-9", &parent_of(&pid)])
                .status()
                .unwrap();

            assert!(matches!(events.next().await, Some(Event::Closed(Some(_)))));
            assert!(events.next().await.is_none());
            assert!(matches!(session.send("echo late").await, Err(Error::Ended)));
            assert!(matches!(claude.open(options()).await, Err(Error::Ended)));
            wait_for_end(&pid);
        });
    }

    fn parent_of(pid: &str) -> String {
        let output = Environment::inherited()
            .command("ps")
            .args(["-o", "ppid=", "-p", pid])
            .output()
            .unwrap();

        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }
}

mod start {
    use super::*;

    #[test]
    fn claude_code_that_cannot_run_is_an_error() {
        block_on(async {
            let claude = Claude::start(Settings {
                claude_code: Some("/no/such/claude".into()),
                ..Settings::default()
            })
            .await
            .unwrap();

            assert!(matches!(
                claude.open(options()).await,
                Err(Error::Refused(_))
            ));
        });
    }

    #[test]
    fn claude_code_that_refuses_to_start_is_an_error() {
        block_on(async {
            let claude = start_with(vec![("STAND_IN_REFUSES", "1")]).await;

            assert!(matches!(
                claude.open(options()).await,
                Err(Error::Refused(_))
            ));
        });
    }

    #[test]
    fn the_environment_reaches_claude_code() {
        block_on(async {
            let claude =
                start_with(vec![("CLAUDE_CONFIG_DIR", "/another/account")]).await;
            let (session, mut events, _) = claude.open(options()).await.unwrap();

            assert_eq!(
                ask(&session, &mut events, "env CLAUDE_CONFIG_DIR").await,
                "/another/account"
            );
            assert_eq!(
                ask(&session, &mut events, "env PATH").await,
                std::env::var("PATH").unwrap()
            );
        });
    }
}

mod permissions {
    use super::*;

    #[test]
    fn are_allowed_denied_or_forgotten() {
        block_on(async {
            let (session, mut events, _) = open(asking()).await;

            for (turn, expected) in [
                "ran ls",
                "ran pwd",
                "ran ls",
                "denied: no",
                "denied: Nobody answered",
            ]
            .into_iter()
            .enumerate()
            {
                session.send("run ls").await.unwrap();

                let permission = next_permission(&mut events).await;

                assert_eq!(permission.tool_name, "Bash");
                assert_eq!(permission.id, 1 + turn as u64);
                assert_eq!(permission.input, json!({ "command": "ls" }));
                assert_ne!(permission.tool_use_id, "");
                assert!(format!("{permission:?}").contains("Bash"));

                match turn {
                    0 => permission.allow(),
                    1 => permission.allow_with(json!({ "command": "pwd" })),
                    2 => permission.allow_always(),
                    3 => permission.deny("no"),
                    _ => drop(permission),
                }

                assert_eq!(end_of_turn(&mut events).await.0, expected);
            }
        });
    }

    #[test]
    fn are_denied_when_nobody_reads_the_events() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;

            assert!(
                ask(&session, &mut events, "run ls")
                    .await
                    .starts_with("denied: ")
            );
        });
    }

    #[test]
    fn are_taken_back_when_the_turn_is_interrupted() {
        block_on(async {
            let (session, mut events, _) = open(asking()).await;

            session.send("run ls").await.unwrap();

            let permission = next_permission(&mut events).await;

            session.interrupt().await.unwrap();

            let withdrawn = loop {
                if let Event::Withdrawn(id) = events.next().await.unwrap() {
                    break id;
                }
            };

            assert_eq!(permission.id, withdrawn);
            // An answer that comes late does no harm.
            permission.allow();
            assert!(end_of_turn(&mut events).await.1.is_error);
            assert_eq!(ask(&session, &mut events, "echo again").await, "again");
        });
    }
}

mod forms {
    use super::*;

    async fn next_form(events: &mut Events) -> claude_agent::Elicitation {
        loop {
            if let Event::Elicitation(form) = events.next().await.unwrap() {
                return form;
            }
        }
    }

    #[test]
    fn are_filled_in_opened_declined_or_forgotten() {
        block_on(async {
            let (session, mut events, _) = open(Options {
                asks_input: true,
                ..options()
            })
            .await;

            for (turn, expected) in [
                json!({ "action": "accept", "content": { "name": "Ada" } }),
                json!({ "action": "accept" }),
                json!({ "action": "decline" }),
                json!({ "action": "cancel" }),
            ]
            .into_iter()
            .enumerate()
            {
                session.send("form").await.unwrap();

                let form = next_form(&mut events).await;

                assert_eq!(
                    (form.server_name.as_str(), form.message.as_str()),
                    ("docs", "Who are you?")
                );
                assert_eq!(
                    form.requested_schema.as_ref().unwrap()["type"],
                    "object"
                );
                assert!(form.url.is_none());
                assert!(format!("{form:?}").contains("docs"));

                match turn {
                    0 => form.accept(json!({ "name": "Ada" }).as_object().unwrap()),
                    1 => form.open(),
                    2 => form.decline(),
                    _ => drop(form),
                }

                let answer: Value =
                    serde_json::from_str(&end_of_turn(&mut events).await.0).unwrap();

                assert_eq!(answer["action"], expected["action"]);
                assert_eq!(answer["content"], expected["content"]);
            }
        });
    }

    #[test]
    fn are_declined_when_nobody_reads_the_events() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;

            assert!(ask(&session, &mut events, "form").await.contains("decline"));
        });
    }

    #[test]
    fn are_taken_back_with_the_turn() {
        block_on(async {
            let (session, mut events, _) = open(Options {
                asks_input: true,
                ..options()
            })
            .await;

            session.send("form").await.unwrap();

            let form = next_form(&mut events).await;

            session.interrupt().await.unwrap();

            while !matches!(events.next().await.unwrap(), Event::Withdrawn(id) if id == form.id)
            {
            }
        });
    }
}

mod tools {
    use super::*;

    #[test]
    fn are_functions_in_rust() {
        block_on(async {
            let lookup =
                Tool::new("lookup", "Finds a value", |Key { key }| {
                    match key.as_str() {
                        "known" => Ok("value".to_owned()),
                        "crash" => panic!("a tool of a test crashes on purpose"),
                        _ => Err("missing".to_owned()),
                    }
                });
            let (session, mut events, _) = open(Options {
                tools: vec![lookup],
                ..options()
            })
            .await;

            let offered = ask(&session, &mut events, "tools").await;

            assert!(
                offered.contains(r#""name":"lookup""#)
                    && offered.contains("Finds a value")
            );

            for (call, expected) in [
                (r#"lookup {"key":"known"}"#, "value"),
                (r#"lookup {"key":"other"}"#, "missing (error)"),
                (r#"lookup {"key":"crash"}"#, "The tool has crashed (error)"),
                (r"lookup {}", "missing field `key` (error)"),
                (r"unheard {}", "Unknown tool: unheard (error)"),
            ] {
                assert_eq!(
                    ask(&session, &mut events, &format!("tool {call}")).await,
                    expected
                );
            }
        });
    }

    #[test]
    fn may_own_another_session() {
        block_on(async {
            let claude = start().await;
            let (helper, helper_events, _) = claude.open(options()).await.unwrap();
            let owner = Tool::new("own", "", move |Nothing {}| {
                let _ = &helper_events;

                block_on(helper.send("echo hi")).map_err(|error| error.to_string())
            });
            let (session, mut events, _) = claude
                .open(Options {
                    tools: vec![owner],
                    ..options()
                })
                .await
                .unwrap();

            assert_eq!(ask(&session, &mut events, "tool own {}").await.len(), 36);
            // Drops the helper too. With a lock held, it would wait forever.
            drop((session, events));
            assert!(claude.open(options()).await.is_ok());
        });
    }
}

mod tasks {
    use super::*;

    #[test]
    fn run_side_by_side_and_return_typed_values() {
        block_on(async {
            let claude = start().await;
            let (one, two) = try_join!(
                claude.run::<Count>(r#"json {"count":1}"#, options()),
                claude.run::<Count>(r#"json {"count":2}"#, options()),
            )
            .unwrap();

            assert_eq!(
                (one.output, two.output),
                (Count { count: 1 }, Count { count: 2 })
            );
            assert!(one.cost_usd > 0.0);
            assert_eq!(one.conversation.len(), 36);
        });
    }

    #[test]
    fn stop_the_others_when_one_fails() {
        block_on(async {
            let claude = start().await;
            let result = try_join!(
                claude.run::<Count>("hold", options()),
                claude.run::<Count>("echo no value", options()),
            );

            assert!(matches!(result, Err(Error::Failed(_))));
            assert!(
                claude
                    .run::<Count>(r#"json {"count":3}"#, options())
                    .await
                    .is_ok()
            );
        });
    }

    #[test]
    fn fail_with_a_crash_of_claude_code_and_with_another_type() {
        block_on(async {
            let claude = start().await;

            assert!(matches!(
                claude.run::<Count>("crash", options()).await,
                Err(Error::Failed(_))
            ));
            assert!(matches!(
                claude
                    .run::<Count>(r#"json {"count":"many"}"#, options())
                    .await,
                Err(Error::Data(_))
            ));
        });
    }

    /// The schema, the prompt of the second step and everything between them are data.
    #[test]
    fn with_schemas_from_data_go_one_after_another() {
        block_on(async {
            let claude = start().await;
            let ticket = json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "type": "object",
                "properties": { "title": { "$ref": "#/$defs/text" } },
                "required": ["title"],
                "additionalProperties": false,
                "$defs": { "text": { "type": "string", "minLength": 1 } },
            });
            let findings = json!({
                "type": "object",
                "properties": {
                    "ticket": ticket["$defs"]["text"],
                    "findings": { "type": "array", "items": { "type": "string" } },
                },
                "required": ["ticket", "findings"],
            });
            let first = claude
                .run_with_schema(r#"json {"title":"Crash"}"#, &ticket, options())
                .await
                .unwrap();

            assert_eq!(first.output, json!({ "title": "Crash" }));
            assert!(first.cost_usd > 0.0);
            assert_eq!(first.conversation.len(), 36);

            let input =
                json!({ "ticket": first.output["title"], "findings": ["one"] });
            let second = claude
                .run_with_schema(format!("json {input}"), &findings, options())
                .await
                .unwrap();

            assert_eq!(second.output, input);
        });
    }

    #[test]
    fn with_a_broken_schema_do_not_start_claude_code() {
        block_on(async {
            let claude = start_with(vec![("STAND_IN_REFUSES", "1")]).await;
            let run = async |schema: Value| {
                claude
                    .run_with_schema("json {}", &schema, options())
                    .await
                    .unwrap_err()
            };
            let error = run(json!({ "type": "object", "required": "all" })).await;

            assert!(matches!(error, Error::Schema(_)), "{error:?}");
            assert!(error.to_string().contains("/required: "), "{error}");
            assert!(matches!(
                run(json!({ "type": "object" })).await,
                Error::Refused(_)
            ));
        });
    }

    #[test]
    fn with_a_schema_check_the_output() {
        block_on(async {
            let claude = start().await;
            let schema = json!({
                "type": "object",
                "properties": { "count": { "type": "integer" } },
            });
            let run = async |prompt: &str| {
                claude
                    .run_with_schema(prompt, &schema, options())
                    .await
                    .unwrap_err()
            };
            let error = run(r#"json {"count":"many"}"#).await;

            assert!(matches!(error, Error::Failed(_)), "{error:?}");
            assert!(error.to_string().contains("/count: "), "{error}");
            assert!(matches!(run("echo no value").await, Error::Failed(_)));
        });
    }

    #[test]
    fn that_are_watched_tell_all_and_their_price_when_they_fail() {
        block_on(async {
            let mut heard = vec![];
            let error = start()
                .await
                .run_watched(
                    "echo no value",
                    &json!({ "type": "object" }),
                    options(),
                    pending(),
                    |message| heard.push(message.clone()),
                )
                .await
                .unwrap_err();

            assert!(matches!(error, Error::Failed(_)), "{error:?}");
            assert!(heard.iter().any(
                |it| matches!(it, Message::Assistant(it) if it.text() == "no value")
            ));
            assert!(matches!(
                heard.last(),
                Some(Message::Result(end)) if end.total_cost_usd > 0.0
            ));
        });
    }

    #[test]
    fn that_are_stopped_say_what_they_have_cost() {
        block_on(async {
            let claude = start().await;
            let schema = json!({ "type": "object" });
            let (stop, stopped) = oneshot::channel();
            let (mut stop, mut end) = (Some(stop), None);
            let error = claude
                .run_watched(
                    "hold on",
                    &schema,
                    options(),
                    async { stopped.await.unwrap() },
                    |message| match message {
                        Message::Assistant(_) => {
                            stop.take().unwrap().send(()).unwrap();
                        }
                        Message::Result(result) => end = Some(result.clone()),
                        _ => {}
                    },
                )
                .await
                .unwrap_err();

            assert!(error.to_string().contains("interrupted"), "{error}");
            assert!(end.unwrap().total_cost_usd > 0.0);

            // Before it begins, it costs nothing.
            let run = claude.run_watched(
                "hold on",
                &schema,
                options(),
                ready(()),
                |message| panic!("it has begun: {message:?}"),
            );

            assert!(matches!(run.await, Err(Error::Failed(_))));
            assert!(!claude.has_ended());
        });
    }

    #[test]
    fn never_ask_for_permissions() {
        block_on(async {
            let error = start()
                .await
                .run::<Count>("run ls", asking())
                .await
                .unwrap_err();

            assert!(error.to_string().contains("denied: "), "{error}");
        });
    }
}

mod control {
    use super::*;

    /// The last request Claude Code got.
    async fn last(session: &Session, events: &mut Events) -> Value {
        serde_json::from_str(&ask(session, events, "control").await).unwrap()
    }

    #[test]
    fn of_the_session_reaches_claude_code() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;

            session
                .set_permission_mode(PermissionMode::AcceptEdits)
                .await
                .unwrap();

            let request = last(&session, &mut events).await;

            assert_eq!(
                (&request["subtype"], &request["mode"]),
                (&json!("set_permission_mode"), &json!("acceptEdits"))
            );

            session.set_effort(Effort::Max).await.unwrap();

            let request = last(&session, &mut events).await;

            assert_eq!(request["settings"], json!({ "effortLevel": "max" }));

            session
                .apply_settings(json!({ "outputStyle": "x" }))
                .await
                .unwrap();
            assert_eq!(
                last(&session, &mut events).await["settings"],
                json!({ "outputStyle": "x" })
            );

            session.reconnect_mcp_server("docs").await.unwrap();
            assert!(
                last(&session, &mut events)
                    .await
                    .to_string()
                    .contains("docs")
            );

            session.toggle_mcp_server("docs", false).await.unwrap();

            let request = last(&session, &mut events).await;

            assert_eq!(request["enabled"], false);
            assert!(request.to_string().contains("docs"));

            session.stop_task("t1").await.unwrap();
            assert_eq!(last(&session, &mut events).await["task_id"], "t1");

            session.move_to_background(Some("u1")).await.unwrap();
            assert_eq!(last(&session, &mut events).await["tool_use_id"], "u1");

            assert!(session.move_to_background(None).await.unwrap());
            assert_eq!(
                last(&session, &mut events).await["tool_use_id"],
                Value::Null
            );
        });
    }

    #[test]
    fn changes_the_model_and_returns_the_default_one() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;

            for (model, expected) in [(Some("haiku"), "haiku"), (None, "default")] {
                session.set_model(model).await.unwrap();
                session.send("echo hi").await.unwrap();

                let Some(Event::Message(Message::Assistant(answer))) =
                    events.next().await
                else {
                    panic!("no answer")
                };

                assert_eq!(answer.message.model, expected);
                assert!(matches!(answer.message.content[0], Block::Text { .. }));
                end_of_turn(&mut events).await;
            }
        });
    }

    #[test]
    fn reads_limits_and_outputs_of_tasks() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;
            let limits = session.limits().await.unwrap().unwrap();

            assert_eq!(limits.five_hour.unwrap().utilization, Some(12.5));
            assert!(limits.seven_day.is_none());
            assert_eq!(limits.model_scoped[0].display_name, "Opus");

            let output = session.task_output("t1").await.unwrap();

            assert_eq!(
                (output.output.as_str(), output.total_bytes, output.truncated),
                ("line", 9000, true)
            );
            assert_eq!(last(&session, &mut events).await["task_id"], "t1");

            let mut outputs = session.follow_task("t2");

            assert_eq!(outputs.next().await, Some(output));
            drop(session);
            // It did not grow, so nothing comes until the end.
            assert!(outputs.next().await.is_none());
        });
    }

    #[test]
    fn takes_a_waiting_message_back() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;

            assert!(!session.cancel("m1").await.unwrap());
            assert_eq!(last(&session, &mut events).await["message_uuid"], "m1");
            session.send("hold").await.unwrap();

            let waiting =
                session.send_with("echo hi", Priority::Next).await.unwrap();

            assert!(session.cancel(&waiting).await.unwrap());
            assert!(!session.cancel(&waiting).await.unwrap());
        });
    }

    #[test]
    fn an_unknown_message_cannot_be_edited() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;

            assert!(matches!(
                session.edit("m1", "echo new").await,
                Err(Error::Refused(_))
            ));

            // Nothing has changed.
            assert_eq!(ask(&session, &mut events, "echo hi").await, "hi");
            assert!(session.conversation().is_some());
        });
    }

    /// The stand-in stores nothing. Claude Code may end before it stores a message, too.
    #[test]
    fn a_message_that_was_never_stored_is_replaced() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;
            let pid = ask(&session, &mut events, "pid").await;
            let message = session.send("hold").await.unwrap();

            session.edit(&message, "echo new").await.unwrap();
            assert_eq!(
                end_of_turn(&mut events).await.0.replace("holding", ""),
                "new"
            );
            wait_for_end(&pid);
        });
    }

    #[test]
    fn a_closed_session_cannot_be_edited() {
        block_on(async {
            let (session, mut events, _) = open(options()).await;
            let message = session.send("crash").await.unwrap();

            while events.next().await.is_some() {}
            assert!(matches!(
                session.edit(&message, "echo new").await,
                Err(Error::Refused(_))
            ));
        });
    }

    #[test]
    fn returns_typed_values() {
        block_on(async {
            let (session, mut events, _) = open(Options {
                enable_file_checkpointing: true,
                ..options()
            })
            .await;
            let context = session.context_usage().await.unwrap();

            assert_eq!((context.total_tokens, context.max_tokens), (50, 200));
            assert!((context.percentage - 25.0).abs() < f64::EPSILON);
            assert_eq!(context.other["categories"][0]["name"], "Messages");

            let servers = session.mcp_servers().await.unwrap();

            assert_eq!(
                (servers[0].name.as_str(), servers[0].status.as_str()),
                ("docs", "failed")
            );
            assert_eq!(servers[0].error.as_deref(), Some("refused"));

            let message = session.send("echo hi").await.unwrap();

            end_of_turn(&mut events).await;

            let rewind = session.rewind_files(&message, true).await.unwrap();

            assert!(rewind.can_rewind && rewind.error.is_none());
            assert_eq!(rewind.files_changed, ["a.txt"]);
            assert_eq!((rewind.insertions, rewind.deletions), (1, 2));

            let request = last(&session, &mut events).await;

            assert_eq!(
                (&request["user_message_id"], &request["dry_run"]),
                (&json!(message), &json!(true))
            );
        });
    }
}

mod stored {
    use claude_agent::{Conversations, Fork, Page, Position};

    use super::*;

    const ID: &str = "33333333-3333-4333-8333-333333333333";
    const FIRST: &str = "44444444-4444-4444-8444-444444444441";
    const SECOND: &str = "44444444-4444-4444-8444-444444444442";
    const THIRD: &str = "44444444-4444-4444-8444-444444444443";

    /// A folder of settings with one conversation in the project `/tmp/project`.
    async fn stored() -> (tempfile::TempDir, Conversations) {
        let folder = tempfile::tempdir().unwrap();
        let project =
            folder
                .path()
                .join("project")
                .canonicalize()
                .unwrap_or_else(|_| {
                    fs::create_dir(folder.path().join("project")).unwrap();
                    folder.path().join("project").canonicalize().unwrap()
                });
        let name: String = project
            .to_str()
            .unwrap()
            .chars()
            .map(|letter| {
                if letter.is_ascii_alphanumeric() {
                    letter
                } else {
                    '-'
                }
            })
            .collect();
        let transcripts = folder.path().join("projects").join(name);
        let line = |uuid: &str, parent: Option<&str>, kind: &str, message: Value| {
            json!({
                "type": kind, "uuid": uuid, "parentUuid": parent, "sessionId": ID, "cwd": project,
                "timestamp": "2026-01-02T03:04:05.678Z", "isSidechain": false, "userType": "external",
                "version": "2.1.358", "gitBranch": "main", "message": message,
            })
            .to_string()
        };
        let question = json!({ "role": "user", "content": "What is it?" });
        let answer = json!({
            "id": "m", "type": "message", "role": "assistant", "model": "claude",
            "content": [{ "type": "text", "text": "A test" }], "usage": {},
        });
        let lines = [
            line(FIRST, None, "user", question),
            line(SECOND, Some(FIRST), "assistant", answer),
        ];

        let subagents = transcripts.join(ID).join("subagents");
        let from_subagent = json!({
            "id": "n", "type": "message", "role": "assistant", "model": "claude",
            "content": [{ "type": "text", "text": "From a subagent" }], "usage": {},
        });
        let mut said: Value =
            serde_json::from_str(&line(THIRD, None, "assistant", from_subagent))
                .unwrap();

        said["isSidechain"] = true.into();
        said["agentId"] = "a1".into();

        fs::create_dir_all(&subagents).unwrap();
        fs::write(subagents.join("agent-a1.jsonl"), format!("{said}\n")).unwrap();
        fs::write(
            transcripts.join(format!("{ID}.jsonl")),
            lines.join("\n") + "\n",
        )
        .unwrap();

        let claude =
            start_with(vec![("CLAUDE_CONFIG_DIR", folder.path().to_str().unwrap())])
                .await;

        (folder, claude.conversations(project))
    }

    #[test]
    fn conversations_are_listed_and_read() {
        block_on(async {
            let (_folder, conversations) = stored().await;
            let list = conversations.list(Page::default()).await.unwrap();

            assert_eq!(list.len(), 1);
            assert_eq!(list[0].session_id, ID);
            assert_eq!(list[0].first_prompt.as_deref(), Some("What is it?"));
            assert_eq!(list[0].git_branch.as_deref(), Some("main"));
            assert!(
                list[0].last_modified.unwrap().elapsed().unwrap()
                    < Duration::from_mins(1)
            );
            assert!(list[0].created_at.is_some());

            let nothing = Page {
                limit: Some(5),
                offset: 1,
            };

            assert!(conversations.list(nothing).await.unwrap().is_empty());
            assert!(conversations.get(ID).await.unwrap().is_some());
            assert!(conversations.get(FIRST).await.unwrap().is_none());

            let messages =
                conversations.messages(ID, Page::default()).await.unwrap();
            let [Message::User(question), Message::Assistant(answer)] =
                messages.as_slice()
            else {
                panic!("{messages:?}")
            };

            assert_eq!(question.message.content.text(), "What is it?");
            assert_eq!(answer.text(), "A test");

            let second = Page {
                limit: Some(1),
                offset: 1,
            };

            assert_eq!(conversations.messages(ID, second).await.unwrap().len(), 1);
            assert_eq!(conversations.subagents(ID).await.unwrap(), ["a1"]);

            let messages = conversations
                .subagent_messages(ID, "a1", Page::default())
                .await
                .unwrap();
            let [Message::Assistant(answer)] = messages.as_slice() else {
                panic!("{messages:?}")
            };

            assert_eq!(answer.text(), "From a subagent");
        });
    }

    #[test]
    fn conversations_are_changed() {
        block_on(async {
            let (_folder, conversations) = stored().await;

            conversations.rename(ID, "Title").await.unwrap();
            conversations.tag(ID, Some("later")).await.unwrap();
            conversations.archive(ID).await.unwrap();

            let changed = conversations.get(ID).await.unwrap().unwrap();

            assert_eq!(changed.custom_title.as_deref(), Some("Title"));
            assert_eq!(changed.summary, "Title");
            assert_eq!(changed.tag.as_deref(), Some("later"));
            assert!(changed.archived);

            conversations.tag(ID, None).await.unwrap();
            conversations.unarchive(ID).await.unwrap();

            let changed = conversations.get(ID).await.unwrap().unwrap();

            assert!(changed.tag.is_none() && !changed.archived);
        });
    }

    #[test]
    fn a_conversation_is_copied_and_deleted() {
        block_on(async {
            let (_folder, conversations) = stored().await;
            let whole = conversations.fork(ID, Fork::default()).await.unwrap();
            let part = conversations
                .fork(
                    ID,
                    Fork {
                        until: Some(Position::After(FIRST.to_owned())),
                        title: None,
                    },
                )
                .await
                .unwrap();

            assert_eq!(
                conversations
                    .messages(&whole, Page::default())
                    .await
                    .unwrap()
                    .len(),
                2
            );
            assert_eq!(
                conversations
                    .messages(&part, Page::default())
                    .await
                    .unwrap()
                    .len(),
                1
            );

            conversations.delete(ID).await.unwrap();
            assert!(conversations.get(ID).await.unwrap().is_none());
            assert_eq!(conversations.list(Page::default()).await.unwrap().len(), 2);
        });
    }

    #[test]
    fn a_new_conversation_has_no_id_until_claude_code_says_it() {
        block_on(async {
            let (folder, _) = stored().await;
            let claude = start_with(vec![(
                "CLAUDE_CONFIG_DIR",
                folder.path().to_str().unwrap(),
            )])
            .await;
            let (session, mut events, _) = claude
                .open(Options {
                    resume: Some(ID.to_owned()),
                    ..asking()
                })
                .await
                .unwrap();

            assert_eq!(session.conversation().as_deref(), Some(ID));
            // The stand-in only asks and says nothing yet.
            session.edit(SECOND, "run ls").await.unwrap_err();
            session.edit(FIRST, "run ls").await.unwrap();

            let permission = next_permission(&mut events).await;

            assert_eq!(session.conversation(), None);
            permission.allow();
            assert_eq!(end_of_turn(&mut events).await.0, "ran ls");
            assert_ne!(session.conversation().unwrap(), ID);
        });
    }

    #[test]
    fn a_copy_ends_where_it_is_told_to_and_has_a_title() {
        block_on(async {
            let (_folder, conversations) = stored().await;
            let before = |message: &str| Fork {
                until: Some(Position::Before(message.to_owned())),
                title: Some("Another way".to_owned()),
            };
            let copy = conversations.fork(ID, before(SECOND)).await.unwrap();

            assert_eq!(
                conversations
                    .messages(&copy, Page::default())
                    .await
                    .unwrap()
                    .len(),
                1
            );
            assert_eq!(
                conversations.get(&copy).await.unwrap().unwrap().summary,
                "Another way"
            );

            for message in [FIRST, THIRD] {
                let error =
                    conversations.fork(ID, before(message)).await.unwrap_err();

                assert!(error.to_string().contains("nothing before"), "{error}");
            }
        });
    }

    #[test]
    fn a_wrong_id_is_an_error() {
        block_on(async {
            let (_folder, conversations) = stored().await;

            assert!(matches!(
                conversations.rename("wrong", "x").await,
                Err(Error::Refused(_))
            ));
        });
    }
}

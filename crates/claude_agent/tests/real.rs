//! The real Claude Code over the whole crate, only the model is played by `FakeApi`. Every test also
//! checks that each message Claude Code sent fits the types and loses nothing.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "support/fake_api.rs"]
mod fake_api;
#[path = "support/messages.rs"]
mod messages;
#[path = "support/recorder.rs"]
mod recorder;

use std::{fs, path::PathBuf};

use claude_agent::{
    Block, Claude, Content, Effort, Error, Event, Events, Fork, Message, Options,
    Page, Permission, PermissionMode, Position, Session, Settings, SystemPrompt,
    Tool, TurnResult,
};
use fake_api::{FakeApi, Reply, text, tool};
use futures::{StreamExt, executor::block_on};
use messages::{messages_in, problem_with};
use recorder::recorder;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;

#[derive(Debug, Deserialize, JsonSchema, PartialEq)]
struct Count {
    count: u32,
}

#[derive(Deserialize, JsonSchema)]
struct City {
    name: String,
}

struct World {
    api: FakeApi,
    claude: Claude,
    folder: TempDir,
    record: PathBuf,
}

/// Everything that happened in a turn.
struct Turn {
    messages: Vec<Message>,
    result: TurnResult,
    asked: usize,
}

impl World {
    /// `name` is the one of the record, so it is different in every test.
    async fn new(name: &str, replies: impl IntoIterator<Item = Reply>) -> Self {
        let api = FakeApi::start(replies);
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");

        fs::create_dir_all(folder.path().join("project")).unwrap();
        fs::create_dir_all(&home).unwrap();

        let home = home.to_str().unwrap();
        let variables = [
            ("ANTHROPIC_API_KEY", "fake"),
            ("ANTHROPIC_BASE_URL", api.url.as_str()),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
            ("CLAUDE_CONFIG_DIR", home),
            ("HOME", home),
        ];
        let (program, record) = recorder(folder.path(), name, &variables);
        let claude = Claude::start(Settings {
            claude_code: Some(program),
            // The sidecar itself reads stored conversations.
            env: vec![("CLAUDE_CONFIG_DIR".into(), home.into())],
            ..Settings::default()
        })
        .await
        .unwrap();

        Self {
            api,
            claude,
            folder,
            record,
        }
    }

    fn project(&self) -> PathBuf {
        self.folder.path().canonicalize().unwrap().join("project")
    }

    fn options(&self) -> Options {
        Options {
            cwd: Some(self.project()),
            system_prompt: Some(SystemPrompt::Custom("A test".to_owned())),
            permission_mode: Some(PermissionMode::Default),
            builtin_tools: Some(vec![]),
            include_partial_messages: true,
            asks_permission: true,
            strict_mcp_config: true,
            ..Options::default()
        }
    }

    async fn open(&self, options: Options) -> (Session, Events) {
        let (session, events, about) = self.claude.open(options).await.unwrap();

        assert!(
            !about.models.is_empty() && !about.models[0].display_name.is_empty()
        );
        assert!(!about.commands.is_empty() && !about.commands[0].name.is_empty());

        (session, events)
    }

    /// Everything the model was told in the last request.
    fn told(&self) -> String {
        self.api.requests().last().unwrap()["messages"].to_string()
    }

    fn check(&self) {
        let problems: Vec<_> = messages_in(&self.record)
            .filter_map(|raw| problem_with(&raw))
            .collect();

        assert_eq!(problems, [] as [String; 0]);
        assert!(messages_in(&self.record).count() > 0);
    }
}

impl Turn {
    fn text(&self) -> String {
        let answers = self.messages.iter().filter_map(|message| match message {
            Message::Assistant(answer) => Some(answer.text()),
            _ => None,
        });

        answers.collect()
    }

    /// The outputs of tools and whether they are errors.
    fn outputs(&self) -> Vec<(String, bool)> {
        let blocks = self.messages.iter().filter_map(|message| match message {
            Message::User(user) => match &user.message.content {
                Content::Blocks(blocks) => Some(blocks),
                Content::Text(_) => None,
            },
            _ => None,
        });

        blocks
            .flatten()
            .filter_map(|block| match block {
                Block::ToolResult {
                    content, is_error, ..
                } => Some((content.text(), is_error.unwrap_or_default())),
                _ => None,
            })
            .collect()
    }
}

/// Reads to the end of the turn and answers permissions.
async fn turn(events: &mut Events, mut decide: impl FnMut(Permission)) -> Turn {
    let mut messages = vec![];
    let mut asked = 0;

    loop {
        match events.next().await.unwrap() {
            Event::Message(Message::Result(result)) => {
                return Turn {
                    messages,
                    result,
                    asked,
                };
            }
            Event::Message(message) => messages.push(message),
            Event::Permission(permission) => {
                asked += 1;
                decide(permission);
            }
            Event::Elicitation(_) | Event::Withdrawn(_) => {}
            Event::Closed(error) => panic!("closed: {error:?}"),
        }
    }
}

#[expect(clippy::needless_pass_by_value, reason = "it stands for a decision")]
fn nobody_asks(permission: Permission) {
    panic!("{permission:?}");
}

#[test]
fn an_answer_comes_in_pieces_and_whole() {
    block_on(async {
        let said = "Hello \u{2028}\u{2029} 🦭 \"quoted\" \\ \n end";
        let answer = Reply::Blocks(vec![
            json!({ "type": "thinking", "thinking": "Let me think about it" }),
            json!({ "type": "text", "text": said }),
        ]);
        let world = World::new("pieces", [answer, text("Second")]).await;
        let (session, mut events) = world.open(world.options()).await;
        let question = "What\u{2028}is \u{2029} it 🦭?";

        session.send(question).await.unwrap();

        let first = turn(&mut events, nobody_asks).await;
        let mut pieces = (String::new(), String::new());

        for message in &first.messages {
            if let Message::Stream(piece) = message {
                pieces.0 += piece.thinking().unwrap_or_default();
                pieces.1 += piece.text().unwrap_or_default();
            }
        }

        assert_eq!(
            pieces,
            ("Let me think about it".to_owned(), said.to_owned())
        );
        assert_eq!(first.text(), said);
        assert!(
            world
                .told()
                .contains(&serde_json::to_string(question).unwrap())
        );
        assert!(!first.result.is_error);
        assert_eq!(first.result.subtype, "success");
        assert_eq!(first.result.result.as_deref(), Some(said));
        assert!(first.result.total_cost_usd > 0.0 && first.result.duration_ms > 0.0);
        assert_eq!(first.result.usage.input_tokens, Some(100));
        assert_eq!(first.result.usage.output_tokens, Some(5));

        let Some(Message::System(init)) = first
            .messages
            .iter()
            .find(|message| matches!(message, Message::System(news) if news.subtype == "init"))
        else {
            panic!("no init")
        };

        assert_eq!(init.session_id, first.result.session_id);
        assert_eq!(init.other["cwd"], json!(world.project()));

        session.send("And?").await.unwrap();

        let second = turn(&mut events, nobody_asks).await;

        assert_eq!(second.text(), "Second");
        assert_eq!(second.result.session_id, first.result.session_id);
        assert!(second.result.total_cost_usd > first.result.total_cost_usd);
        world.check();
    });
}

#[test]
fn an_image_reaches_the_model() {
    block_on(async {
        let world = World::new("image", [text("A dot")]).await;
        let (session, mut events) = world.open(world.options()).await;
        let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

        session
            .send(json!([
                { "type": "text", "text": "What is it?" },
                { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": dot } },
            ]))
            .await
            .unwrap();

        assert_eq!(turn(&mut events, nobody_asks).await.text(), "A dot");
        assert!(world.told().contains(r#""type":"image""#));
        world.check();
    });
}

#[test]
fn a_tool_in_rust_is_called() {
    block_on(async {
        let name = "mcp__host__get_code";
        let world = World::new(
            "host_tool",
            [
                tool(name, &json!({ "name": "Brno" })),
                tool(name, &json!({ "name": "Atlantis" })),
                text("Done"),
            ],
        )
        .await;
        let get_code =
            Tool::new("get_code", "Returns the code of a city", |city: City| {
                match city.name.as_str() {
                    "Brno" => Ok("XK-4917".to_owned()),
                    name => Err(format!("{name} does not exist")),
                }
            });
        let (session, mut events) = world
            .open(Options {
                tools: vec![get_code],
                allowed_tools: vec![name.to_owned()],
                ..world.options()
            })
            .await;

        session.send("Codes?").await.unwrap();

        let turn = turn(&mut events, nobody_asks).await;

        assert_eq!(
            turn.outputs(),
            [
                ("XK-4917".to_owned(), false),
                ("Atlantis does not exist".to_owned(), true)
            ]
        );
        assert_eq!(turn.text(), "Done");

        let offered = world.api.requests()[0]["tools"].to_string();

        assert!(
            offered.contains(name) && offered.contains("Returns the code of a city")
        );
        assert_eq!(session.mcp_servers().await.unwrap()[0].status, "connected");
        world.check();
    });
}

/// A turn in which Claude writes files.
async fn writing(
    name: &str,
    files: &[&str],
    decide: impl FnMut(Permission),
) -> (World, Turn) {
    let replies = files
        .iter()
        .map(|file| tool("Write", &json!({ "file_path": file, "content": "hi" })));
    let world = World::new(name, replies.chain([text("Done")])).await;
    let (session, mut events) = world
        .open(Options {
            builtin_tools: Some(vec!["Write".to_owned()]),
            ..world.options()
        })
        .await;

    session.send("Write").await.unwrap();

    let turn = turn(&mut events, decide).await;

    assert_eq!(turn.text(), "Done");
    world.check();

    (world, turn)
}

#[test]
fn a_file_is_written_only_with_a_permission() {
    block_on(async {
        let mut decisions = [true, false].into_iter();
        let (world, turn) =
            writing("permission", &["yes.txt", "no.txt"], |permission| {
                assert_eq!(permission.tool_name, "Write");
                assert_eq!(permission.tool_use_id, "toolu_Write");
                assert_eq!(permission.input["content"], "hi");

                if decisions.next().unwrap() {
                    permission.allow();
                } else {
                    permission.deny("Not this one");
                }
            })
            .await;

        assert_eq!(turn.asked, 2);
        assert_eq!(
            fs::read_to_string(world.project().join("yes.txt")).unwrap(),
            "hi"
        );
        assert!(!world.project().join("no.txt").exists());
        assert!(turn.outputs()[1].0.contains("Not this one") && turn.outputs()[1].1);
    });
}

#[test]
fn a_permission_changes_the_input() {
    block_on(async {
        let (world, _) = writing("changed_input", &["a.txt"], |permission| {
            let mut input = permission.input.clone();

            input["content"] = "changed".into();
            permission.allow_with(input);
        })
        .await;

        assert_eq!(
            fs::read_to_string(world.project().join("a.txt")).unwrap(),
            "changed"
        );
    });
}

#[test]
fn a_permission_for_always_is_not_asked_again() {
    block_on(async {
        let (world, turn) = writing("always", &["a.txt", "b.txt"], |permission| {
            assert_ne!(permission.suggestions, [] as [Value; 0]);
            permission.allow_always();
        })
        .await;

        assert_eq!(turn.asked, 1);
        assert!(world.project().join("b.txt").exists());
    });
}

#[test]
fn a_question_for_the_user_gets_an_answer() {
    block_on(async {
        let question = json!({
            "question": "Which colour?", "header": "Colour", "multiSelect": false,
            "options": [
                { "label": "Red", "description": "Warm" },
                { "label": "Blue", "description": "Cold" },
            ],
        });
        let ask = tool("AskUserQuestion", &json!({ "questions": [question] }));
        let world = World::new("question", [ask, text("Done")]).await;
        let (session, mut events) = world
            .open(Options {
                builtin_tools: Some(vec!["AskUserQuestion".to_owned()]),
                ..world.options()
            })
            .await;

        session.send("Ask me").await.unwrap();

        let turn = turn(&mut events, |permission| {
            let mut input = permission.input.clone();

            assert_eq!(input["questions"][0]["question"], "Which colour?");
            input["answers"] = json!({ "Which colour?": "Blue" });
            permission.allow_with(input);
        })
        .await;

        let (output, is_error) = &turn.outputs()[0];

        assert_eq!((turn.asked, *is_error), (1, false), "{output}");
        assert!(output.contains(r#""Which colour?"="Blue""#), "{output}");
        world.check();
    });
}

#[test]
fn a_task_returns_a_typed_value() {
    block_on(async {
        let world = World::new(
            "typed",
            [
                tool("StructuredOutput", &json!({ "count": 3 })),
                text("Done"),
            ],
        )
        .await;
        let answer = world
            .claude
            .run::<Count>("How many?", world.options())
            .await
            .unwrap();

        assert_eq!(answer.output, Count { count: 3 });
        assert!(answer.cost_usd > 0.0);
        assert_eq!(answer.conversation.len(), 36);
        world.check();
    });
}

#[test]
fn a_task_with_a_schema_from_data_returns_what_fits_it() {
    block_on(async {
        let world = World::new(
            "schema",
            [
                tool("StructuredOutput", &json!({ "day": 1 })),
                tool("StructuredOutput", &json!({ "day": "2026-12-29" })),
                tool("StructuredOutput", &json!({ "day": "today" })),
            ],
        )
        .await;
        let mut schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": { "day": { "$ref": "#/$defs/day" } },
            "required": ["day"],
            "$defs": { "day": { "type": "string", "format": "date" } },
        });
        let run = async |schema: &Value| {
            world
                .claude
                .run_with_schema("Which day?", schema, world.options())
                .await
        };

        // Claude Code refuses the first output by itself and the model tries again.
        assert_eq!(
            run(&schema).await.unwrap().output,
            json!({ "day": "2026-12-29" })
        );
        assert!(world.told().contains("/day: must be string"));

        // It does not check formats.
        let error = run(&schema).await.unwrap_err();

        assert!(
            matches!(&error, Error::Failed(reason) if reason.contains("/day: "))
        );

        // The model gets the schema as it is, only without the name of the draft.
        let requests = world.api.requests();
        let given = requests[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "StructuredOutput")
            .unwrap();

        schema.as_object_mut().unwrap().remove("$schema");
        assert_eq!(given["input_schema"], schema);

        // A keyword it does not know ends the step before the model is asked.
        schema["x-column"] = json!(1);

        let error = run(&schema).await.unwrap_err();

        assert!(
            matches!(&error, Error::Refused(reason) if reason.contains("x-column"))
        );
        assert_eq!(world.api.requests().len(), 3);
        world.check();
    });
}

#[test]
fn an_error_of_the_api_ends_the_turn() {
    block_on(async {
        // Claude Code tries other models too, so the API refuses everything for now.
        let world = World::new("api_error", []).await;
        let failed = world
            .claude
            .run::<Count>("How many?", world.options())
            .await;

        assert!(
            matches!(&failed, Err(Error::Failed(reason)) if reason.contains("Refused by the test")),
            "{failed:?}"
        );

        let (session, mut events) = world.open(world.options()).await;

        session.send("Hi").await.unwrap();
        assert!(turn(&mut events, nobody_asks).await.result.is_error);
        // The conversation goes on.
        world.api.plan(text("Better"));
        session.send("Again").await.unwrap();
        assert_eq!(turn(&mut events, nobody_asks).await.text(), "Better");
        world.check();
    });
}

#[test]
fn an_interrupted_answer_ends_and_the_next_one_comes() {
    block_on(async {
        let world = World::new(
            "interrupted",
            [Reply::Endless("One two three"), text("Ready")],
        )
        .await;
        let (session, mut events) = world.open(world.options()).await;

        session.send("Count").await.unwrap();

        while !matches!(events.next().await, Some(Event::Message(Message::Stream(piece))) if piece.text().is_some())
        {
        }

        session.interrupt().await.unwrap();
        assert!(turn(&mut events, nobody_asks).await.result.is_error);
        session.send("Go on").await.unwrap();
        assert_eq!(turn(&mut events, nobody_asks).await.text(), "Ready");
        world.check();
    });
}

#[test]
fn a_turn_has_a_limit() {
    block_on(async {
        let again =
            || tool("Write", &json!({ "file_path": "a.txt", "content": "hi" }));
        let world = World::new("limit", [again(), again(), again()]).await;
        let (session, mut events) = world
            .open(Options {
                builtin_tools: Some(vec!["Write".to_owned()]),
                max_turns: Some(1),
                ..world.options()
            })
            .await;

        session.send("Write").await.unwrap();

        let turn = turn(&mut events, Permission::allow).await;

        assert_eq!(turn.result.subtype, "error_max_turns");
        assert!(turn.result.is_error && turn.result.result.is_none());
        assert_eq!(world.api.requests().len(), 1);
        world.check();
    });
}

#[test]
fn the_session_takes_another_model_and_mode() {
    block_on(async {
        let replies = [
            text("One"),
            text("Two"),
            tool("Write", &json!({ "file_path": "a.txt", "content": "hi" })),
            text("Three"),
        ];
        let world = World::new("changes", replies).await;
        let (session, mut events) = world
            .open(Options {
                model: Some("sonnet".to_owned()),
                builtin_tools: Some(vec!["Write".to_owned()]),
                ..world.options()
            })
            .await;

        session.send("1").await.unwrap();
        turn(&mut events, nobody_asks).await;
        session.set_model(Some("opus")).await.unwrap();
        session.set_effort(Effort::Low).await.unwrap();
        session.send("2").await.unwrap();
        turn(&mut events, nobody_asks).await;
        session
            .set_permission_mode(PermissionMode::AcceptEdits)
            .await
            .unwrap();
        session.send("3").await.unwrap();
        turn(&mut events, nobody_asks).await;

        let requests = world.api.requests();

        assert!(requests[0]["model"].as_str().unwrap().contains("sonnet"));
        assert!(requests[1]["model"].as_str().unwrap().contains("opus"));
        assert_eq!(requests[1]["output_config"]["effort"], "low");
        assert!(world.project().join("a.txt").exists());

        let context = session.context_usage().await.unwrap();

        assert!(
            context.total_tokens > 0 && context.max_tokens >= context.total_tokens
        );
        assert!(context.model.contains("opus"));
        world.check();
    });
}

#[test]
fn files_return_to_the_state_before_a_message() {
    block_on(async {
        let world = World::new(
            "rewind",
            [
                tool("Write", &json!({ "file_path": "a.txt", "content": "hi" })),
                text("Done"),
            ],
        )
        .await;
        let (session, mut events) = world
            .open(Options {
                builtin_tools: Some(vec!["Write".to_owned()]),
                permission_mode: Some(PermissionMode::AcceptEdits),
                enable_file_checkpointing: true,
                ..world.options()
            })
            .await;
        let message = session.send("Write").await.unwrap();
        let file = world.project().join("a.txt");

        turn(&mut events, nobody_asks).await;
        assert!(file.exists());

        let preview = session.rewind_files(&message, true).await.unwrap();

        assert!(preview.can_rewind, "{preview:?}");
        assert_eq!(preview.files_changed.len(), 1);
        assert!(file.exists());
        assert!(
            session
                .rewind_files(&message, false)
                .await
                .unwrap()
                .can_rewind
        );
        assert!(!file.exists());
        world.check();
    });
}

#[test]
fn a_conversation_is_stored_and_goes_on() {
    block_on(async {
        let world = World::new("stored", [text("Remembered"), text("Walrus")]).await;
        let (session, mut events) = world.open(world.options()).await;

        session.send("Remember walrus").await.unwrap();

        let id = turn(&mut events, nobody_asks).await.result.session_id;

        drop(session);
        while events.next().await.is_some() {}

        let stored = world.claude.conversations(world.project());
        let list = stored.list(Page::default()).await.unwrap();

        assert_eq!(list.len(), 1);
        assert_eq!(list[0].session_id, id);
        assert_eq!(list[0].first_prompt.as_deref(), Some("Remember walrus"));

        let messages = stored.messages(&id, Page::default()).await.unwrap();
        let [Message::User(question), Message::Assistant(answer)] =
            messages.as_slice()
        else {
            panic!("{messages:?}")
        };

        assert_eq!(question.message.content.text(), "Remember walrus");
        assert_eq!(answer.text(), "Remembered");

        let (session, mut events) = world
            .open(Options {
                resume: Some(id.clone()),
                ..world.options()
            })
            .await;

        session.send("What was it?").await.unwrap();
        assert_eq!(turn(&mut events, nobody_asks).await.result.session_id, id);

        let context = world.api.requests()[1]["messages"].to_string();

        assert!(
            context.contains("Remember walrus") && context.contains("Remembered")
        );
        world.check();
    });
}

#[test]
fn a_subagent_works_for_the_main_one() {
    block_on(async {
        let work = json!({
            "description": "Look", "prompt": "Look around", "subagent_type": "helper", "run_in_background": false,
        });
        let world = World::new(
            "subagent",
            [tool("Task", &work), text("From the helper"), text("Done")],
        )
        .await;
        let mut options = Options {
            builtin_tools: Some(vec!["Task".to_owned()]),
            allowed_tools: vec!["Task".to_owned()],
            ..world.options()
        };

        options.other.insert(
            "agents".to_owned(),
            json!({ "helper": { "description": "Helps", "prompt": "You help" } }),
        );
        options
            .other
            .insert("forwardSubagentText".to_owned(), json!(true));

        let (session, mut events) = world.open(options).await;

        session.send("Delegate").await.unwrap();

        let turn = turn(&mut events, nobody_asks).await;
        let from_helper: Vec<_> = turn
            .messages
            .iter()
            .filter_map(|message| match message {
                Message::Assistant(answer)
                    if answer.parent_tool_use_id.is_some() =>
                {
                    Some(answer.text())
                }
                _ => None,
            })
            .collect();

        assert_eq!(from_helper, ["From the helper"]);
        assert!(turn.outputs().last().unwrap().0.contains("From the helper"));

        let stored = world.claude.conversations(world.project());
        let helpers = stored.subagents(&turn.result.session_id).await.unwrap();
        let said = stored
            .subagent_messages(&turn.result.session_id, &helpers[0], Page::default())
            .await
            .unwrap();

        assert_eq!(helpers.len(), 1);
        assert!(said.iter().any(|message| matches!(message, Message::Assistant(answer) if answer.text() == "From the helper")));
        world.check();
    });
}

#[test]
fn a_command_goes_on_in_the_background_and_is_stopped() {
    block_on(async {
        let sleep = tool(
            "Bash",
            &json!({ "command": "sleep 60", "description": "Sleep" }),
        );
        let world =
            World::new("background", [sleep, text("Later"), text("It was stopped")])
                .await;
        let (session, mut events) = world
            .open(Options {
                builtin_tools: Some(vec!["Bash".to_owned()]),
                allowed_tools: vec!["Bash".to_owned()],
                ..world.options()
            })
            .await;

        session.send("Sleep").await.unwrap();

        let task = next_news(&mut events, "task_started").await["task_id"].clone();

        assert!(
            session
                .move_to_background(Some("toolu_Bash"))
                .await
                .unwrap()
        );
        assert_eq!(turn(&mut events, nobody_asks).await.text(), "Later");
        session.stop_task(task.as_str().unwrap()).await.unwrap();
        assert_eq!(
            next_news(&mut events, "task_notification").await["status"],
            "stopped"
        );
        world.check();
    });
}

async fn next_news(
    events: &mut Events,
    subtype: &str,
) -> serde_json::Map<String, Value> {
    loop {
        match events.next().await.unwrap() {
            Event::Message(Message::System(news)) if news.subtype == subtype => {
                return news.other;
            }
            Event::Closed(error) => panic!("closed: {error:?}"),
            _ => {}
        }
    }
}

/// What the model was told by the user and what it said, without what Claude Code adds.
fn dialogue(request: &Value) -> Vec<String> {
    let blocks =
        request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|message| match &message["content"] {
                Value::Array(blocks) => blocks
                    .iter()
                    .map(|block| {
                        block["text"].as_str().unwrap_or_default().to_owned()
                    })
                    .collect(),
                content => vec![content.as_str().unwrap_or_default().to_owned()],
            });

    blocks
        .filter(|text| text.starts_with("Q:") || text.starts_with("A:"))
        .collect()
}

fn answers(count: usize) -> Vec<Reply> {
    ["A:1", "A:2", "A:3", "A:4", "A:5", "A:6"]
        .into_iter()
        .take(count)
        .map(text)
        .collect()
}

/// Sends messages one after another and returns their ids.
async fn talk(
    session: &Session,
    events: &mut Events,
    questions: &[&str],
) -> Vec<String> {
    let mut ids = vec![];

    for question in questions {
        ids.push(session.send(*question).await.unwrap());
        turn(events, nobody_asks).await;
    }

    ids
}

async fn history(world: &World, conversation: &str) -> Vec<String> {
    let messages = world
        .claude
        .conversations(None)
        .messages(conversation, Page::default())
        .await
        .unwrap();

    messages
        .iter()
        .map(|message| match message {
            Message::Assistant(answer) => answer.text(),
            Message::User(user) if user.is_compact_summary => "(summary)".to_owned(),
            Message::User(user) => user.message.content.text(),
            other => panic!("{other:?}"),
        })
        .filter(|text| !text.starts_with('<'))
        .collect()
}

mod edit {
    use super::*;

    #[test]
    fn makes_claude_forget_what_came_after() {
        block_on(async {
            let world = World::new("edit", answers(6)).await;
            let (session, mut events) = world.open(world.options()).await;
            let ids = talk(&session, &mut events, &["Q:1", "Q:2", "Q:3"]).await;
            let conversation = session.conversation().unwrap();
            let second = session.edit(&ids[1], "Q:2 edited").await.unwrap();

            assert_eq!(turn(&mut events, nobody_asks).await.text(), "A:4");
            assert_eq!(
                dialogue(&world.api.requests()[3]),
                ["Q:1", "A:1", "Q:2 edited"]
            );

            // It can be edited again and the conversation goes on.
            session.edit(&second, "Q:2 again").await.unwrap();
            turn(&mut events, nobody_asks).await;
            talk(&session, &mut events, &["Q:4"]).await;
            assert_eq!(
                dialogue(&world.api.requests()[5]),
                ["Q:1", "A:1", "Q:2 again", "A:5", "Q:4"]
            );
            assert_eq!(session.conversation().unwrap(), conversation);

            // The same after the session is over.
            drop(session);
            while events.next().await.is_some() {}
            assert_eq!(
                history(&world, &conversation).await,
                ["Q:1", "A:1", "Q:2 again", "A:5", "Q:4", "A:6"]
            );

            let copy = world
                .claude
                .conversations(world.project())
                .fork(&conversation, Fork::default())
                .await
                .unwrap();

            assert_eq!(
                history(&world, &copy).await,
                ["Q:1", "A:1", "Q:2 again", "A:5", "Q:4", "A:6"]
            );
            world.check();
        });
    }

    #[test]
    fn works_in_a_resumed_conversation() {
        block_on(async {
            let world = World::new("edit_resumed", answers(4)).await;
            let (session, mut events) = world.open(world.options()).await;

            talk(&session, &mut events, &["Q:1", "Q:2"]).await;

            let conversation = session.conversation().unwrap();

            drop(session);
            while events.next().await.is_some() {}

            let stored = world
                .claude
                .conversations(None)
                .messages(&conversation, Page::default())
                .await
                .unwrap();
            let (session, mut events) = world
                .open(Options {
                    resume: Some(conversation.clone()),
                    ..world.options()
                })
                .await;

            assert_eq!(session.conversation().as_ref(), Some(&conversation));
            session
                .edit(stored[2].uuid().unwrap(), "Q:2 edited")
                .await
                .unwrap();
            turn(&mut events, nobody_asks).await;
            assert_eq!(
                dialogue(&world.api.requests()[2]),
                ["Q:1", "A:1", "Q:2 edited"]
            );
            world.check();
        });
    }

    #[test]
    fn of_the_first_message_begins_a_new_conversation() {
        block_on(async {
            let world = World::new("edit_first", answers(3)).await;
            let (session, mut events) = world.open(world.options()).await;
            let ids = talk(&session, &mut events, &["Q:1", "Q:2"]).await;
            let original = session.conversation().unwrap();

            session.edit(&ids[0], "Q:1 edited").await.unwrap();
            turn(&mut events, nobody_asks).await;

            let conversation = session.conversation().unwrap();

            assert_eq!(dialogue(&world.api.requests()[2]), ["Q:1 edited"]);
            assert_ne!(conversation, original);
            assert_eq!(history(&world, &conversation).await, ["Q:1 edited", "A:3"]);
            assert_eq!(
                history(&world, &original).await,
                ["Q:1", "A:1", "Q:2", "A:2"]
            );
            world.check();
        });
    }

    #[test]
    fn of_a_message_before_a_compaction_goes_on_in_a_copy() {
        block_on(async {
            let world = World::new("edit_compacted", answers(6)).await;
            let (session, mut events) = world.open(world.options()).await;
            let ids =
                talk(&session, &mut events, &["Q:1", "Q:2", "/compact", "Q:3"])
                    .await;
            let original = session.conversation().unwrap();
            let whole = ["Q:1", "A:1", "Q:2", "A:2", "(summary)", "Q:3"];

            // Claude Code may ask for the summary more than once.
            assert_eq!(history(&world, &original).await[..6], whole);

            session.edit(&ids[1], "Q:2 edited").await.unwrap();

            let answer = turn(&mut events, nobody_asks).await.text();
            let copy = session.conversation().unwrap();

            assert_eq!(
                dialogue(world.api.requests().last().unwrap()),
                ["Q:1", "A:1", "Q:2 edited"]
            );
            assert_ne!(copy, original);
            assert_eq!(
                history(&world, &copy).await,
                ["Q:1", "A:1", "Q:2 edited", &answer]
            );
            assert_eq!(history(&world, &original).await[..6], whole);
            world.check();
        });
    }

    #[test]
    fn stops_what_claude_does_and_its_questions() {
        block_on(async {
            let write =
                tool("Write", &json!({ "file_path": "a.txt", "content": "hi" }));
            let world = World::new(
                "edit_working",
                [text("A:1"), write, Reply::Endless("A:2"), text("A:3")],
            )
            .await;
            let (session, mut events) = world
                .open(Options {
                    builtin_tools: Some(vec!["Write".to_owned()]),
                    ..world.options()
                })
                .await;

            talk(&session, &mut events, &["Q:1"]).await;

            let asking = session.send("Q:2").await.unwrap();
            let permission = loop {
                if let Event::Permission(permission) = events.next().await.unwrap() {
                    break permission;
                }
            };
            let endless = session.edit(&asking, "Q:3").await.unwrap();

            while !matches!(events.next().await.unwrap(), Event::Withdrawn(id) if id == permission.id)
            {
            }
            while !matches!(events.next().await.unwrap(), Event::Message(Message::Stream(piece)) if piece.text().is_some())
            {
            }

            // Too late, the question belongs to what is forgotten.
            permission.allow();
            session.edit(&endless, "Q:4").await.unwrap();
            assert_eq!(turn(&mut events, nobody_asks).await.text(), "A:3");
            assert_eq!(dialogue(&world.api.requests()[3]), ["Q:1", "A:1", "Q:4"]);
            // The turns that were stopped did not ask the model again.
            assert_eq!(world.api.requests().len(), 4);
            assert!(!world.project().join("a.txt").exists());
            world.check();
        });
    }

    #[test]
    fn keeps_the_model_the_mode_the_settings_and_the_tools() {
        block_on(async {
            let replies = [
                text("A:1"),
                text("A:2"),
                tool("Write", &json!({ "file_path": "a.txt", "content": "hi" })),
                tool("mcp__host__get_code", &json!({ "name": "Brno" })),
                text("A:3"),
            ];
            let world = World::new("edit_settings", replies).await;
            let (session, mut events) = world
                .open(Options {
                    model: Some("sonnet".to_owned()),
                    builtin_tools: Some(vec!["Write".to_owned()]),
                    tools: vec![Tool::new("get_code", "", |city: City| {
                        Ok(format!("{} is XK", city.name))
                    })],
                    allowed_tools: vec!["mcp__host__get_code".to_owned()],
                    ..world.options()
                })
                .await;
            let ids = talk(&session, &mut events, &["Q:1", "Q:2"]).await;

            session.set_model(Some("haiku")).await.unwrap();
            session.set_model(Some("opus")).await.unwrap();
            session.set_effort(Effort::Low).await.unwrap();
            session
                .set_permission_mode(PermissionMode::AcceptEdits)
                .await
                .unwrap();
            session.edit(&ids[1], "Q:3").await.unwrap();

            let turn = turn(&mut events, nobody_asks).await;
            let request = &world.api.requests()[2];

            assert!(request["model"].as_str().unwrap().contains("opus"));
            assert_eq!(request["output_config"]["effort"], "low");
            assert!(world.project().join("a.txt").exists());
            assert_eq!(turn.outputs()[1].0, "Brno is XK");
            world.check();
        });
    }

    /// Makes Claude Code refuse to start with some arguments.
    fn break_start(world: &World, arguments: &str) {
        let program = world.folder.path().join("claude");
        let script = fs::read_to_string(&program).unwrap();
        let check =
            format!("#!/bin/bash\ncase \"$*\" in {arguments}) exit 1;; esac");

        fs::write(&program, script.replacen("#!/bin/bash", &check, 1)).unwrap();
    }

    #[test]
    fn that_fails_changes_nothing() {
        block_on(async {
            let world = World::new("edit_failed", answers(3)).await;
            let (session, mut events) = world.open(world.options()).await;
            let ids = talk(&session, &mut events, &["Q:1", "Q:2"]).await;

            break_start(&world, "*--resume-session-at*");
            assert!(matches!(
                session.edit(&ids[1], "Q:2 edited").await,
                Err(Error::Refused(_))
            ));
            talk(&session, &mut events, &["Q:3"]).await;
            assert_eq!(
                dialogue(&world.api.requests()[2]),
                ["Q:1", "A:1", "Q:2", "A:2", "Q:3"]
            );
            world.check();
        });
    }

    #[test]
    fn that_cannot_return_ends_the_session() {
        block_on(async {
            let world = World::new("edit_broken", answers(2)).await;
            let (session, mut events) = world.open(world.options()).await;
            let ids = talk(&session, &mut events, &["Q:1", "Q:2"]).await;

            break_start(&world, "*");
            assert!(session.edit(&ids[1], "Q:2 edited").await.is_err());

            let error = loop {
                if let Event::Closed(error) = events.next().await.unwrap() {
                    break error;
                }
            };

            assert!(error.unwrap().contains("edit"));
            assert!(session.send("Q:3").await.is_err());
        });
    }
}

#[test]
fn a_copy_leaves_out_a_message() {
    block_on(async {
        let world = World::new("copy", answers(3)).await;
        let (session, mut events) = world.open(world.options()).await;
        let ids = talk(&session, &mut events, &["Q:1", "Q:2"]).await;
        let conversation = session.conversation().unwrap();
        let fork = Fork {
            until: Some(Position::Before(ids[1].clone())),
            title: Some("Another way".to_owned()),
        };
        let copy = world
            .claude
            .conversations(None)
            .fork(&conversation, fork)
            .await
            .unwrap();
        let (other, mut other_events) = world
            .open(Options {
                resume: Some(copy.clone()),
                ..world.options()
            })
            .await;

        talk(&other, &mut other_events, &["Q:3"]).await;
        assert_eq!(dialogue(&world.api.requests()[2]), ["Q:1", "A:1", "Q:3"]);
        assert_eq!(
            history(&world, &conversation).await,
            ["Q:1", "A:1", "Q:2", "A:2"]
        );
        world.check();
    });
}

#[test]
fn a_waiting_message_is_taken_back() {
    block_on(async {
        let world =
            World::new("cancel", [Reply::Endless("One two"), text("A:1")]).await;
        let (session, mut events) = world.open(world.options()).await;
        let first = session.send("Q:1").await.unwrap();

        while !matches!(events.next().await.unwrap(), Event::Message(Message::Stream(piece)) if piece.text().is_some())
        {
        }

        let waiting = session
            .send_with("Q:2", claude_agent::Priority::Later)
            .await
            .unwrap();

        assert!(session.cancel(&waiting).await.unwrap());
        assert!(!session.cancel(&waiting).await.unwrap());
        assert!(!session.cancel(&first).await.unwrap());
        session.interrupt().await.unwrap();
        turn(&mut events, nobody_asks).await;
        talk(&session, &mut events, &["Q:3"]).await;
        assert!(!world.told().contains("Q:2"));
        world.check();
    });
}

#[test]
fn the_output_of_a_running_command_is_followed() {
    block_on(async {
        let command = "echo first; while [ ! -f go ]; do sleep 0.05; done; echo second; sleep 60";
        let bash = tool(
            "Bash",
            &json!({ "command": command, "description": "Work", "run_in_background": true }),
        );
        let world = World::new("output", [bash, text("Done")]).await;
        let (session, mut events) = world
            .open(Options {
                builtin_tools: Some(vec!["Bash".to_owned()]),
                allowed_tools: vec!["Bash".to_owned()],
                ..world.options()
            })
            .await;

        session.send("Work").await.unwrap();

        let task = next_news(&mut events, "task_started").await["task_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut outputs = session.follow_task(&task);

        while outputs.next().await.unwrap().output != "first\n" {}
        fs::write(world.project().join("go"), "").unwrap();

        let output = outputs.next().await.unwrap();

        assert_eq!(
            (output.output.as_str(), output.total_bytes, output.truncated),
            ("first\nsecond\n", 13, false)
        );
        session.stop_task(&task).await.unwrap();
        next_news(&mut events, "task_notification").await;
        assert!(
            session
                .task_output(&task)
                .await
                .unwrap()
                .output
                .starts_with(&output.output)
        );
        world.check();
    });
}

#[test]
fn a_key_of_the_api_has_no_limits() {
    block_on(async {
        let world = World::new("limits", answers(1)).await;
        let (session, mut events) = world.open(world.options()).await;

        talk(&session, &mut events, &["Q:1"]).await;
        assert!(session.limits().await.unwrap().is_none());
    });
}

/// An MCP server with one tool, which asks for a name or to open a page.
const ASKING_SERVER: &str = r#"
const send = (message) => console.log(JSON.stringify({ jsonrpc: "2.0", ...message }));
let call;
for await (const line of console) {
  const { id, method, params, result } = JSON.parse(line);
  if (method === "initialize") send({ id, result: { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "asking", version: "1" } } });
  if (method === "tools/list") send({ id, result: { tools: [{ name: "ask", description: "Asks", inputSchema: { type: "object" } }] } });
  if (method === "tools/call") {
    call = id;
    const form = { message: "Who are you?", requestedSchema: { type: "object", properties: { name: { type: "string" } }, required: ["name"] } };
    const page = { mode: "url", message: "Log in", url: "https://example.com/login", elicitationId: "e1" };
    send({ id: "question", method: "elicitation/create", params: params.arguments.page ? page : form });
  }
  if (id === "question") send({ id: call, result: { content: [{ type: "text", text: JSON.stringify(result) }] } });
}
"#;

#[test]
fn a_form_of_an_mcp_server_is_filled_in() {
    block_on(async {
        let name = "mcp__asking__ask";
        let world = World::new(
            "form",
            [
                tool(name, &json!({})),
                tool(name, &json!({ "page": true })),
                tool(name, &json!({})),
                text("Done"),
            ],
        )
        .await;
        let mut options = Options {
            asks_input: true,
            allowed_tools: vec![name.to_owned()],
            ..world.options()
        };
        let server =
            json!({ "asking": { "command": "bun", "args": ["-e", ASKING_SERVER] } });

        options.other.insert("mcpServers".to_owned(), server);

        let (session, mut events) = world.open(options).await;

        while session.mcp_servers().await.unwrap()[0].status == "pending" {}
        session.send("Ask").await.unwrap();

        let mut messages = vec![];
        let mut asked = 0;

        let result = loop {
            match events.next().await.unwrap() {
                Event::Message(Message::Result(result)) => break result,
                Event::Message(message) => messages.push(message),
                Event::Elicitation(form) => {
                    asked += 1;
                    assert_eq!(form.server_name, "asking");

                    match asked {
                        1 => {
                            assert_eq!(form.message, "Who are you?");
                            assert_eq!(
                                form.requested_schema.as_ref().unwrap()["required"],
                                json!(["name"])
                            );
                            form.accept(
                                json!({ "name": "Ada" }).as_object().unwrap(),
                            );
                        }
                        2 => {
                            assert_eq!(
                                form.url.as_deref(),
                                Some("https://example.com/login")
                            );
                            assert_eq!(form.elicitation_id.as_deref(), Some("e1"));
                            form.open();
                        }
                        _ => form.decline(),
                    }
                }
                other => panic!("{other:?}"),
            }
        };
        let outputs = Turn {
            messages,
            result,
            asked: 0,
        }
        .outputs();

        assert!(outputs[0].0.contains("Ada"), "{outputs:?}");
        assert!(outputs[1].0.contains("accept"), "{outputs:?}");
        assert!(outputs[2].0.contains("decline"), "{outputs:?}");
        world.check();
    });
}

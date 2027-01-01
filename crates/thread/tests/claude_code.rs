//! Threads with the real Claude Code, only the model is played by an API on this computer. So nothing
//! is paid for, and what `StandInClaude` does not know is tried: the files of conversations, their
//! names, the archive and the permissions. Claude Code has to be installed, nobody has to be logged in.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "../../claude_agent/tests/support/fake_api.rs"]
mod fake_api;
#[path = "support/home.rs"]
mod home;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, thread};

use ::thread::{
    Chat, ChatOption, Decision, Hold, Mode, Preset, ProfileId, Queued, Request,
    RequestKind, SendMode, SystemText, Thread, ThreadDetail, ThreadId, ThreadStatus,
};
use ::thread::{ClaudeSettings, Conversations as _};
use claude_agent::{Event, Message, Options};
use fake_api::{FakeApi, Reply, text};
use futures::StreamExt as _;
use futures::executor::block_on;
use home::Home;
use process::Environment;
use project::Store as _;
use record::Owner;
use serde_json::json;
use transcript::{ItemContent, ToolState};
use workflow::{Engine as _, LocalEngine, NewRun, State};
use workspace::{Store as _, WorkspaceId};

const LIMIT: Duration = Duration::from_secs(60);

/// Settings of the whole computer apply to every Claude Code, their hooks and modes would change what
/// the test sees.
const WITHOUT_MANAGED_SETTINGS: &str = "(version 1)(allow default)(deny file-read* (subpath \"/Library/Application Support/ClaudeCode\"))";

/// Claude Code with a home folder, a key and an API of the test.
fn program(root: &Path, api: &FakeApi) -> PathBuf {
    let found = env::split_paths(&env::var_os("PATH").unwrap())
        .chain([env::home_dir().unwrap().join(".local/bin")])
        .map(|folder| folder.join("claude"))
        .find(|it| it.is_file())
        .expect("Claude Code has to be installed");
    let home = root.join("home");
    fs::create_dir_all(&home).unwrap();
    let quote = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    let mut lines = vec!["#!/bin/bash".to_string()];
    // Those of this process, the SDK adds others under the same names. Two of them have the same value
    // in a session of Claude Code, so they would be lost.
    let own = env::vars().filter(|(name, _)| {
        (name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE"))
            && name != "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING"
            && name != "CLAUDE_CODE_SDK_READS_SESSION_STATE"
    });
    lines.extend(own.map(|(name, value)| {
        format!("[ \"${name}\" = {} ] && unset {name}", quote(&value))
    }));
    for (name, value) in [
        ("ANTHROPIC_API_KEY", "fake"),
        ("ANTHROPIC_BASE_URL", &api.url),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
        ("CLAUDE_CONFIG_DIR", root.join("claude").to_str().unwrap()),
        ("HOME", home.to_str().unwrap()),
    ] {
        lines.push(format!("export {name}={}", quote(value)));
    }
    lines.push(format!(
        "exec sandbox-exec -p {} {} \"$@\"\n",
        quote(WITHOUT_MANAGED_SETTINGS),
        quote(found.to_str().unwrap())
    ));
    let program = root.join("claude-of-the-test");
    fs::write(&program, lines.join("\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    program
}

struct Test {
    home: Home,
    workspace: WorkspaceId,
}

fn open(root: &Path, api: &FakeApi) -> Test {
    open_with(root, api, None)
}

fn open_with(root: &Path, api: &FakeApi, pages: Option<page::Folders>) -> Test {
    let settings = ClaudeSettings {
        program: Some(program(root, api)),
        env: vec![("CLAUDE_CONFIG_DIR".into(), root.join("claude").into())],
        ..ClaudeSettings::default()
    };
    let path = root.join("aigent.db");
    let home = Home::open(&path, Environment::inherited(), settings, pages);
    let known = home.workspaces.list().unwrap().pop();
    let workspace =
        known.unwrap_or_else(|| home.workspaces.add(&root.join("app")).unwrap());
    Test {
        home,
        workspace: workspace.id,
    }
}

impl Test {
    fn threads(&self) -> Vec<Thread> {
        let profile = ProfileId::new("main");
        self.home
            .talks
            .threads(&self.workspace, &profile)
            .unwrap()
            .items
    }

    fn detail(&self, id: &ThreadId) -> ThreadDetail {
        self.home.talks.read(id).unwrap()
    }

    fn send(&self, id: &ThreadId, text: &str, mode: SendMode) {
        self.home.talks.send(id, text, mode).unwrap();
    }

    fn queue(&self, id: &ThreadId) -> Vec<String> {
        let queue = self.detail(id).chat.unwrap().queue;
        queue.messages.into_iter().map(|it| it.text).collect()
    }

    fn wait(&self, id: &ThreadId, status: ThreadStatus) -> ThreadDetail {
        self.wait_for(id, |it| it.thread.status == status)
    }

    fn wait_for(
        &self,
        id: &ThreadId,
        is_it: impl Fn(&ThreadDetail) -> bool,
    ) -> ThreadDetail {
        let started = Instant::now();
        loop {
            let detail = self.detail(id);
            if is_it(&detail) {
                return detail;
            }
            assert!(started.elapsed() < LIMIT, "{detail:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn answers(detail: &ThreadDetail) -> Vec<String> {
    let items = detail.items.iter();
    let answers = items.filter_map(|item| match &item.content {
        ItemContent::Assistant(text) => Some(text.clone()),
        _ => None,
    });
    answers.collect()
}

fn write(file: &Path, call: &str) -> Reply {
    let input = json!({ "file_path": file, "content": "42" });
    Reply::Blocks(vec![
        json!({ "type": "tool_use", "id": call, "name": "Write", "input": input }),
    ])
}

#[test]
fn a_file_is_written_only_after_yes_and_the_thread_goes_on_after_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    fs::create_dir(root.join("app")).unwrap();
    // The settings of the person say not to ask, the application asks all the same.
    fs::create_dir(root.join("claude")).unwrap();
    let settings = json!({ "permissions": { "defaultMode": "acceptEdits" } });
    fs::write(root.join("claude/settings.json"), settings.to_string()).unwrap();
    let file = root.join("app/total.txt");
    let api = FakeApi::start([write(&file, "toolu_1"), text("I did not write it")]);

    let test = open(&root, &api);
    let id = test
        .home
        .talks
        .add(&test.workspace, &ProfileId::new("main"), None)
        .unwrap()
        .id;
    test.home.talks.watch(Some(&id));
    test.home.talks.start(&id).unwrap();
    test.send(&id, "Write the total", SendMode::AfterTurn);
    let asked = test.wait(&id, ThreadStatus::Waiting);
    let request = asked.chat.unwrap().requests.remove(0);
    let RequestKind::Permission(permission) = &request.kind else {
        panic!("{request:?}")
    };
    assert_eq!(permission.tool, "Write");
    assert!(permission.input.contains("total.txt"), "{request:?}");
    assert_eq!(permission.warnings, [] as [String; 0]);
    test.home
        .talks
        .answer(&id, &request.id, &Decision::Deny(String::new()))
        .unwrap();
    let detail = test.wait(&id, ThreadStatus::Idle);
    assert!(!file.exists());
    assert_eq!(answers(&detail), ["I did not write it"]);

    api.plan(write(&file, "toolu_2"));
    api.plan(text("It is written"));
    test.send(&id, "Do write it", SendMode::AfterTurn);
    let asked = test.wait(&id, ThreadStatus::Waiting);
    let request = asked.chat.unwrap().requests.remove(0);
    test.home
        .talks
        .answer(&id, &request.id, &Decision::Allow)
        .unwrap();
    let live = test.wait(&id, ThreadStatus::Idle);
    assert_eq!(fs::read_to_string(&file).unwrap(), "42");
    let tools = live.items.iter().filter_map(|item| match &item.content {
        ItemContent::Tool(tool) => Some(tool.state),
        _ => None,
    });
    let expected = [ToolState::Failed, ToolState::Done];
    assert_eq!(tools.collect::<Vec<_>>(), expected);
    test.home.talks.retitle(&id, "The total").unwrap();
    drop(test);

    // Another start reads the same items from the disk, by the same ids.
    let test = open(&root, &api);
    let threads = test.threads();
    assert_eq!(threads.len(), 1);
    assert_eq!(
        (&threads[0].id, threads[0].title.as_str()),
        (&id, "The total")
    );
    assert_eq!(threads[0].cwd, root.join("app"));
    let stored = test.detail(&id);
    let ids = |detail: &ThreadDetail| {
        let items = detail.items.iter();
        items.map(|it| it.id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&stored), ids(&live));

    // Claude remembers, and a message takes the thread back from the archive.
    test.home.talks.put_away(&id, true).unwrap();
    assert!(test.threads()[0].archived);
    api.plan(text("You wanted the total"));
    test.send(&id, "What did I want?", SendMode::AfterTurn);
    let detail = test.wait(&id, ThreadStatus::Idle);
    assert_eq!(answers(&detail).last().unwrap(), "You wanted the total");
    let told = api.requests().last().unwrap()["messages"].to_string();
    assert!(told.contains("Do write it"), "{told}");
    assert!(!test.threads()[0].archived);

    // What the API refuses is a failure of the turn, and the thread goes on after it.
    test.send(&id, "And now?", SendMode::AfterTurn);
    let detail = test.wait(&id, ThreadStatus::Failed);
    let has_reason = detail.items.iter().any(|item| {
        matches!(&item.content, ItemContent::Error(content) if content.contains("Refused by the test"))
    });
    assert!(has_reason, "{:?}", detail.items);
    // An answer without an end is stopped.
    api.plan(Reply::Endless("Let me think"));
    test.send(&id, "Go on", SendMode::AfterTurn);
    let started = Instant::now();
    while answers(&test.detail(&id)).last().unwrap() != "Let me think" {
        assert!(started.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(10));
    }
    test.home.talks.stop(&id).unwrap();
    let detail = test.wait(&id, ThreadStatus::Idle);
    assert_eq!(
        detail.items.iter().rev().nth(1).unwrap().content,
        ItemContent::Stopped
    );
}

/// One line for each item.
fn lines(detail: &ThreadDetail) -> Vec<String> {
    let line = |content: &ItemContent| match content {
        ItemContent::User(text) => format!("user: {text}"),
        ItemContent::Assistant(text) => format!("claude: {text}"),
        ItemContent::TurnEnd(end) => format!("{:?}", end.outcome),
        other => format!("{other:?}"),
    };
    detail.items.iter().map(|it| line(&it.content)).collect()
}

/// A new thread that Claude is ready for.
fn begin(test: &Test) -> ThreadId {
    let id = test
        .home
        .talks
        .add(&test.workspace, &ProfileId::new("main"), None)
        .unwrap()
        .id;
    test.home.talks.watch(Some(&id));
    test.home.talks.start(&id).unwrap();
    id
}

fn folder() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    fs::create_dir(root.join("app")).unwrap();
    (folder, root)
}

fn asked(detail: ThreadDetail) -> Request {
    detail.chat.unwrap().requests.remove(0)
}

fn call(id: &str, name: &str, input: &serde_json::Value) -> Reply {
    Reply::Blocks(vec![
        json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
    ])
}

#[test]
fn a_plan_is_approved_and_the_choices_hold() {
    let (_folder, root) = folder();
    let api = FakeApi::start([text("Let me think")]);
    let test = open(&root, &api);
    let id = begin(&test);
    let chat = |test: &Test| test.detail(&id).chat.unwrap();
    let models = chat(&test).models;
    let sonnet = models.iter().find(|it| it.value == "sonnet").unwrap();
    assert!(sonnet.efforts.iter().any(|it| it == "low"), "{sonnet:?}");
    let choose = |option: ChatOption| {
        test.home.talks.choose(&id, &option).unwrap();
    };
    choose(ChatOption::Mode(Mode::Plan));
    choose(ChatOption::Model(Some("sonnet".into())));
    choose(ChatOption::Effort(Some("low".into())));
    test.send(&id, "Plan it", SendMode::AfterTurn);
    test.wait(&id, ThreadStatus::Idle);
    let request = api.requests()[0].clone();
    assert!(request["model"].as_str().unwrap().contains("sonnet"));
    assert_eq!(request["output_config"]["effort"], "low");

    // Claude Code says where the plan is to be written, and shows that file.
    let told = request.to_string();
    let folder = root.join("claude/plans");
    let folder = folder.to_str().unwrap();
    let plan = &told[told.find(folder).unwrap()..];
    let plan = &plan[..plan.find(".md").unwrap() + 3];
    let content = json!({ "file_path": plan, "content": "1. **Do** it" });
    api.plan(call("t1", "Write", &content));
    api.plan(call("t2", "ExitPlanMode", &json!({})));
    api.plan(text("I do it"));
    test.send(&id, "Go on", SendMode::AfterTurn);
    let request = asked(test.wait(&id, ThreadStatus::Waiting));
    assert_eq!(request.kind, RequestKind::Plan("1. **Do** it".into()));
    assert_eq!(chat(&test).options.mode, Mode::Plan);
    test.home
        .talks
        .answer(&id, &request.id, &Decision::Allow)
        .unwrap();
    test.wait(&id, ThreadStatus::Idle);
    // It has ended the mode by itself, and tells how full its context is.
    let started = Instant::now();
    while chat(&test).context.is_none_or(|it| it.parts.is_empty()) {
        assert!(started.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(10));
    }
    let known = chat(&test);
    assert_eq!(known.options.mode, Mode::Ask);
    let usage = known.context.unwrap();
    assert!(usage.used > 0 && usage.max > Some(usage.used), "{usage:?}");
    drop(test);

    let test = open(&root, &api);
    test.threads();
    let options = chat(&test).options;
    assert_eq!(options.model.as_deref(), Some("sonnet"));
    assert_eq!(options.effort.as_deref(), Some("low"));
    api.plan(text("Yes"));
    test.send(&id, "Still?", SendMode::AfterTurn);
    test.wait(&id, ThreadStatus::Idle);
    let request = api.requests().last().unwrap().clone();
    assert!(request["model"].as_str().unwrap().contains("sonnet"));
    assert_eq!(request["output_config"]["effort"], "low");
}

#[test]
fn the_text_of_a_preset_is_in_the_system_prompt_also_after_a_restart() {
    let (_folder, root) = folder();
    let api = FakeApi::start([text("Yes")]);
    let test = open(&root, &api);
    let preset = Preset {
        name: "Daily".into(),
        model: None,
        effort: None,
        mode: Some("plan".into()),
        system: Some(SystemText::new("Answer as a lighthouse keeper.")),
    };
    let profile = ProfileId::new("main");
    let talks = &test.home.talks;
    let id = talks
        .add(&test.workspace, &profile, Some(&preset))
        .unwrap()
        .id;
    talks.watch(Some(&id));
    talks.start(&id).unwrap();
    let models = test.detail(&id).chat.unwrap().models;
    let sonnet = models.iter().find(|it| it.value == "sonnet").unwrap();
    let whole = sonnet.resolved.clone().unwrap();
    // The whole name, Claude Code has the model under a short one.
    let by_name = Preset {
        model: Some(whole),
        ..preset
    };
    talks.apply(&id, &by_name).unwrap();
    let options = test.detail(&id).chat.unwrap().options;
    assert_eq!(options.model.as_deref(), Some("sonnet"));
    let has_text = |api: &FakeApi| {
        let request = api.requests().last().unwrap().clone();
        assert!(request["model"].as_str().unwrap().contains("sonnet"));
        let system = request["system"].to_string();
        assert!(system.contains("Claude Code"), "its own prompt stays");
        system.contains("Answer as a lighthouse keeper.")
    };
    test.send(&id, "Who are you?", SendMode::AfterTurn);
    test.wait(&id, ThreadStatus::Idle);
    assert!(has_text(&api));
    drop(test);

    let test = open(&root, &api);
    test.threads();
    api.plan(text("Still"));
    test.send(&id, "And now?", SendMode::AfterTurn);
    test.wait(&id, ThreadStatus::Idle);
    assert!(has_text(&api));
}

#[test]
fn commands_of_claude_code_stay_in_one_thread() {
    let (_folder, root) = folder();
    let api = FakeApi::start([text("One"), text("A summary")]);
    let test = open(&root, &api);
    let id = begin(&test);
    for message in ["First", "/compact", "/context", "Second"] {
        if message == "Second" {
            api.plan(text("Two"));
        }
        test.send(&id, message, SendMode::AfterTurn);
        test.wait(&id, ThreadStatus::Idle);
    }
    let lines = lines(&test.detail(&id));
    assert_eq!(
        lines[..5],
        [
            "user: First",
            "claude: One",
            "Done",
            "user: /compact",
            "claude: Compacted"
        ]
    );
    assert_eq!(lines[6], "user: /context");
    assert!(lines[7].contains("Context Usage"), "{lines:#?}");
    assert_eq!(lines[8..], ["Done", "user: Second", "claude: Two", "Done"]);
    let refused = test
        .home
        .talks
        .send(&id, "/clear", SendMode::AfterTurn)
        .unwrap_err();
    assert!(refused.to_string().contains("new thread"));
    drop(test);
    let threads = open(&root, &api).threads();
    assert_eq!(threads.len(), 1, "{threads:#?}");
}

#[test]
fn an_agent_of_a_workflow_stays_in_its_folder() {
    let (_folder, root) = folder();
    let schema = json!({ "type": "object", "properties": { "title": { "type": "string" } },
        "required": ["title"] });
    let schemas = root.join("schema");
    fs::create_dir(&schemas).unwrap();
    fs::write(schemas.join("ticket.json"), schema.to_string()).unwrap();
    let (inside, outside) = (root.join("app/in.txt"), root.join("out.txt"));
    fs::write(&inside, "known").unwrap();
    fs::write(&outside, "walrus").unwrap();
    // The project would let it do all.
    fs::create_dir(root.join("app/.claude")).unwrap();
    let settings = json!({ "permissions": { "defaultMode": "acceptEdits",
        "allow": ["Read", "Edit", "Write", "Bash"] } });
    let file = root.join("app/.claude/settings.json");
    fs::write(file, settings.to_string()).unwrap();

    let (new, stray) = (root.join("app/new.txt"), root.join("stray.txt"));
    let write = |id: &str, path: &Path| {
        call(id, "Write", &json!({ "file_path": path, "content": "42" }))
    };
    let api = FakeApi::start([
        call("t1", "Read", &json!({ "file_path": inside })),
        call("t2", "Read", &json!({ "file_path": outside })),
        write("t3", &new),
        write("t4", &stray),
        call("t5", "StructuredOutput", &json!({ "title": "Done" })),
        text("Done"),
    ]);
    let test = open(&root, &api);
    let home = &test.home;
    let claude = home.talks.claude();
    let engine = LocalEngine::open(workflow::Setup {
        database: home.database.clone(),
        records: home.records.clone(),
        worktrees: home.worktrees.clone(),
        folders: workflow::Folders {
            schemas,
            pages: root.join("pages"),
            runs: root.join("runs"),
        },
        claude: Arc::new(move || claude().map_err(|error| error.to_string())),
        variables: Box::new(|_| None),
    });
    let engine = engine.unwrap();
    let definition = json!({ "name": "Test", "steps": [{
        "id": "a", "brick": "agent", "output": "ticket",
        "settings": { "instructions": "Look around", "model": "haiku", "folder": true,
            "tools": ["Read", "Write"] }
    }] });
    let owner = Owner {
        workspace: test.workspace.clone(),
        project: None,
    };
    let workflow = engine.save(&owner, None, &definition).unwrap();
    let main = home.workspaces.find(&test.workspace).unwrap().cwd;
    let project = home.projects.add(&main, "Returns", "").unwrap().id;
    let run = engine
        .start(&NewRun {
            workflow,
            project,
            worktree: None,
            input: None,
            max_cost_usd: 1.0,
        })
        .unwrap();
    let started = Instant::now();
    let ended = loop {
        let found = engine.run(&run).unwrap();
        if found.state != State::Running {
            break found;
        }
        assert!(started.elapsed() < LIMIT, "{found:?}");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(ended.state, State::Done, "{ended:?}");
    let agent = &ended.steps[0].calls[0];
    let refused: Vec<_> = agent.tools.iter().take(4).map(|it| it.is_error).collect();
    assert_eq!(refused, [false, true, false, true], "{:?}", agent.tools);
    assert!(new.is_file() && !stray.exists());
    assert!(
        agent.tokens.input > 0 && ended.cost_usd() > 0.0,
        "{agent:?}"
    );
    let requests = api.requests();
    assert!(!json!(requests).to_string().contains("walrus"));
    // It has no other tools. Claude Code adds one that only holds a place and does nothing.
    let tools = requests[0]["tools"].as_array().unwrap();
    let mut names: Vec<_> =
        tools.iter().filter_map(|it| it["name"].as_str()).collect();
    names.retain(|it| *it != "DeferredToolPlaceholder");
    names.sort_unstable();
    assert_eq!(names, ["Read", "StructuredOutput", "Write"]);
}

/// The three tools of pages get through without a question, and nothing else does.
#[test]
fn claude_reads_a_page_without_asking_and_still_asks_before_a_file() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    fs::create_dir(root.join("app")).unwrap();
    let folders = page::Folders {
        pages: root.join("pages"),
        of_projects: "projects".into(),
        schemas: root.join("schema"),
    };
    fs::create_dir(&folders.pages).unwrap();
    fs::create_dir(&folders.schemas).unwrap();
    fs::write(folders.pages.join("rules.mdx"), "Totals are in cents.").unwrap();
    let file = root.join("app/total.txt");
    let read = json!({ "page": "rules.mdx" });
    let api = FakeApi::start([
        fake_api::tool("mcp__host__read_page", &read),
        write(&file, "toolu_1"),
        text("Done"),
    ]);
    let test = open_with(&root, &api, Some(folders));
    let id = test
        .home
        .talks
        .add(&test.workspace, &ProfileId::new("main"), None)
        .unwrap()
        .id;
    test.home.talks.watch(Some(&id));
    test.send(&id, "Write the total", SendMode::AfterTurn);
    // The first question is that before the file, so the page was read without one.
    let asked = test.wait(&id, ThreadStatus::Waiting);
    let request = asked.chat.unwrap().requests.remove(0);
    let RequestKind::Permission(permission) = &request.kind else {
        panic!("{request:?}")
    };
    assert_eq!(permission.tool, "Write");
    let told = api.requests().last().unwrap()["messages"].to_string();
    assert!(told.contains("Totals are in cents."), "{told}");
    test.home
        .talks
        .answer(&id, &request.id, &Decision::Deny(String::new()))
        .unwrap();
    test.wait(&id, ThreadStatus::Idle);
    assert!(!file.exists());
}

/// Runs until there is the file `go`.
fn waiting_command(id: &str, is_apart: bool) -> Reply {
    let command = "while [ ! -f go ]; do sleep 0.05; done";
    let input = json!({ "command": command, "description": "Wait", "run_in_background": is_apart });
    call(id, "Bash", &input)
}

/// Sends the message and lets Claude run its command.
fn run_command(test: &Test, id: &ThreadId, message: &str) {
    test.send(id, message, SendMode::AfterTurn);
    let request = asked(test.wait(id, ThreadStatus::Waiting));
    let answer = test.home.talks.answer(id, &request.id, &Decision::Allow);
    answer.unwrap();
}

/// What was said, without the tools.
fn talk(detail: &ThreadDetail) -> Vec<String> {
    let mut lines = lines(detail);
    lines.retain(|it| !it.starts_with("Tool"));
    lines
}

#[test]
fn a_message_goes_into_the_turn_and_stays_there_after_a_restart() {
    let (_folder, root) = folder();
    let api = FakeApi::start([waiting_command("t1", false), text("Both are done")]);
    let test = open(&root, &api);
    let id = begin(&test);
    run_command(&test, &id, "First");
    test.send(&id, "And this", SendMode::Now);
    let is_given = |it: &Chat| it.queue.messages.iter().all(Queued::is_given);
    test.wait_for(&id, |it| is_given(it.chat.as_ref().unwrap()));
    assert_eq!(talk(&test.detail(&id)), ["user: First"]);
    assert_eq!(test.queue(&id), ["And this"]);

    fs::write(root.join("app/go"), "").unwrap();
    let live = test.wait(&id, ThreadStatus::Idle);
    let expected = [
        "user: First",
        "user: And this",
        "claude: Both are done",
        "Done",
    ];
    assert_eq!(talk(&live), expected);
    assert_eq!(test.queue(&id), [] as [&str; 0]);
    let requests = api.requests();
    assert_eq!(requests.len(), 2, "there is one turn");
    assert!(requests[1]["messages"].to_string().contains("And this"));
    drop(test);

    let test = open(&root, &api);
    test.threads();
    let ids = |detail: &ThreadDetail| {
        let items = detail.items.iter();
        items.map(|it| it.id.clone()).collect::<Vec<_>>()
    };
    let stored = test.detail(&id);
    assert_eq!(talk(&stored), expected);
    assert_eq!(ids(&stored), ids(&live));
}

#[test]
fn a_stop_gives_back_what_claude_has_not_read() {
    let (_folder, root) = folder();
    let api = FakeApi::start([waiting_command("t1", false)]);
    let test = open(&root, &api);
    let id = begin(&test);
    run_command(&test, &id, "First");
    test.send(&id, "And this", SendMode::Now);
    test.wait_for(&id, |it| {
        let queue = &it.chat.as_ref().unwrap().queue;
        queue.messages.iter().all(Queued::is_given)
    });
    test.home.talks.stop(&id).unwrap();
    test.wait(&id, ThreadStatus::Idle);
    let queue = test.detail(&id).chat.unwrap().queue;
    assert_eq!(queue.held, Some("Claude was stopped"));
    assert!(!queue.messages[0].is_given());

    // It goes on after the next one, which is alone.
    api.plan(text("Two"));
    api.plan(text("Three"));
    test.send(&id, "Second", SendMode::AfterTurn);
    test.wait_for(&id, |it| answers(it).len() == 2);
    let detail = test.wait(&id, ThreadStatus::Idle);
    let expected = [
        "user: Second",
        "claude: Two",
        "Done",
        "user: And this",
        "claude: Three",
        "Done",
    ];
    let said = talk(&detail);
    assert_eq!(said[said.len() - 6..], expected);
    let second = api.requests()[1]["messages"].to_string();
    assert!(!second.contains("And this"), "{second}");
}

#[test]
fn a_message_can_be_taken_back_from_claude_code() {
    let (_folder, root) = folder();
    let api = FakeApi::start([waiting_command("t1", false), text("Done")]);
    let test = open(&root, &api);
    let id = begin(&test);
    test.send(&id, "First", SendMode::AfterTurn);
    let request = asked(test.wait(&id, ThreadStatus::Waiting));
    test.send(&id, "Not this", SendMode::Now);
    let message = test.detail(&id).chat.unwrap().queue.messages.remove(0);
    assert!(!message.is_given(), "it waits for the answer of the user");
    let talks = &test.home.talks;
    talks.answer(&id, &request.id, &Decision::Allow).unwrap();
    // Claude has it from then on, though its command says nothing for long.
    let message = test.detail(&id).chat.unwrap().queue.messages.remove(0);
    assert!(message.is_given());
    let taken = test.home.talks.take_queued(&id, message.id).unwrap();
    assert_eq!(taken, "Not this");
    fs::write(root.join("app/go"), "").unwrap();
    let detail = test.wait(&id, ThreadStatus::Idle);
    assert_eq!(talk(&detail), ["user: First", "claude: Done", "Done"]);
    assert!(!json!(api.requests()).to_string().contains("Not this"));
}

#[test]
fn the_queue_waits_for_a_command_in_the_background_and_for_what_claude_says_of_it() {
    let (_folder, root) = folder();
    let replies = ["It runs", "Sent", "It has ended", "Queued"].map(text);
    let api =
        FakeApi::start([waiting_command("t1", true)].into_iter().chain(replies));
    let test = open(&root, &api);
    let id = begin(&test);
    run_command(&test, &id, "First");
    test.send(&id, "Last", SendMode::WhenDone);
    test.send(&id, "Second", SendMode::AfterTurn);
    test.wait_for(&id, |it| answers(it).len() == 2);
    let chat = test.wait(&id, ThreadStatus::Idle).chat.unwrap();
    let hold = chat.queue.waits_for(&chat.queue.messages[0], &chat.moment);
    assert_eq!(hold, Some(Hold::Background(1)));

    fs::write(root.join("app/go"), "").unwrap();
    test.wait_for(&id, |it| answers(it).len() == 4);
    let detail = test.wait(&id, ThreadStatus::Idle);
    let expected = [
        "user: First",
        "claude: It runs",
        "Done",
        "user: Second",
        "claude: Sent",
        "Done",
        "claude: It has ended",
        "Done",
        "user: Last",
        "claude: Queued",
        "Done",
    ];
    assert_eq!(talk(&detail), expected);
}

/// The queue would wait for two seconds after each turn without it.
#[test]
fn claude_code_says_that_it_has_done_all() {
    let (_folder, root) = folder();
    let api = FakeApi::start([text("One"), text("Two")]);
    let test = open(&root, &api);
    let claude = (test.home.talks.claude())().unwrap();
    let states = |variables: serde_json::Value| {
        let options = Options {
            cwd: Some(root.join("app")),
            other: [("env".to_string(), variables)].into_iter().collect(),
            ..Options::default()
        };
        let (session, mut events, _) = block_on(claude.open(options)).unwrap();
        block_on(session.send("First")).unwrap();
        let mut states = Vec::new();
        let mut is_over = false;
        while !is_over {
            match block_on(events.next()).unwrap() {
                Event::Message(Message::System(news))
                    if news.subtype == "session_state_changed" =>
                {
                    states.push(news.other["state"].clone());
                    is_over = news.other["state"] == "idle";
                }
                // Without the states it is the last one.
                Event::Message(Message::Other(news)) => {
                    is_over = states.is_empty() && news["state"] == "completed";
                }
                Event::Closed(error) => panic!("closed: {error:?}"),
                _ => {}
            }
        }
        states
    };
    let asked = json!({ "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS": "1" });
    assert_eq!(states(asked), ["running", "idle"]);
    assert_eq!(
        states(json!({})),
        [] as [&str; 0],
        "the variable is not needed"
    );
}

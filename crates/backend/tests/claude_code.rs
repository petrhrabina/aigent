//! Threads with the real Claude Code, only the model is played by an API on this computer. So nothing
//! is paid for, and what `StandInClaude` does not know is tried: the files of conversations, their
//! names, the archive and the permissions. Claude Code has to be installed, nobody has to be logged in.

#[path = "../../../sidecar/crate/tests/support/fake_api.rs"]
#[expect(dead_code, reason = "the tests of `claude-agent` use the rest")]
mod fake_api;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use backend::{ClaudeSettings, LocalBackend};
use domain::{
    Backend, ItemContent, NewThread, ProfileId, Thread, ThreadDetail, ThreadId,
    ThreadStatus, ToolState, WorkspaceId,
};
use fake_api::{FakeApi, Reply, text};
use serde_json::json;
use store::Store;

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
    // Those of this process, the SDK adds others under the same names.
    let own = env::vars().filter(|(name, _)| {
        name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE")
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
    backend: LocalBackend,
    workspace: WorkspaceId,
}

fn open(root: &Path, api: &FakeApi) -> Test {
    let backend = LocalBackend::new(Store::open(&root.join("aigent.db")).unwrap());
    let backend = backend
        .with_claude(ClaudeSettings {
            program: Some(program(root, api)),
            env: vec![("CLAUDE_CONFIG_DIR".into(), root.join("claude").into())],
            ..ClaudeSettings::default()
        })
        .unwrap();
    let known = backend.workspaces().unwrap().items.pop();
    let workspace =
        known.unwrap_or_else(|| backend.add_workspace(&root.join("app")).unwrap());
    Test {
        backend,
        workspace: workspace.id,
    }
}

impl Test {
    fn threads(&self) -> Vec<Thread> {
        let profile = ProfileId::new("main");
        self.backend
            .threads(&self.workspace, &profile)
            .unwrap()
            .items
    }

    fn detail(&self, id: &ThreadId) -> ThreadDetail {
        self.backend.thread(id).unwrap()
    }

    fn wait(&self, id: &ThreadId, status: ThreadStatus) -> ThreadDetail {
        let started = Instant::now();
        loop {
            let detail = self.detail(id);
            if detail.thread.status == status {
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
    let new = NewThread {
        workspace: test.workspace.clone(),
        profile: ProfileId::new("main"),
    };
    let id = test.backend.create_thread(&new).unwrap().id;
    test.backend.watch_thread(Some(&id));
    test.backend.start_thread(&id).unwrap();
    test.backend.send_message(&id, "Write the total").unwrap();
    let asked = test.wait(&id, ThreadStatus::Waiting);
    let request = asked.chat.unwrap().request.unwrap();
    assert_eq!(request.tool, "Write");
    assert!(request.input.contains("total.txt"), "{request:?}");
    test.backend
        .answer_permission(&id, &request.id, false)
        .unwrap();
    let detail = test.wait(&id, ThreadStatus::Idle);
    assert!(!file.exists());
    assert_eq!(answers(&detail), ["I did not write it"]);

    api.plan(write(&file, "toolu_2"));
    api.plan(text("It is written"));
    test.backend.send_message(&id, "Do write it").unwrap();
    let asked = test.wait(&id, ThreadStatus::Waiting);
    let request = asked.chat.unwrap().request.unwrap();
    test.backend
        .answer_permission(&id, &request.id, true)
        .unwrap();
    let live = test.wait(&id, ThreadStatus::Idle);
    assert_eq!(fs::read_to_string(&file).unwrap(), "42");
    let tools = live.items.iter().filter_map(|item| match &item.content {
        ItemContent::Tool(tool) => Some(tool.state),
        _ => None,
    });
    let expected = [ToolState::Failed, ToolState::Done];
    assert_eq!(tools.collect::<Vec<_>>(), expected);
    test.backend.rename_thread(&id, "The total").unwrap();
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
    test.backend.set_thread_archived(&id, true).unwrap();
    assert!(test.threads()[0].archived);
    api.plan(text("You wanted the total"));
    test.backend.send_message(&id, "What did I want?").unwrap();
    let detail = test.wait(&id, ThreadStatus::Idle);
    assert_eq!(answers(&detail).last().unwrap(), "You wanted the total");
    let told = api.requests().last().unwrap()["messages"].to_string();
    assert!(told.contains("Do write it"), "{told}");
    assert!(!test.threads()[0].archived);

    // What the API refuses is a failure of the turn, and the thread goes on after it.
    test.backend.send_message(&id, "And now?").unwrap();
    let detail = test.wait(&id, ThreadStatus::Failed);
    let has_reason = detail.items.iter().any(|item| {
        matches!(&item.content, ItemContent::Error(text) if text.contains("Refused by the test"))
    });
    assert!(has_reason, "{:?}", detail.items);
    // An answer without an end is stopped.
    api.plan(Reply::Endless("Let me think"));
    test.backend.send_message(&id, "Go on").unwrap();
    let started = Instant::now();
    while answers(&test.detail(&id)).last().unwrap() != "Let me think" {
        assert!(started.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(10));
    }
    test.backend.stop_thread(&id).unwrap();
    let detail = test.wait(&id, ThreadStatus::Idle);
    assert_eq!(
        detail.items.iter().rev().nth(1).unwrap().content,
        ItemContent::Stopped
    );
}

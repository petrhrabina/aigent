//! How long the threads take: a list of hundreds of conversations and a conversation of tens of
//! megabytes, all made up. Claude Code does not start.
//!
//! `cargo run --profile fastdev -p thread --example thread_speed`

#![expect(
    clippy::unwrap_used,
    reason = "a tool of a developer, a panic says where it failed"
)]

#[path = "../tests/support/conversations.rs"]
mod conversations;
#[path = "../tests/support/home.rs"]
mod home;

use std::time::{Duration, Instant};

use conversations::{Said, Stored, uuid};
use home::Home;
use process::Environment;
use serde_json::json;
use thread::{ClaudeSettings, Conversations as _, ProfileId, ThreadId};
use workspace::Store as _;

const CONVERSATIONS: usize = 500;

fn timed<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let result = work();
    println!("{what}: {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
    result
}

/// So many turns, each with a tool whose output has this many bytes.
fn turns(count: usize, output: &str) -> Vec<Said<'_>> {
    let turn = || {
        [
            Said::User("Do the next thing"),
            Said::Tool("Bash", json!({ "command": "ls" }), output),
            Said::Claude(
                "It is done, these are the words of an answer.\n\nAll of them.",
            ),
        ]
    };
    (0..count).flat_map(|_| turn()).collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = tempfile::tempdir()?;
    let root = folder.path().canonicalize()?;
    let cwd = root.join("app");
    fs::create_dir(&cwd)?;
    git2::Repository::init(&cwd)?;
    let stored = Stored::new(root.join("claude"));
    let output = "a line of an output, it could be a longer one\n".repeat(20);
    let usual = turns(60, &output);
    for number in 0..CONVERSATIONS {
        let age = Duration::from_secs(60 * number as u64);
        stored.store(&cwd, &uuid(number), &usual, age);
    }
    let sizes = [(1_000, 30_000), (3_000, 10_000), (100, 300)];
    let big = sizes.map(|(count, bytes)| {
        let id = uuid(1_000_000 + count);
        let output = "a line\n".repeat(bytes / 7);
        let mut said = turns(count, &output);
        let task = json!({ "subagent_type": "Explore", "prompt": "Look" });
        said.push(Said::Tool("Agent", task, "It is there"));
        stored.store(&cwd, &id, &said, Duration::ZERO);
        let inside = [Said::User("Look"), Said::Claude("I look")];
        stored.store_subagent(&cwd, &id, "a1", &inside);
        ThreadId::new(id)
    });

    let settings = ClaudeSettings {
        program: Some("/usr/bin/true".into()),
        env: vec![("CLAUDE_CONFIG_DIR".into(), stored.folder().into())],
        ..ClaudeSettings::default()
    };
    let path = root.join("aigent.db");
    let home = Home::open(&path, Environment::inherited(), settings, None);
    let workspace = home.workspaces.add(&cwd)?.id;
    let profile = ProfileId::new("main");
    for what in ["The first list, with the start", "The second list"] {
        let list = timed(what, || home.talks.threads(&workspace, &profile))?;
        println!("  {} threads", list.items.len());
    }
    for id in &big {
        let size = fs::metadata(stored.file(&cwd, id.as_str()))?.len();
        println!("A conversation of {} MB", size / 1_000_000);
        let detail = timed("  The first read", || home.talks.read(id))?;
        println!("  {} items", detail.items.len());
        timed("  The second read", || home.talks.read(id))?;
    }
    Ok(())
}

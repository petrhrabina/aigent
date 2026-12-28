//! Aigent with the real bridge of Builders: its process, the transport of the Claude Agent SDK and
//! the files of the threads are the real ones. Only the program `claude` is a stand-in, which
//! Builders has for its own tests (`StandInClaude` in `packages/agent/src/testing.ts`): each word
//! of a message that starts with `+` makes it do something. The server of the workflows is the
//! real one over stand-ins of Asana, GitLab, Git and the agents
//! (`packages/server/src/testing.ts`).
//!
//! `task test:integration` runs these tests, nothing else does: they need Bun and the folder of
//! Builders with its dependencies installed, `AIGENT_BUILDERS`.
//!
//! The real Claude cannot start here. The bridge is given the path of the stand-in and starts no
//! other program when it is missing; the names of the models are the stand-in's, which every
//! test waits for before it writes anything; and what is around has no account and no network to
//! reach the service with.

use std::{
    net::{TcpListener, TcpStream},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use agent_ui::{EntrySnapshot, ThreadPhase};
use serde_json::json;

use crate::{
    Test,
    agent::{message, phase, prompt, says, transcript},
    driver::{Fixture, Lapce, count_nodes, find_node, has_node, subtree},
    layout::restarted,
    tests::open_confirmed,
    threads::{diffs, open_ready},
    threads_input::{drop_on_message, png},
};

pub const ALL: &[Test] = &[
    Test::builders("builders_an_answer_is_streamed", an_answer_is_streamed),
    Test::builders("builders_a_permission_is_decided", a_permission_is_decided),
    Test::builders("builders_an_edit_is_a_diff", an_edit_is_a_diff),
    Test::builders(
        "builders_a_plan_and_questions_are_answered",
        a_plan_and_questions_are_answered,
    ),
    Test::builders(
        "builders_a_background_task_is_stopped_or_ends",
        a_background_task_is_stopped_or_ends,
    ),
    Test::builders("builders_a_turn_is_stopped", a_turn_is_stopped),
    Test::builders(
        "builders_an_older_message_is_written_anew",
        an_older_message_is_written_anew,
    ),
    Test::builders("builders_messages_are_queued", messages_are_queued),
    Test::builders(
        "builders_files_images_and_commands_are_sent",
        files_images_and_commands_are_sent,
    ),
    Test::builders(
        "builders_what_a_thread_runs_with_is_changed",
        what_a_thread_runs_with_is_changed,
    ),
    Test::builders(
        "builders_another_account_has_its_own_threads",
        another_account_has_its_own_threads,
    ),
    Test::builders("builders_two_threads_run_at_once", two_threads_run_at_once),
    Test::builders(
        "builders_a_thread_goes_on_after_a_restart",
        a_thread_goes_on_after_a_restart,
    ),
    Test::builders(
        "builders_a_thread_is_renamed_and_archived",
        a_thread_is_renamed_and_archived,
    ),
    Test::builders(
        "builders_a_thread_goes_on_after_a_crash",
        a_thread_goes_on_after_a_crash,
    ),
    Test::builders(
        "builders_an_account_without_a_login_is_told",
        an_account_without_a_login_is_told,
    ),
    Test::builders(
        "builders_pages_are_made_and_followed",
        pages_are_made_and_followed,
    ),
    Test::builders(
        "builders_a_problem_of_a_page_is_shown_and_mended",
        a_problem_of_a_page_is_shown_and_mended,
    ),
    Test::builders(
        "builders_a_workflow_runs_and_is_stopped",
        a_workflow_runs_and_is_stopped,
    ),
    Test::builders("builders_drafts_go_to_gitlab", drafts_go_to_gitlab),
    Test::builders(
        "builders_the_server_ends_and_comes_back",
        the_server_ends_and_comes_back,
    ),
];

/// The folder of Builders.
fn builders() -> PathBuf {
    let folder = std::env::var_os("AIGENT_BUILDERS").expect(
        "AIGENT_BUILDERS is not set: run `task test:integration`, which sets it",
    );
    // A relative one is from the root of this project.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let folder = root.join(folder);
    let folder = folder.canonicalize().unwrap_or_else(|err| {
        panic!("Builders is not in {}: {err}", folder.display())
    });
    for (file, why) in [
        (BRIDGE, "it is no folder of Builders"),
        (CLAUDE, "Builders is too old, it has no stand-in of Claude"),
        (
            SERVER,
            "Builders is too old, it has no stand-in of its server",
        ),
        ("node_modules", "run `bun install` there"),
    ] {
        let is_there = folder.join(file).exists();
        assert!(is_there, "{} has no {file}: {why}", folder.display());
    }
    let stand_in = std::fs::read_to_string(folder.join(CLAUDE)).unwrap();
    assert!(
        stand_in.contains("class StandInClaude"),
        "{CLAUDE} is not the stand-in of Claude, the tests do not start"
    );
    folder
}

const BRIDGE: &str = "packages/bridge/src/main.ts";
const CLAUDE: &str = "packages/agent/src/testing.ts";
const SERVER: &str = "packages/server/src/testing.ts";

/// An address nobody listens at.
pub const NOWHERE: &str = "http://127.0.0.1:9";

/// The project of the test with the real bridge, whose accounts, home and data are in the
/// profile. `env` is added to what the bridge gets.
pub fn with_bridge(fixture: Fixture, env: &[(&str, &str)]) -> Fixture {
    let builders = builders();
    let place = |name: &str| {
        let folder = fixture.profile().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder.display().to_string()
    };
    // All of it, as what an account leaves out comes from the settings of the computer.
    let account = |id: &str, name: &str, mode: &str| {
        json!({
            "id": id, "name": name, "model": "default", "effort": "medium", "mode": mode,
            "env": {"CLAUDE_CONFIG_DIR": place(id)},
        })
    };
    let profiles = json!([
        account("claude", "Claude", "default"),
        account("work", "Claude Work", "plan"),
    ]);
    let claude = builders.join(CLAUDE).display().to_string();
    let own = [
        ("BRIDGE_CLAUDE", claude.as_str()),
        ("BRIDGE_PROFILES", &profiles.to_string()),
        ("HOME", &place("home")),
        ("BUILDERS_DATA_DIR", &place("data")),
        ("BUILDERS_URL", NOWHERE),
        ("ANTHROPIC_BASE_URL", NOWHERE),
        ("ANTHROPIC_AUTH_TOKEN", "none"),
    ];
    let given = |key: &str| env.iter().any(|(name, _)| *name == key);
    let own = own.iter().filter(|(key, _)| !given(key));
    let env: Vec<_> = own.chain(env).copied().collect();
    with_environment(fixture, &env)
}

/// The project of the test with the real bridge, which gets `env` over what is around.
pub fn with_environment(fixture: Fixture, env: &[(&str, &str)]) -> Fixture {
    let mut settings = format!(
        "[bridge]\ncommand = 'bun'\nargs = ['{}']\n[bridge.env]\n",
        builders().join(BRIDGE).display()
    );
    for (key, value) in env {
        settings.push_str(&format!("{key} = '{value}'\n"));
    }
    fixture.settings(&settings)
}

/// The panel is ready with the stand-in in the place of Claude.
fn open_agent(lapce: &mut Lapce) {
    open_ready(lapce);
    lapce.wait_for("the stand-in of Claude", |o| {
        has_node(o, "Button \"Model: Stand-in Opus\"")
    });
}

fn start() -> Lapce {
    let fixture = Fixture::new().file("notes.txt", "one\ntwo\nthree\n");
    let mut lapce = Lapce::start(with_bridge(fixture, &[]));
    open_agent(&mut lapce);
    lapce
}

/// Sends the message and waits for the answer and the end of the turn.
fn talk(lapce: &mut Lapce, text: &str, answer: &str) -> String {
    prompt(lapce, text);
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", answer) && has_node(o, "Label value=\"Ready\"")
    })
}

fn touch(lapce: &Lapce, file: &str) {
    std::fs::write(lapce.fixture.workspace().join(file), "").unwrap();
}

/// The files of the threads an account has.
fn stored(lapce: &Lapce, account: &str) -> Vec<PathBuf> {
    let projects = lapce.fixture.profile().join(account).join("projects");
    let Ok(folders) = std::fs::read_dir(projects) else {
        return Vec::new();
    };
    folders
        .flat_map(|folder| std::fs::read_dir(folder.unwrap().path()).unwrap())
        .map(|file| file.unwrap().path())
        .filter(|file| file.extension().is_some_and(|name| name == "jsonl"))
        .collect()
}

fn an_answer_is_streamed() {
    let mut lapce = start();
    talk(
        &mut lapce,
        "+thought +todo +chunks:3 +usage:50",
        "The context is full from 50 %",
    );
    lapce.wait_for("the numbers and the title Claude gave", |o| {
        has_node(
            o,
            "ProgressIndicator \"Context: 100,020 / 200,000 tokens (50%)\"",
        ) && has_node(o, "ProgressIndicator \"Weekly limit: 64%")
            && has_node(
                o,
                "TreeItem \"About: +thought +todo +chunks:3 +usage:50 (idle)\"",
            )
    });
    let said: Vec<_> = transcript(&lapce)
        .into_iter()
        .filter(|entry| matches!(entry, EntrySnapshot::User(_)))
        .collect();
    assert_eq!(said.len(), 1, "the echo is not shown twice");
    assert_eq!(stored(&lapce, "claude").len(), 1);
}

fn a_permission_is_decided() {
    let mut lapce = start();
    let ask = |lapce: &mut Lapce, text: &str| {
        prompt(lapce, text);
        lapce.wait_for("the question", |o| {
            has_node(o, "Button \"Yes\"")
                && has_node(o, "Button \"Always\"")
                && has_node(o, "Button \"No\"")
                && has_node(o, "Label value=\"Waiting for you\"")
        });
    };
    ask(&mut lapce, "+permission");
    lapce.click_node("Button \"Yes\"");
    lapce.wait_for("it runs", |o| says(o, "Agent message", "answer: allowed"));

    ask(&mut lapce, "+permission:subagent");
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "Group \"Check the style ("), "{outline}");
    lapce.type_text("3");
    lapce.wait_for("the refusal", |o| {
        says(
            o,
            "Agent message",
            "answer: The user refused to run this tool.",
        ) && has_node(o, "Label value=\"Ready\"")
    });

    ask(&mut lapce, "+permission");
    lapce.click_node("Button \"Always\"");
    lapce.wait_for("the end", |o| has_node(o, "Label value=\"Ready\""));
    prompt(&mut lapce, "+permission +chunks:1");
    lapce.wait_for("it does not ask again", |o| {
        says(o, "Agent message", "chunk 0") && has_node(o, "Label value=\"Ready\"")
    });
}

fn an_edit_is_a_diff() {
    let mut lapce = start();
    open_confirmed(&mut lapce, "notes.txt");
    lapce.run_command("Toggle Agent Focus");
    prompt(&mut lapce, "+edit:notes.txt +write:new.txt");
    lapce.wait_for("the question", |o| has_node(o, "Button \"Yes\""));
    let before = "one\ntwo\nthree\n".to_string();
    assert_eq!(lapce.document_text("notes.txt"), Some(before.clone()));
    // For an edit it means that edits are accepted from now on.
    lapce.click_node("Button \"Always\"");
    lapce.wait_for("both edits, and the mode", |o| {
        has_node(o, "Group \"2 files changed\"")
            && has_node(o, "Button \"Mode: Accept edits\"")
    });
    let after = "one, edited 1\ntwo\nthree\n".to_string();
    let edited = after.clone();
    lapce.wait_until_app("the open editor has the edit", move |lapce| {
        lapce.document_text("notes.txt") == Some(edited.clone())
    });
    lapce.click_node("Button \"Changes of notes.txt\"");
    lapce.wait_until_app("the diff", |lapce| diffs(lapce).len() == 1);
    assert_eq!(diffs(&lapce), [[before, after]]);

    let mut lapce = restarted(lapce, |_| {});
    lapce.run_command("Toggle Agent Focus");
    lapce.wait_for("the edits of the history", |o| {
        has_node(o, "Group \"2 files changed\"")
            && has_node(o, "Button \"Changes of notes.txt\"")
            && has_node(o, "Label value=\"Ready\"")
    });
}

fn a_plan_and_questions_are_answered() {
    let mut lapce = start();
    prompt(&mut lapce, "+plan");
    lapce.wait_for("the plan", |o| {
        o.contains("Count the discount once.")
            && has_node(o, "Button \"Yes, ask before edits\"")
    });
    lapce.scroll_into_view("Button \"No\"");
    lapce.click_node("Button \"No\"");
    lapce.wait_for("the refusal", |o| {
        says(o, "Agent message", "answer: keep planning")
            && has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "+plan");
    lapce.wait_for("the plan again", |o| has_node(o, "Button \"Yes\""));
    lapce.scroll_into_view("Button \"Yes\"");
    lapce.click_node("Button \"Yes\"");
    lapce.wait_for("the approval and its mode", |o| {
        says(o, "Agent message", "answer: auto")
            && has_node(o, "Button \"Mode: Auto\"")
            && has_node(o, "Label value=\"Ready\"")
    });

    prompt(&mut lapce, "+question");
    lapce.wait_for("the first question", |o| {
        has_node(o, "Button \"CZK\"") && has_node(o, "Group \"Preview\"")
    });
    lapce.type_text("2");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the second question", |o| has_node(o, "Button \"Brno\""));
    lapce.type_text("1");
    lapce.type_text("Ostrava");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the answer in words", |o| {
        has_node(o, "Label value=\"Your answer: Ostrava\"")
    });
    lapce.press_key("Enter", &[]);
    lapce.wait_for("Claude has the answers", |o| {
        says(o, "Agent message", "answer: EUR; Praha, Ostrava")
    });
}

fn a_background_task_is_stopped_or_ends() {
    let mut lapce = start();
    let run = |lapce: &mut Lapce, text: &str| {
        prompt(lapce, text);
        lapce.wait_for("the task goes on after the turn", |o| {
            has_node(o, "Button \"Background: 1 command\"")
                && has_node(o, "Label value=\"Ready\"")
        });
    };
    run(&mut lapce, "+background");
    lapce.run_command("Agent: Toggle Background Tasks");
    lapce.wait_for("the list", |o| has_node(o, "Button \"Stop npm run dev\""));
    lapce.click_node("Button \"Stop npm run dev\"");
    lapce.wait_for("nothing runs", |o| !has_node(o, "Button \"Background: "));

    run(&mut lapce, "+background:go.txt");
    touch(&lapce, "go.txt");
    lapce.wait_for("Claude says so by itself", |o| {
        says(o, "Agent message", "The background command has ended")
            && !has_node(o, "Button \"Background: ")
            && has_node(o, "Label value=\"Ready\"")
    });
    talk(&mut lapce, "thanks", "You said: thanks");
}

fn a_turn_is_stopped() {
    let mut lapce = start();
    prompt(&mut lapce, "+tool +hold");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    lapce.run_command("Agent: Stop");
    lapce.wait_for("its end", |o| {
        has_node(o, "Group \"Turn ended: cancelled\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "+permission");
    lapce.wait_for("the question", |o| has_node(o, "Button \"Yes\""));
    lapce.run_command("Agent: Stop");
    lapce.wait_for("the question is taken back", |o| {
        !has_node(o, "Button \"Yes\"") && has_node(o, "Label value=\"Ready\"")
    });
    talk(&mut lapce, "still there?", "You said: still there?");

    // One that does not listen is ended after a while, and the next message starts another.
    prompt(&mut lapce, "+deaf");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    lapce.run_command("Agent: Stop");
    lapce.wait_for("its end", |o| has_node(o, "Label value=\"Ready\""));
    talk(&mut lapce, "and now?", "You said: and now?");
}

fn an_older_message_is_written_anew() {
    let mut lapce = start();
    for text in ["first", "second", "third"] {
        talk(&mut lapce, text, &format!("You said: {text}"));
    }
    lapce.run_command("Agent: Edit Last Message");
    lapce.wait_for("the edit", |o| has_node(o, "Group \"Editing a message\""));
    lapce.type_text(" again");
    lapce.press_key("Enter", &[]);
    let outline = lapce.wait_for("the new answer", |o| {
        says(o, "Agent message", "You said: third again")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert!(!says(&outline, "Agent message", "You said: third"));
    assert!(says(&outline, "Agent message", "You said: second"));
    assert_eq!(stored(&lapce, "claude").len(), 1, "the thread is the same");

    // The first one makes another thread, and the old one leaves the list.
    lapce.scroll_into_view("Button \"Edit Message\"");
    lapce.click_node("Button \"Edit Message\"");
    lapce.wait_for("the edit", |o| has_node(o, "Group \"Editing a message\""));
    assert_eq!(message(&lapce), "first");
    lapce.type_text(" again");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the new answer", |o| {
        says(o, "Agent message", "You said: first again")
            && !o.contains("You said: second")
            && has_node(o, "Label value=\"Ready\"")
            && has_node(o, "TreeItem \"About: first again (idle)\"")
            && !has_node(o, "TreeItem \"About: third")
    });
    assert_eq!(transcript(&lapce).len(), 2);
    assert_eq!(stored(&lapce, "claude").len(), 2);
}

fn messages_are_queued() {
    let mut lapce = start();
    prompt(&mut lapce, "+until:go.txt");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    prompt(&mut lapce, "second");
    prompt(&mut lapce, "third");
    lapce.wait_for("the queue", |o| has_node(o, "Group \"Queued: third\""));
    touch(&lapce, "go.txt");
    lapce.wait_for("both answers", |o| {
        says(o, "Agent message", "You said: second")
            && says(o, "Agent message", "You said: third")
            && !has_node(o, "Group \"Queue\"")
            && has_node(o, "Label value=\"Ready\"")
    });

    prompt(&mut lapce, "+hold");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    prompt(&mut lapce, "never mind");
    lapce.wait_for("the queue", |o| has_node(o, "Group \"Queue\""));
    lapce.run_command("Agent: Send Queued Message Now");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: never mind")
            && has_node(o, "Label value=\"Ready\"")
    });
}

fn files_images_and_commands_are_sent() {
    let mut lapce = start();
    lapce.type_text("see @not");
    lapce.wait_for("the file", |o| has_node(o, "ListBoxOption \"notes.txt\""));
    lapce.press_key("Tab", &[]);
    lapce.settle();
    lapce.press_key("Enter", &[]);
    let path = lapce.fixture.workspace().join("notes.txt");
    // Claude is told the whole path.
    let answer = format!("You said: see @{}", path.display());
    lapce.wait_for("the message and what came to Claude", |o| {
        says(o, "User message", "see @notes.txt")
            && o.contains(&answer)
            && has_node(o, "Label value=\"Ready\"")
    });

    let image = lapce.fixture.profile().join("picture.png");
    std::fs::write(&image, png()).unwrap();
    drop_on_message(&mut lapce, vec![image]);
    lapce.wait_for("the image", |o| has_node(o, "Image \"Image 1\""));
    prompt(&mut lapce, "look");
    lapce.wait_for("Claude has the image", |o| {
        says(o, "Agent message", "You said: look (images: 1)")
            && has_node(o, "Image \"Image\"")
            && has_node(o, "Label value=\"Ready\"")
    });

    lapce.type_text("/con");
    lapce.wait_for("the commands of Claude", |o| {
        has_node(o, "ListBoxOption \"/context\"")
    });
    lapce.press_key("Tab", &[]);
    lapce.settle();
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the output of the command", |o| {
        says(o, "Agent message", "Context: 10% used")
            && has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "/compact");
    lapce.wait_for("the conversation is shorter", |o| {
        o.contains("Conversation compaction")
            && has_node(o, "ProgressIndicator \"Context: 4,000 / 200,000")
            && has_node(o, "Label value=\"Ready\"")
    });
}

fn what_a_thread_runs_with_is_changed() {
    let mut lapce = start();
    lapce.click_node("Button \"Mode: Ask\"");
    lapce.wait_for("the modes", |o| has_node(o, "ListBox \"Mode\""));
    lapce.click_node("ListBoxOption \"Accept edits\"");
    lapce.wait_for("the mode", |o| has_node(o, "Button \"Mode: Accept edits\""));
    lapce.run_command("Agent: Change Effort");
    lapce.wait_for("the efforts", |o| has_node(o, "ListBox \"Effort\""));
    lapce.click_node("ListBoxOption \"High\"");
    lapce.wait_for("the effort", |o| has_node(o, "Button \"Effort: High\""));
    prompt(&mut lapce, "+edit:notes.txt +chunks:1");
    lapce.wait_for("the edit without a question", |o| {
        says(o, "Agent message", "chunk 0")
            && has_node(o, "Group \"1 file changed\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    lapce.run_command("Agent: Change Model");
    lapce.wait_for("the models", |o| has_node(o, "ListBox \"Model\""));
    lapce.click_node("ListBoxOption \"Stand-in Haiku\"");
    lapce.wait_for("a model without efforts", |o| {
        has_node(o, "Button \"Model: Stand-in Haiku\"")
            && !has_node(o, "Button \"Effort")
    });
    talk(&mut lapce, "hello", "You said: hello");
    let file = stored(&lapce, "claude").remove(0);
    let text = std::fs::read_to_string(file).unwrap();
    let last = text.lines().rfind(|line| line.contains("You said: hello"));
    assert!(last.unwrap().contains("claude-haiku-5-5"), "{text}");
}

fn another_account_has_its_own_threads() {
    let mut lapce = start();
    talk(&mut lapce, "mine", "You said: mine");
    lapce.click_node("Button \"New Thread With Account\"");
    lapce.click_node("ListBoxOption \"Claude Work\"");
    lapce.wait_for("a thread of the other account and its mode", |o| {
        has_node(o, "Label value=\"Claude Work\"")
            && has_node(o, "Button \"Mode: Plan\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    talk(&mut lapce, "ours", "You said: ours");
    assert_eq!(stored(&lapce, "claude").len(), 1);
    assert_eq!(stored(&lapce, "work").len(), 1);
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the threads of both", |o| {
        has_node(o, "Group \"About: mine (idle)\"")
            && has_node(o, "Group \"About: ours (idle)\"")
    });
}

fn two_threads_run_at_once() {
    let mut lapce = start();
    prompt(&mut lapce, "+until:go.txt +chunks:1");
    lapce.wait_for("the first works", |o| {
        has_node(o, "Label value=\"Working…\"")
    });
    lapce.run_command("Agent: New Thread");
    lapce.wait_for("the second is ready", |o| {
        has_node(o, "Label value=\"Ready\"")
    });
    talk(&mut lapce, "second", "You said: second");
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("both are listed", |o| {
        has_node(o, "Group \"+until:go.txt +chunks:1 (working)\"")
            && has_node(o, "Group \"About: second (idle)\"")
    });
    touch(&lapce, "go.txt");
    lapce.wait_for("the first has ended unseen", |o| {
        has_node(o, "Group \"About: +until:go.txt +chunks:1 (unread)\"")
    });
    lapce.click_node("Button \"About: +until:go.txt +chunks:1\"");
    lapce.wait_for("the first is shown", |o| {
        says(o, "Agent message", "chunk 0") && has_node(o, "Label value=\"Ready\"")
    });
}

fn a_thread_goes_on_after_a_restart() {
    let mut lapce = start();
    talk(
        &mut lapce,
        "+todo +read:notes.txt +tool_fail +subagent +chunks:1",
        "chunk 0",
    );
    prompt(&mut lapce, "/compact");
    lapce.wait_for("the compaction", |o| {
        has_node(o, "Group \"Conversation compaction (completed)\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    talk(&mut lapce, "before", "You said: before");
    let shown = |lapce: &Lapce| -> Vec<EntrySnapshot> {
        let entries = transcript(lapce).into_iter();
        entries
            .filter(|entry| matches!(entry, EntrySnapshot::User(_)))
            .collect()
    };
    let before = shown(&lapce);
    let mut lapce = restarted(lapce, |_| {});
    lapce.wait_for("the last thread is offered", |o| {
        has_node(o, "Label value=\"Not loaded\"")
            && has_node(o, "TreeItem \"About: +todo")
    });
    lapce.click_node("Button \"Load Thread\"");
    lapce.wait_for("its history", |o| {
        says(o, "Agent message", "You said: before")
            && has_node(o, "Label value=\"Ready\"")
    });
    let after = shown(&lapce);
    assert!(before.ends_with(&after), "{before:?}\n{after:?}");
    talk(&mut lapce, "after", "You said: after");
    assert_eq!(stored(&lapce, "claude").len(), 1, "it is the same thread");
}

fn a_thread_is_renamed_and_archived() {
    let mut lapce = start();
    talk(&mut lapce, "hello", "You said: hello");
    lapce.run_command("Agent: New Thread");
    lapce.wait_for("the second is ready", |o| {
        has_node(o, "Label value=\"New Thread\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    talk(&mut lapce, "other", "You said: other");
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the threads", |o| {
        has_node(o, "Group \"About: hello (idle)\"")
            && has_node(o, "Group \"About: other (idle)\"")
    });
    lapce.click_node("Button \"Rename About: hello\"");
    lapce.settle();
    lapce.press_command_key("a", &[]);
    lapce.type_text("a better title");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the new title", |o| {
        has_node(o, "Group \"a better title (idle)\"")
    });
    lapce.click_node("Button \"Archive About: other\"");
    lapce.wait_for("it is gone", |o| !has_node(o, "Group \"About: other"));

    let mut lapce = restarted(lapce, |_| {});
    lapce.run_command("Agent: Show Threads");
    let outline = lapce.wait_for("the same after a restart", |o| {
        has_node(o, "Group \"a better title (idle)\"")
    });
    assert!(!has_node(&outline, "Group \"About: other"), "{outline}");
}

fn a_thread_goes_on_after_a_crash() {
    let mut lapce = start();
    talk(&mut lapce, "before", "You said: before");
    prompt(&mut lapce, "+tool +crash");
    lapce.wait_for("Claude has crashed", |o| {
        has_node(o, "Label value=\"Failed\"") && has_node(o, "Group \"Error\"")
    });
    talk(&mut lapce, "again", "You said: again");

    prompt(&mut lapce, "+hold");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    let bridge = crate::descendants(std::process::id())
        .into_iter()
        .find(|pid| {
            let ps = Command::new("ps")
                .args(["-o", "command=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&ps.stdout).contains(BRIDGE)
        })
        .expect("the bridge runs");
    // SAFETY: kill only sends a signal, to a process this test has started.
    unsafe {
        libc::kill(bridge as libc::pid_t, libc::SIGKILL);
    }
    lapce.wait_for("the bridge has crashed", |o| {
        has_node(o, "Label value=\"Stopped\"")
            && o.contains("Send a message to go on.")
    });
    assert!(matches!(phase(&lapce), ThreadPhase::Lost { .. }));
    talk(&mut lapce, "are you there?", "You said: are you there?");
    assert_eq!(stored(&lapce, "claude").len(), 1, "it is the same thread");
}

fn an_account_without_a_login_is_told() {
    let mut lapce = start();
    prompt(&mut lapce, "+signed_out");
    let outline = lapce.wait_for("why", |o| {
        has_node(o, "Label value=\"Failed\"") && o.contains("Please run /login")
    });
    assert!(outline.contains("not signed in"), "{outline}");
    prompt(&mut lapce, "+fail");
    lapce.wait_for("another failure", |o| {
        says(o, "Error", "Claude is overloaded")
    });
    talk(&mut lapce, "again", "You said: again");
}

/// A page with every component.
const GUIDE: &str = r##"---
title: Guide
description: How to begin
icon: book
owner: Jana
---

import { Action, Cell, Chart, Col, Details, List, Table, Tree, Visibility } from '@app/docs';

export const total = [<Cell colSpan={2} align="right">Total</Cell>, 9];

See [the ports](#ports), [the other page](/guide/other) and [an item](/items/pen).

<Table header={['Name', 'Count', 'Price']} body={[['Pen', 2, 4], ['Book', 1, 5]]} footer={total}>
  <Col />
  <Col align="center" />
</Table>

<List ordered={true} items={['First step', ['Second step', <List items={['Nested step']} />]]} />

<Tree structure={['project/', ['main.ts # the entry', ['src/', ['cart.ts']]]]} />

<Details summary="More to read">Folded words</Details>

<Chart kind="bar" title="Cost of runs" unit="USD" labels={['May', 'June']} series={[{ name: 'review', values: [1.5, 2.25] }]} />

<Chart kind="line" title="Time of runs" labels={['May', 'June']} series={[{ name: 'plan', values: [3, 4] }]} />

<Visibility for="humans">Only for people.</Visibility>

<Visibility for="agents">Only for agents.</Visibility>

<Action label="Write all pages" method="docs/build" confirm="Write all pages now?" />

## Ports

The port is 80.
"##;

const OTHER: &str = "---\ntitle: Other\n---\n\nBack to [the ports](/guide#ports).\n";

const ITEM: &str = "export const paths = [{ name: 'pen', title: 'Pen' }, \
    { name: 'book', title: 'Book' }];\n\n{`---\\ntitle: ${props.title}\\n---\\n`}\n\n\
    The item is called {props.title}.\n";

/// Makes the generator of pages, which Builders has among its packages, part of the project.
fn with_generator(fixture: Fixture) -> Fixture {
    for name in ["packages", "node_modules"] {
        symlink(builders().join(name), fixture.workspace().join(name)).unwrap();
    }
    fixture
}

/// The generator reads the pages of this folder and not of its own. It wants the real path, which
/// the temporary folder of macOS is not.
fn root_of(fixture: &Fixture) -> String {
    let root = fixture.workspace().canonicalize().unwrap();
    root.display().to_string()
}

fn start_pages() -> Lapce {
    let fixture = with_generator(Fixture::new())
        .file("assets/docs/guide.mdx", GUIDE)
        .file("assets/docs/guide/other.mdx", OTHER)
        .file("assets/docs/items/[name].mdx", ITEM);
    let root = root_of(&fixture);
    let mut lapce = Lapce::start(with_bridge(fixture, &[("HARNESS_ROOT", &root)]));
    lapce.settle();
    // Room for the page.
    lapce.click_node("Button \"Toggle Bottom Panel\"");
    lapce.settle();
    lapce
}

fn open_page(lapce: &mut Lapce, title: &str, route: &str) {
    lapce.run_command("Open Page");
    let item = format!("{title}, {route}");
    lapce.wait_for("the pages in the palette", |o| o.contains(&item));
    lapce.type_text(route);
    lapce.settle();
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the page", |o| {
        has_node(o, &format!("Tab \"{title}\""))
            && has_node(o, &format!("Heading \"{title}\""))
    });
}

/// Writes `new` instead of `old` in the guide.
fn edit_guide(lapce: &Lapce, old: &str, new: &str) {
    let file = lapce.fixture.workspace().join("assets/docs/guide.mdx");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(old), "{text}");
    std::fs::write(file, text.replace(old, new)).unwrap();
}

fn pages_are_made_and_followed() {
    let mut lapce = start_pages();
    open_page(&mut lapce, "Guide", "/guide");
    let outline = lapce.snapshot();
    assert!(outline.contains("How to begin"), "{outline}");
    for part in [
        "Pen",
        "Total",
        "First step",
        "Nested step",
        "cart.ts",
        "the entry",
        "More to read",
        "Cost of runs",
        "Time of runs",
        "Only for people.",
        "Write all pages",
    ] {
        assert!(outline.contains(part), "no {part:?}:\n{outline}");
    }
    assert!(!outline.contains("Only for agents."), "{outline}");
    lapce.click_node("Button \"Agents\"");
    lapce.wait_for("what agents get", |o| {
        o.contains("Only for agents.")
            && !o.contains("Only for people.")
            && !has_node(o, "Button \"Write all pages\"")
    });
    lapce.click_node("Button \"Humans\"");
    lapce.wait_for("what people read", |o| o.contains("Only for people."));

    edit_guide(&lapce, "The port is 80.", "The port is 8080.");
    lapce.wait_for("the change", |o| o.contains("The port is 8080."));
    edit_guide(&lapce, "title: Guide", "title: Handbook");
    lapce.wait_for("the new title", |o| has_node(o, "Tab \"Handbook\""));

    lapce.scroll_into_view("Link \"the other page\"");
    lapce.click_node("Link \"the other page\"");
    lapce.wait_for("the other page", |o| has_node(o, "Heading \"Other\""));
    lapce.click_node("Link \"the ports\"");
    lapce.wait_for("back at the section", |o| {
        has_node(o, "Tab \"Handbook\"") && has_node(o, "Heading \"Ports\"")
    });
    lapce.scroll_into_view("Link \"an item\"");
    lapce.click_node("Link \"an item\"");
    lapce.wait_for("a page of a template", |o| {
        has_node(o, "Tab \"Pen\"") && o.contains("The item is called Pen.")
    });

    lapce.click_node("Button \"Back\"");
    lapce.wait_for("the guide", |o| has_node(o, "Tab \"Handbook\""));
    lapce.scroll_into_view("Button \"Write all pages\"");
    lapce.settle();
    lapce.click_node("Button \"Write all pages\"");
    lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Write all pages now?\"")
    });
    let written = lapce.fixture.workspace().join("docs/items/book.md");
    let _ = std::fs::remove_file(&written);
    let outline = lapce.snapshot();
    let question = subtree(&outline, "AlertDialog").unwrap();
    let button = question
        .iter()
        .find(|line| line.contains("Label value=\"Write all pages\""))
        .expect("the button of the question");
    lapce.click(crate::driver::node_id(button).unwrap());
    lapce.wait_until("the files for agents", move || written.exists());
}

fn a_problem_of_a_page_is_shown_and_mended() {
    let mut lapce = start_pages();
    open_page(&mut lapce, "Guide", "/guide");
    edit_guide(&lapce, "(/guide/other)", "(/guide/nowhere)");
    let outline = lapce.wait_for("the problem", |o| {
        o.contains("/guide/nowhere") && has_node(o, "Link \"guide.mdx")
    });
    assert!(outline.contains("How to begin"), "what was read: {outline}");
    edit_guide(&lapce, "(/guide/nowhere)", "(/guide/other)");
    lapce.wait_for("no problem", |o| !has_node(o, "Link \"guide.mdx"));

    edit_guide(&lapce, "<Tree structure", "<Forest structure");
    lapce.wait_for("another problem", |o| has_node(o, "Link \"guide.mdx"));
    lapce.click_node("Link \"guide.mdx");
    lapce.wait_for("the source beside the page", |o| {
        has_node(o, "Tab \"guide.mdx\"") && count_nodes(o, "TabList") == 2
    });
    edit_guide(&lapce, "<Forest structure", "<Tree structure");
    lapce.wait_for("no problem again", |o| {
        !has_node(o, "Link \"guide.mdx") && o.contains("How to begin")
    });
}

/// The server of Builders over stand-ins, on a port of its own.
struct Server {
    process: Child,
    folder: PathBuf,
    port: u16,
}

impl Server {
    fn start(folder: &Path, port: u16) -> Self {
        std::fs::create_dir_all(folder).unwrap();
        let log = std::fs::File::create(folder.join("output.log")).unwrap();
        let process = Command::new("bun")
            .arg(builders().join(SERVER))
            .env("BUILDERS_VAR_DIR", folder)
            .env("PORT", port.to_string())
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .expect("bun runs");
        let server = Self {
            process,
            folder: folder.to_path_buf(),
            port,
        };
        let started = std::time::Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            let log = server.folder.join("output.log");
            assert!(
                started.elapsed() < crate::driver::test_bound(),
                "the server did not start: {}",
                std::fs::read_to_string(log).unwrap()
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        server
    }

    /// Ends the server as `task restart` does.
    fn stop(mut self) -> (PathBuf, u16) {
        // SAFETY: kill only sends a signal, to a child that was not waited for.
        unsafe {
            libc::kill(self.process.id() as libc::pid_t, libc::SIGTERM);
        }
        self.process.wait().unwrap();
        (self.folder.clone(), self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// A port nobody has. It is under those the system gives to outgoing connections: one of them
/// could be given to the connection that looks whether the server runs, which then is connected
/// to itself.
fn free_port() -> u16 {
    let first = 6000 + (std::process::id() % 20_000) as u16;
    (first..32_000)
        .find(|port| TcpListener::bind(("127.0.0.1", *port)).is_ok())
        .expect("a free port")
}

/// Aigent with the Workflows panel over a server, and the task the server has a merge request of.
fn start_workflows() -> (Lapce, Server) {
    let fixture = with_generator(Fixture::new()).file(
        "assets/docs/tasks.mdx",
        "---\ntitle: Tasks\n---\n\nAll tasks.\n",
    );
    let docs = Path::new("assets/docs/tasks");
    // The generator does not look for pages behind a link.
    for page in ["[key].mdx", "[key]/[page].mdx"] {
        let (from, to) = (builders().join(docs), fixture.workspace().join(docs));
        std::fs::create_dir_all(to.join("[key]")).unwrap();
        std::fs::copy(from.join(page), to.join(page)).unwrap();
    }
    let openapi = "assets/openapi";
    symlink(builders().join(openapi), fixture.workspace().join(openapi)).unwrap();
    let folder = fixture.profile().join("server");
    let port = free_port();
    let server = Server::start(&folder, port);
    let root = root_of(&fixture);
    let env = [
        ("HARNESS_ROOT", root.as_str()),
        ("BUILDERS_URL", &format!("http://127.0.0.1:{port}")),
        (
            "BUILDERS_DATA_DIR",
            &folder.join("data").display().to_string(),
        ),
    ];
    let mut lapce = Lapce::start(with_bridge(fixture, &env));
    lapce.settle();
    lapce.click_node("Button \"Toggle Bottom Panel\"");
    lapce.run_command("Toggle Workflows Focus");
    lapce.wait_for("a board without tasks", |o| {
        o.contains("There are no tasks here.")
    });
    lapce.click_node("Button \"Sync Board\"");
    lapce.wait_for("the task", |o| has_node(o, "Group \"Task NBO-1\""));
    lapce.click_node("Button \"Runs of NBO-1\"");
    lapce.wait_for("its actions", |o| has_node(o, "Button \"Prepare NBO-1\""));
    (lapce, server)
}

fn click(lapce: &mut Lapce, node: &str) {
    lapce.scroll_into_view(node);
    lapce.click_node(node);
    lapce.settle();
}

/// Whether `node` is in the group named `group`.
fn in_group(outline: &str, group: &str, node: &str) -> bool {
    subtree(outline, &format!("Group \"{group}\"")).is_some_and(|nodes| {
        nodes.iter().any(|line| line.trim_start().starts_with(node))
    })
}

fn start_context(lapce: &mut Lapce) {
    click(lapce, "Button \"Start a workflow for NBO-1\"");
    click(lapce, "Button \"Workflow Context\"");
    click(lapce, "Button \"Start the workflow\"");
    lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Start Context for NBO-1?\"")
    });
    lapce.click_node("Label value=\"Start the Run\"");
    lapce.wait_for("its steps", |o| {
        in_group(o, "Running now", "ListItem \"Context: done\"")
            && in_group(o, "Running now", "ListItem \"Timeline Agent: running\"")
    });
}

fn a_workflow_runs_and_is_stopped() {
    let (mut lapce, _server) = start_workflows();
    click(&mut lapce, "Button \"Prepare NBO-1\"");
    lapce.wait_for("the preparation", |o| {
        in_group(o, "Task NBO-1", "Label value=\"prepared\"")
    });
    start_context(&mut lapce);

    lapce.click_node("Button \"Open Context of NBO-1\"");
    lapce.wait_for("the page of the run", |o| {
        find_node(o, "Tab \"").is_some()
            && has_node(o, "Heading \"")
            && o.contains("Timeline Agent")
            && o.contains("/tasks/NBO-1/context-")
    });
    click(&mut lapce, "Button \"Stop Context of NBO-1\"");
    lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Stop Context of NBO-1?\"")
    });
    lapce.click_node("Label value=\"Stop the Run\"");
    lapce.wait_for("the run ends", |o| {
        !has_node(o, "Group \"Running now\"")
            && in_group(o, "Task NBO-1", "Label value=\"cancelled\"")
    });

    // Another one can start once it is archived, and the history has both.
    click(&mut lapce, "Button \"Archive Context of NBO-1\"");
    lapce.wait_for("it is archived", |o| {
        !has_node(o, "Button \"Archive Context of NBO-1\"")
    });
    start_context(&mut lapce);
    lapce.click_node("Button \"History\"");
    lapce.wait_for("the history", |o| {
        count_nodes(o, "Group \"Run Context of NBO-1\"") >= 2
            && has_node(o, "Group \"Run Review of NBO-1\"")
    });
}

fn drafts_go_to_gitlab() {
    let (mut lapce, server) = start_workflows();
    click(&mut lapce, "Button \"Drafts of Review of NBO-1\"");
    lapce.wait_for("the drafts", |o| {
        in_group(o, "Drafts", "Label value=\"src/A.php:2\"")
            && has_node(o, "Label value=\"No Approved Drafts\"")
    });
    click(&mut lapce, "CheckBox \"Approve Asserce\"");
    lapce.wait_for("one can be sent", |o| {
        has_node(o, "Label value=\"Send 1 draft to GitLab\u{2026}\"")
    });
    click(&mut lapce, "Button \"Edit Asserce\"");
    lapce.type_text("Hello. ");
    click(&mut lapce, "Button \"Save the draft\"");
    lapce.wait_for("the new text", |o| {
        has_node(o, "Label value=\"Hello. chybí asserce\"")
            && !has_node(o, "Button \"Save the draft\"")
    });
    let sent = server.folder.join("sent.jsonl");
    assert!(!sent.exists(), "nothing goes out before the question");
    click(&mut lapce, "Button \"Send to GitLab\"");
    lapce.wait_for("the question says how many", |o| {
        has_node(o, "AlertDialog \"Send 1 draft to GitLab?\"")
    });
    lapce.click_node("Label value=\"Send 1 draft\"");
    lapce.wait_for("what was sent", |o| {
        has_node(o, "Label value=\"Sent 1 draft to GitLab.\"")
    });
    let sent = std::fs::read_to_string(sent).unwrap();
    assert_eq!(sent.lines().count(), 1, "{sent}");
    assert!(sent.contains("Hello. chybí asserce"), "{sent}");
}

fn the_server_ends_and_comes_back() {
    let (mut lapce, server) = start_workflows();
    start_context(&mut lapce);
    let (folder, port) = server.stop();
    lapce.wait_for("the lost server", |o| {
        has_node(o, "Alert \"Connection lost\"")
            && has_node(o, "Group \"Task NBO-1\"")
    });
    click(&mut lapce, "Button \"Sync Board\"");
    lapce.wait_for("why nothing can be done", |o| {
        o.contains("The Builders server does not run at")
    });

    let _server = Server::start(&folder, port);
    lapce.wait_for("it is back, and what became of the run", |o| {
        !has_node(o, "Alert \"Connection lost\"")
            && !has_node(o, "Group \"Running now\"")
            && in_group(o, "Task NBO-1", "Label value=\"interrupted\"")
    });
    click(&mut lapce, "Button \"Archive Context of NBO-1\"");
    lapce.wait_for("it is archived", |o| {
        !has_node(o, "Button \"Archive Context of NBO-1\"")
    });
    start_context(&mut lapce);
}

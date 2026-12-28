//! The Agent panel over the bridge, with the fake one of the `bridge` crate in place of the real
//! one: several threads, what they ask, and what is left after the bridge has ended.

use std::path::PathBuf;

use agent_ui::{EntrySnapshot, ThreadPhase};
use bridge::fake_bridge::script::Stored;
use floem::reactive::SignalGet;
use serde_json::Value;

use crate::{
    agent::{message, phase, prompt, says, transcript},
    driver::{Fixture, Lapce, has_node, logged},
    layout::restarted,
    tests::{open_confirmed, read_first_tab},
};

const FAKE_BRIDGE: &str = env!("CARGO_BIN_EXE_lapce_fake_bridge");

/// The app with a fake bridge that keeps its threads in the profile and has `stored` ones.
pub fn fixture(stored: impl FnOnce(&Fixture) -> Stored) -> Fixture {
    let fixture = Fixture::new().file("notes.txt", "a note\n");
    let file = fixture.profile().join("threads.json");
    stored(&fixture).write(&file);
    let settings = format!(
        "[bridge]\ncommand = '{FAKE_BRIDGE}'\n\
         args = ['--agent', '{}', '--log', '{}', '--workflow', '{}']\n",
        file.display(),
        log(&fixture).display(),
        fixture.profile().display(),
    );
    fixture.settings(&settings)
}

fn log(fixture: &Fixture) -> PathBuf {
    fixture.profile().join("requests.log")
}

/// Everything the bridge was sent, the oldest first.
pub fn sent(lapce: &Lapce) -> Vec<Value> {
    let text = std::fs::read_to_string(log(&lapce.fixture)).unwrap_or_default();
    let messages = text.lines().map(serde_json::from_str);
    messages.collect::<Result<_, _>>().expect("the messages")
}

/// The parameters of the requests of `agent/<method>` the bridge has got.
pub fn asked(lapce: &Lapce, method: &str) -> Vec<Value> {
    let method = format!("agent/{method}");
    let messages = sent(lapce).into_iter();
    messages
        .filter(|message| message["method"] == *method)
        .map(|message| message["params"].clone())
        .collect()
}

pub fn stored(lapce: &Lapce) -> Stored {
    Stored::read(&lapce.fixture.profile().join("threads.json"))
}

pub fn open_ready(lapce: &mut Lapce) {
    lapce.settle();
    lapce.run_command("Toggle Agent Focus");
    lapce.wait_for("the thread is ready", |o| {
        has_node(o, "Label value=\"Ready\"")
    });
}

pub fn start_ready() -> Lapce {
    let mut lapce = Lapce::start(fixture(|_| Stored::default()));
    open_ready(&mut lapce);
    lapce
}

/// Whether the buttons under the message name these.
fn runs_with(outline: &str, mode: &str, model: &str, effort: &str) -> bool {
    has_node(outline, &format!("Button \"Mode: {mode}\""))
        && has_node(outline, &format!("Button \"Model: {model}\""))
        && has_node(outline, &format!("Button \"Effort: {effort}\""))
}

pub fn a_message_goes_over_the_bridge_and_is_answered() {
    let mut lapce = start_ready();
    let outline = lapce.snapshot();
    assert!(
        runs_with(&outline, "Ask", "Opus", "Medium"),
        "what the thread runs with is under the message:\n{outline}"
    );
    prompt(&mut lapce, "hello there");
    lapce.wait_for("the answer", |o| {
        says(o, "User message", "hello there")
            && says(o, "Agent message", "You said: hello there")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert_eq!(transcript(&lapce).len(), 2, "the echo is not shown twice");
    let title = "Button \"Show Threads\"";
    assert!(has_node(&lapce.snapshot(), title));
    lapce.wait_for("the title of the thread, in the projects too", |o| {
        o.matches("value=\"hello there\"").count() == 3
    });

    prompt(&mut lapce, "+fail");
    lapce.wait_for("the failed turn", |o| {
        has_node(o, "Label value=\"Failed\"")
            && says(o, "Error", "Claude is overloaded")
    });
    prompt(&mut lapce, "again");
    lapce.wait_for("the thread goes on", |o| {
        says(o, "Agent message", "You said: again")
    });
}

pub fn a_permission_is_given_by_a_button_and_by_a_digit() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+permission");
    lapce.wait_for("the question", |o| {
        has_node(o, "Button \"Yes\"")
            && has_node(o, "Button \"Always\"")
            && has_node(o, "Button \"No\"")
            && has_node(o, "Label value=\"Waiting for you\"")
    });
    lapce.click_node("Button \"Yes\"");
    lapce.wait_for("the agent has the answer", |o| {
        says(o, "Agent message", "answer: allow") && has_node(o, "Button \"1 step\"")
    });

    prompt(&mut lapce, "+permission:subagent");
    lapce.wait_for("the question of a subagent", |o| {
        has_node(o, "Button \"No\"") && has_node(o, "Group \"Check the style (")
    });
    lapce.type_text("3");
    lapce.wait_for("the refusal", |o| {
        says(o, "Agent message", "answer: reject") && !has_node(o, "Button \"No\"")
    });
    assert_eq!(message(&lapce), "", "the digit is not written");
}

pub fn a_run_is_folded_and_its_background_task_is_stopped() {
    let mut lapce = start_ready();
    let run = "+todo +read:a.rs +read:b.rs +tool +tool_fail +subagent \
               +background:tool +until:go.txt +chunks:1";
    prompt(&mut lapce, run);
    lapce.wait_for("the run", |o| {
        has_node(o, "Button \"2 files read\"")
            && has_node(o, "Button \"Current: Write\"")
            && has_node(o, "Button \"Background: 1 command\"")
            && has_node(o, "Group \"npm run dev (in progress)\"")
    });
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    let outline = lapce.wait_for("the folded turn", |o| {
        has_node(o, "Button \"6 steps\"") && has_node(o, "Label value=\"Ready\"")
    });
    assert!(!has_node(&outline, "Button \"2 files read\""), "{outline}");
    assert!(says(&outline, "Agent message", "chunk 0"), "{outline}");

    lapce.run_command("Agent: Toggle Background Tasks");
    lapce.wait_for("the list", |o| has_node(o, "Button \"Stop npm run dev\""));
    lapce.click_node("Button \"Stop npm run dev\"");
    lapce.wait_for("nothing runs", |o| !has_node(o, "Button \"Background: "));
    lapce.run_command("Agent: Toggle Steps");
    lapce.wait_for("the steps", |o| has_node(o, "Button \"2 files read\""));
}

/// The texts of the diff editors, left and right, the oldest first.
pub fn diffs(lapce: &Lapce) -> Vec<[String; 2]> {
    read_first_tab(lapce, |tab| {
        let diffs = tab.main_split.diff_editors.get_untracked();
        let mut diffs: Vec<_> = diffs.iter().collect();
        diffs.sort_by_key(|(id, _)| id.to_raw());
        let text = |editor: &lapce::editor::EditorData| {
            editor.doc().buffer.get_untracked().to_string()
        };
        let texts = diffs
            .iter()
            .map(|(_, diff)| [&diff.left, &diff.right].map(text));
        texts.collect()
    })
}

pub fn what_the_agent_has_changed_is_shown_as_a_diff() {
    let mut lapce = Lapce::start(
        fixture(|_| Stored::default()).file("a.rs", "fn a() {}\nfn b() {}\n"),
    );
    lapce.settle();
    open_confirmed(&mut lapce, "a.rs");
    open_ready(&mut lapce);
    prompt(&mut lapce, "+edit:a.rs +chunks:1");
    lapce.wait_for("the summary of the turn", |o| {
        has_node(o, "Group \"1 file changed\"")
    });
    let is_reloaded = |lapce: &Lapce| {
        let text = lapce.document_text("a.rs").unwrap_or_default();
        text.contains("edited by")
    };
    lapce.wait_until_app("the open editor has the edit", is_reloaded);
    let first = lapce.document_text("a.rs").unwrap();
    lapce.click_node("Button \"Changes of a.rs\"");
    lapce.wait_until_app("the diff", |lapce| diffs(lapce).len() == 1);
    let before = "fn a() {}\nfn b() {}\n".to_string();
    assert_eq!(diffs(&lapce), [[before.clone(), first.clone()]]);
    lapce.wait_for("its tab", |o| has_node(o, "Label value=\"a.rs (Diff)\""));

    // After another edit, the first is shown as it was.
    lapce.run_command("Toggle Agent Focus");
    prompt(&mut lapce, "+edit:a.rs");
    let was = first.clone();
    lapce.wait_until_app("the second edit", move |lapce| {
        lapce.document_text("a.rs").is_some_and(|text| text != was)
    });
    lapce.run_command("Agent: Toggle Steps");
    lapce.wait_for("the first edit", |o| {
        o.matches("Button \"Open diff ").count() == 2
    });
    lapce.scroll_into_view("Button \"Open diff ");
    lapce.click_node("Button \"Open diff ");
    // It takes the place of the other in its tab, which nobody has kept.
    lapce.wait_until_app("the second diff", move |lapce| {
        diffs(lapce) == [[before.clone(), first.clone()]]
    });
    lapce.wait_for("the name of its tab", |o| {
        has_node(o, "Label value=\"a.rs (Diff)\"")
    });
}

pub fn an_older_message_is_written_anew() {
    let mut lapce = start_ready();
    for text in ["first", "second"] {
        prompt(&mut lapce, text);
        let answer = format!("You said: {text}");
        lapce.wait_for("the answer", |o| {
            says(o, "Agent message", &answer) && has_node(o, "Label value=\"Ready\"")
        });
    }
    lapce.run_command("Agent: Edit Last Message");
    lapce.wait_for("the edit", |o| has_node(o, "Group \"Editing a message\""));
    assert_eq!(message(&lapce), "second");
    lapce.press_key("Escape", &[]);
    lapce.wait_for("no edit", |o| !has_node(o, "Group \"Editing a message\""));
    assert_eq!(message(&lapce), "");

    // The first one in the transcript.
    lapce.click_node("Button \"Edit Message\"");
    lapce.wait_for("the edit", |o| has_node(o, "Group \"Editing a message\""));
    lapce.type_text(" again");
    lapce.press_key("Enter", &[]);
    let outline = lapce.wait_for("the answer to the new message", |o| {
        says(o, "Agent message", "You said: first again")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert!(!outline.contains("You said: second"), "{outline}");
    assert_eq!(transcript(&lapce).len(), 2);
    assert_eq!(stored(&lapce).threads[0].history.len(), 2);
}

pub fn the_message_has_the_keys_again_after_the_palette() {
    let mut lapce = start_ready();
    open_confirmed(&mut lapce, "notes.txt");
    let before = lapce.document_text("notes.txt");
    lapce.run_command("Toggle Agent Focus");
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    lapce.press_key("Escape", &[]);
    lapce.settle();
    lapce.type_text("+hold");
    lapce.settle();
    assert_eq!(message(&lapce), "+hold");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    lapce.run_command("Agent: Stop");
    lapce.wait_for("its end", |o| has_node(o, "Label value=\"Ready\""));
    prompt(&mut lapce, "go on");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: go on")
    });
    assert_eq!(lapce.document_text("notes.txt"), before);
}

pub fn a_plan_is_approved() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+plan");
    lapce.wait_for("the plan can be read", |o| {
        o.contains("Count the discount once.")
            && has_node(o, "Button \"Yes, ask before edits\"")
    });
    lapce.scroll_into_view("Button \"Yes\"");
    lapce.click_node("Button \"Yes\"");
    lapce.wait_for("the approval", |o| says(o, "Agent message", "answer: auto"));
}

pub fn questions_are_answered_from_the_keyboard() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+question");
    lapce.wait_for("the first question", |o| {
        has_node(o, "Button \"CZK\"") && has_node(o, "Group \"Preview\"")
    });
    // It has examples, so it stays until Enter.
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
    lapce.wait_for("the agent has the answers", |o| {
        o.contains("answer: ")
            && !has_node(o, "Button \"Submit\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    let answers = transcript(&lapce)
        .into_iter()
        .find_map(|entry| match entry {
            EntrySnapshot::Question { answers, .. } => answers,
            _ => None,
        });
    let answers = answers.expect("answered questions");
    assert_eq!(answers[0].1, "EUR");
    assert_eq!(answers[1].1, "Praha, Ostrava");
}

pub fn a_question_the_agent_takes_back_closes() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+withdraw");
    lapce.wait_for("the question is gone", |o| {
        has_node(o, "Button \"1 step\"")
            && !has_node(o, "Button \"Yes\"")
            && says(o, "Agent message", "never mind")
    });
    lapce.click_node("Button \"1 step\"");
    lapce.wait_for("what became of it", |o| {
        has_node(o, "Label value=\"Permission request cancelled\"")
    });
}

pub fn threads_run_at_once_and_are_switched_in_the_list() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+until:go.txt the first is done");
    lapce.wait_for("the first works", |o| {
        has_node(o, "Label value=\"Working…\"")
    });
    lapce.type_text("a draft");

    lapce.run_command("Agent: New Thread");
    lapce.wait_for("the second is ready", |o| {
        has_node(o, "Label value=\"Ready\"")
    });
    assert_eq!(message(&lapce), "", "the draft is the first one's");
    prompt(&mut lapce, "second");
    lapce.wait_for("the second is answered while the first works", |o| {
        says(o, "Agent message", "You said: second")
    });

    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("both are listed", |o| {
        has_node(o, "Group \"+until:go.txt the first is done (working)\"")
            && has_node(o, "Group \"second (idle)\"")
    });
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    lapce.wait_for("the first has ended unseen", |o| {
        has_node(o, "Group \"+until:go.txt the first is done (unread)\"")
    });
    lapce.click_node("Button \"+until:go.txt the first is done\"");
    lapce.wait_for("the first is shown", |o| {
        !has_node(o, "ScrollView \"Threads\"")
            && says(o, "User message", "+until:go.txt the first is done")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert_eq!(message(&lapce), "a draft");
}

pub fn a_stored_thread_is_loaded_and_its_agent_starts_with_a_message() {
    let mut lapce = Lapce::start(fixture(|fixture| {
        let stored = Stored::default();
        let stored = stored.thread(fixture.workspace(), "old", "an old question");
        stored.thread(fixture.workspace(), "other", "another one")
    }));
    lapce.settle();
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the stored threads", |o| {
        has_node(o, "Group \"an old question (idle)\"")
            && has_node(o, "Group \"another one (idle)\"")
    });

    lapce.click_node("Button \"Rename an old question\"");
    lapce.settle();
    lapce.press_command_key("a", &[]);
    lapce.type_text("a better title");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the new title", |o| {
        has_node(o, "Group \"a better title (idle)\"")
    });
    lapce.click_node("Button \"Archive another one\"");
    lapce.wait_for("the archived one is gone", |o| {
        !has_node(o, "Group \"another one")
    });

    lapce.click_node("Button \"a better title\"");
    lapce.wait_for("the history", |o| {
        says(o, "User message", "an old question")
            && says(o, "Agent message", "You said: an old question")
            && has_node(o, "Label value=\"Ready\"")
    });
    let starts = |lapce: &Lapce| {
        let mut threads = stored(lapce).threads.into_iter();
        threads.find(|thread| thread.id == "old").unwrap().starts
    };
    assert_eq!(starts(&lapce), 0, "reading starts no agent");
    prompt(&mut lapce, "go on");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: go on")
            && runs_with(o, "Ask", "Opus", "Medium")
    });
    assert_eq!(starts(&lapce), 1);
}

pub fn a_thread_goes_on_after_the_bridge_has_crashed() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "before the crash");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: before the crash")
            && has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "+exit:3");
    lapce.wait_for("the crash", |o| {
        has_node(o, "Label value=\"Stopped\"")
            && has_node(o, "Group \"Error\"")
            && o.contains("Send a message to go on.")
    });
    assert!(matches!(phase(&lapce), ThreadPhase::Lost { .. }));
    prompt(&mut lapce, "are you there?");
    lapce.wait_for("the thread goes on", |o| {
        says(o, "Agent message", "You said: are you there?")
            && has_node(o, "Label value=\"Ready\"")
    });
    let messages = transcript(&lapce)
        .into_iter()
        .filter(|entry| matches!(entry, EntrySnapshot::User(_)))
        .count();
    assert_eq!(messages, 3, "nothing is shown twice");
}

pub fn a_bridge_that_is_not_there_is_told_in_the_panel() {
    let fixture = Fixture::new()
        .settings("[bridge]\ncommand = 'no-such-bridge-program-xyz'\n");
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.run_command("Toggle Agent Focus");
    let outline = lapce.wait_for("the failed start", |o| {
        has_node(o, "Label value=\"Failed\"") && has_node(o, "Button \"Retry\"")
    });
    assert!(outline.contains("no-such-bridge-program-xyz"), "{outline}");
    let is_failed = |lapce: &Lapce| {
        matches!(
            phase(lapce),
            ThreadPhase::Failed { message }
                if message.contains("could not start the bridge `no-such-bridge-program-xyz`")
        )
    };
    assert!(is_failed(&lapce), "{:?}", phase(&lapce));

    // Trying again asks the proxy once more, which fails the same way. More than one request
    // may try to start it.
    let failures = |lapce: &Lapce| {
        logged(lapce.fixture.profile())
            .matches("could not start the bridge `no-such-bridge-program-xyz`")
            .count()
    };
    let before = failures(&lapce);
    lapce.click_node("Button \"Retry\"");
    lapce.wait_until_app("the second failed start", move |lapce| {
        failures(lapce) > before && is_failed(lapce)
    });
}

pub fn the_last_thread_and_the_unread_ones_are_there_again_after_a_restart() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+until:go.txt unseen");
    lapce.wait_for("the first works", |o| {
        has_node(o, "Label value=\"Working…\"")
    });
    lapce.run_command("Agent: New Thread");
    prompt(&mut lapce, "the last one");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: the last one")
            && has_node(o, "Label value=\"Ready\"")
    });
    lapce.run_command("Agent: Show Threads");
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    lapce.wait_for("the first has ended unseen", |o| {
        has_node(o, "Group \"+until:go.txt unseen (unread)\"")
    });

    let started = |lapce: &Lapce| {
        logged(lapce.fixture.profile())
            .matches("bridge: started")
            .count()
    };
    let before = started(&lapce);
    let mut lapce = restarted(lapce, |_| {});
    lapce.wait_for("the last thread is offered", |o| {
        has_node(o, "Label value=\"the last one\"")
            && has_node(o, "Label value=\"Not loaded\"")
            && has_node(o, "Button \"Load Thread\"")
    });
    lapce.wait_for("the bridge has listed the threads", |o| {
        has_node(o, "TreeItem \"the last one (idle)\"")
            && has_node(o, "TreeItem \"+until:go.txt unseen (unread)\"")
    });
    assert_eq!(started(&lapce), before + 1);
    let last = stored(&lapce).threads.pop().unwrap();
    assert_eq!(last.starts, 1, "its agent does not run yet");
    lapce.click_node("Button \"Load Thread\"");
    lapce.wait_for("its history", |o| {
        says(o, "Agent message", "You said: the last one")
            && has_node(o, "Label value=\"Ready\"")
    });
    let last = stored(&lapce).threads.pop().unwrap();
    assert_eq!((last.title.as_str(), last.starts), ("the last one", 1));

    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the first is still unread", |o| {
        has_node(o, "Group \"+until:go.txt unseen (unread)\"")
    });
    lapce.click_node("Button \"+until:go.txt unseen\"");
    lapce.wait_for("the first is loaded", |o| {
        says(o, "User message", "+until:go.txt unseen")
            && has_node(o, "Label value=\"Ready\"")
    });
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("it is read now", |o| {
        has_node(o, "Group \"+until:go.txt unseen (idle)\"")
    });
}

pub fn what_a_thread_runs_with_is_chosen() {
    let mut lapce = start_ready();
    lapce.click_node("Button \"Mode: Ask\"");
    lapce.wait_for("the modes", |o| {
        has_node(o, "ListBox \"Mode\"")
            && has_node(o, "Label value=\"Asks before edits and commands\"")
    });
    lapce.click_node("ListBoxOption \"Plan\"");
    lapce.wait_for("the mode", |o| runs_with(o, "Plan", "Opus", "Medium"));

    lapce.run_command("Agent: Change Model");
    lapce.wait_for("the models", |o| has_node(o, "ListBox \"Model\""));
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("Enter", &[]);
    lapce.wait_for("a model without efforts", |o| {
        has_node(o, "Button \"Model: Haiku\"")
            && !has_node(o, "Button \"Effort")
            && !has_node(o, "ListBox")
    });
    assert_eq!(transcript(&lapce), [], "Enter has sent nothing");

    prompt(&mut lapce, "+usage:85");
    lapce.wait_for("the numbers of the context and of the account", |o| {
        let context = "Context: 170,000 / 200,000 tokens (85%)";
        has_node(o, &format!("ProgressIndicator \"{context}\""))
            && has_node(o, "ProgressIndicator \"Weekly limit: 64%")
    });
}

pub fn a_new_thread_has_the_account_of_the_last_one() {
    let mut lapce = start_ready();
    lapce.click_node("Button \"New Thread With Account\"");
    lapce.click_node("ListBoxOption \"Claude Work\"");
    lapce.wait_for("a thread of the other account", |o| {
        has_node(o, "Label value=\"Claude Work\"")
            && has_node(o, "Label value=\"Ready\"")
            && has_node(o, "ProgressIndicator \"Monthly spend limit: 50%")
    });
    prompt(&mut lapce, "hello");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: hello")
    });
    lapce.run_command("Agent: New Thread");
    lapce.wait_for("the next one has it too", |o| {
        has_node(o, "Label value=\"New Thread\"")
            && has_node(o, "Label value=\"Claude Work\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    let accounts: Vec<_> = stored(&lapce)
        .threads
        .into_iter()
        .map(|thread| thread.profile)
        .collect();
    let work = Some("work".to_string());
    assert_eq!(accounts, [None, work.clone(), work]);
}

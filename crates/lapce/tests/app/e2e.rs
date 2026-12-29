//! Aigent with the real Claude, on the account of whoever runs it: each test spends its quota.
//!
//! `task test:e2e` runs these tests, nothing else does. They are few, their messages are short and
//! they ask the cheapest model, as they check only that the real service fits what the stand-in of
//! the other tests does. Whatever can be tested without it belongs to [`builders`].
//!
//! The same scenarios run over the stand-in too, at no cost, so that a test that spends the quota
//! does not fail for a mistake of its own.

use agent_ui::EntrySnapshot;
use serde_json::json;

use crate::{
    Test,
    agent::{prompt, transcript},
    builders::{self, NOWHERE},
    driver::{Fixture, Lapce, has_node},
    layout::restarted,
    threads::open_ready,
};

pub const ALL: &[Test] = &[
    Test::e2e("e2e_a_message_is_answered", || {
        a_message_is_answered(CLAUDE)
    }),
    Test::e2e("e2e_a_file_is_edited", || a_file_is_edited(CLAUDE)),
    Test::e2e("e2e_a_thread_is_remembered", || {
        a_thread_is_remembered(CLAUDE)
    }),
    Test::builders("builders_a_message_is_answered", || {
        a_message_is_answered(STAND_IN)
    }),
    Test::builders("builders_a_file_is_edited", || a_file_is_edited(STAND_IN)),
    Test::builders("builders_a_thread_is_remembered", || {
        a_thread_is_remembered(STAND_IN)
    }),
];

/// Set by `task test:e2e`, so that no other way of running the tests spends the quota.
const ALLOWED: &str = "AIGENT_E2E";

/// Who answers, and what has to be written to it.
#[derive(Clone, Copy)]
struct Agent {
    start: fn(Fixture) -> Fixture,
    /// Makes it say [`WORD`].
    say: &'static str,
    /// Makes it edit `notes.txt`, which then has the other text.
    edit: (&'static str, &'static str),
    /// Tells it [`WORD`], and asks for it later.
    remember: (&'static str, &'static str),
}

const WORD: &str = "PINEAPPLE";

const CLAUDE: Agent = Agent {
    start: real_claude,
    say: "Reply with the single word PINEAPPLE and nothing else. Use no tools.",
    edit: (
        "Use the Edit tool to replace the word two with the word seven in notes.txt. \
         Do nothing else.",
        "one\nseven\nthree\n",
    ),
    remember: (
        "The password is PINEAPPLE. Reply with OK and nothing else. Use no tools.",
        "Reply with the password I told you and nothing else. Use no tools.",
    ),
};

const STAND_IN: Agent = Agent {
    start: |fixture| builders::with_bridge(fixture, &[]),
    say: WORD,
    edit: ("+edit:notes.txt", "one, edited 1\ntwo\nthree\n"),
    remember: (WORD, WORD),
};

/// The bridge with the program `claude` the user has, and their account.
fn real_claude(fixture: Fixture) -> Fixture {
    assert!(
        std::env::var_os(ALLOWED).is_some(),
        "this test spends the quota of Claude: run it with `task test:e2e`"
    );
    let account = json!([{
        "id": "claude", "name": "Claude", "model": "haiku", "effort": "low",
        "mode": "default", "env": {},
    }]);
    let data = fixture.profile().join("data").display().to_string();
    builders::with_environment(
        fixture,
        &[
            ("BRIDGE_PROFILES", &account.to_string()),
            ("BUILDERS_DATA_DIR", &data),
            ("BUILDERS_URL", NOWHERE),
        ],
    )
}

fn started(agent: Agent) -> Lapce {
    let fixture = Fixture::new().file("notes.txt", "one\ntwo\nthree\n");
    let mut lapce = Lapce::start((agent.start)(fixture));
    open_ready(&mut lapce);
    lapce
}

/// How many answers of the agent have the word.
fn answers_with(lapce: &Lapce, word: &str) -> usize {
    transcript(lapce)
        .iter()
        .filter(|entry| matches!(entry, EntrySnapshot::Assistant { text, .. } if text.contains(word)))
        .count()
}

/// Sends the message and waits until one more answer has the word and the turn has ended.
fn talk(lapce: &mut Lapce, text: &str, word: &'static str) {
    let before = answers_with(lapce, word);
    prompt(lapce, text);
    lapce.wait_until_app("the answer", move |lapce| {
        answers_with(lapce, word) > before
    });
    lapce.wait_for("the end of the turn", |o| {
        has_node(o, "Label value=\"Ready\"")
    });
}

fn a_message_is_answered(agent: Agent) {
    let mut lapce = started(agent);
    talk(&mut lapce, agent.say, WORD);
}

fn a_file_is_edited(agent: Agent) {
    let mut lapce = started(agent);
    let file = lapce.fixture.workspace().join("notes.txt");
    let (message, after) = agent.edit;
    prompt(&mut lapce, message);
    // Who lets Claude edit files in their own settings is not asked.
    let has_changed = "Group \"1 file changed\"";
    let outline = lapce.wait_for("the question, or the edit", |o| {
        has_node(o, "Button \"Yes\"") || has_node(o, has_changed)
    });
    if has_node(&outline, "Button \"Yes\"") {
        lapce.click_node("Button \"Yes\"");
    }
    lapce.wait_for("the edit and the end of the turn", |o| {
        has_node(o, has_changed) && has_node(o, "Label value=\"Ready\"")
    });
    assert_eq!(std::fs::read_to_string(file).unwrap(), after);
}

fn a_thread_is_remembered(agent: Agent) {
    let mut lapce = started(agent);
    let (tell, ask) = agent.remember;
    prompt(&mut lapce, tell);
    lapce.wait_until_app("an answer", |lapce| {
        let entries = transcript(lapce);
        entries
            .iter()
            .any(|entry| matches!(entry, EntrySnapshot::Assistant { .. }))
    });
    lapce.wait_for("the end of the turn", |o| {
        has_node(o, "Label value=\"Ready\"")
    });

    let mut lapce = restarted(lapce, |_| {});
    lapce.wait_for("the last thread is offered", |o| {
        has_node(o, "Label value=\"Not loaded\"")
    });
    lapce.click_node("Button \"Load Thread\"");
    lapce.wait_for("its history", |o| has_node(o, "Label value=\"Ready\""));
    talk(&mut lapce, ask, WORD);
}

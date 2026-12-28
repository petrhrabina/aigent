//! The Agent panel, with the fake agent of the `acp` crate in place of a real one: its process
//! is started by the proxy as a real agent's is, and talks to no service.
//!
//! The panel's parts are found by the accessible names `agent_ui`'s views give them.

use agent_ui::{ConnectionState, EntrySnapshot};
use floem::reactive::SignalGet;

use crate::{
    driver::{
        AGENT_WIDTH, Fixture, Lapce, bounds, count_nodes, find_node, has_node,
        logged,
    },
    tests::{open_confirmed, read_first_tab},
};

/// The fake agent, built with the tests.
const FAKE_AGENT: &str = env!("CARGO_BIN_EXE_lapce_fake_agent");

/// Settings that make `command` the agent.
fn agent_settings(command: &str) -> String {
    format!("[agent]\ncommand = '{command}'\n")
}

pub fn fixture() -> Fixture {
    Fixture::new()
        .file("notes.txt", "before the agent\n")
        .settings(&agent_settings(FAKE_AGENT))
}

/// Focuses the message by its command and waits until the agent is ready for a prompt.
fn open_ready(lapce: &mut Lapce) {
    lapce.settle();
    lapce.run_command("Toggle Agent Focus");
    lapce.wait_for("the agent is ready", |o| {
        has_node(o, "Group \"Agent Panel\"") && has_node(o, "Label value=\"Ready\"")
    });
}

/// Starts Lapce with the fake agent and its panel open and ready.
fn start_ready() -> Lapce {
    let mut lapce = Lapce::start(fixture());
    open_ready(&mut lapce);
    lapce
}

/// Writes `text` as the message and sends it with Enter.
pub fn prompt(lapce: &mut Lapce, text: &str) {
    lapce.type_text(text);
    lapce.press_key("Enter", &[]);
}

pub fn connection(lapce: &Lapce) -> ConnectionState {
    read_first_tab(lapce, |tab| tab.agent.panel.connection.get_untracked())
}

fn transcript(lapce: &Lapce) -> Vec<EntrySnapshot> {
    read_first_tab(lapce, |tab| tab.agent.panel.snapshot())
}

/// The message as written in the panel's input.
fn message(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| {
        let doc = tab.agent.editor.doc();
        floem::reactive::SignalWith::with_untracked(&doc.buffer, |buffer| {
            buffer.to_string()
        })
    })
}

/// Whether an entry named `group` has a text of `value` in it.
fn says(outline: &str, group: &str, value: &str) -> bool {
    let group = format!("Group \"{group}\"");
    let label = format!("Label value=\"{value}\"");
    let depth = |line: &str| line.len() - line.trim_start().len();
    let lines: Vec<&str> = outline.lines().collect();
    lines.iter().enumerate().any(|(at, top)| {
        top.trim().starts_with(&group)
            && lines[at + 1..]
                .iter()
                .take_while(|line| depth(line) > depth(top))
                .any(|line| line.trim().starts_with(&label))
    })
}

pub fn the_agent_starts_when_its_message_is_focused_first() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    assert_eq!(
        connection(&lapce),
        ConnectionState::Idle,
        "no agent runs before the user turns to it"
    );
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "Group \"Agent Panel\""), "{outline}");
    assert!(
        has_node(&outline, "Label value=\"Not started\""),
        "{outline}"
    );

    open_ready(&mut lapce);
    let outline = lapce.snapshot();
    // The panel's header has to fit, button and all.
    let (x, _, width, _) = find_node(&outline, "Button \"New Thread\"")
        .and_then(bounds)
        .unwrap_or_else(|| panic!("a New Thread button; outline:\n{outline}"));
    assert!(
        x + width <= 250.0 + AGENT_WIDTH,
        "the button is inside the column:\n{outline}"
    );
    assert!(has_node(&outline, "Button \"Send\""), "{outline}");
    assert!(has_node(&outline, "ScrollView \"Transcript\""), "{outline}");
    assert_eq!(connection(&lapce), ConnectionState::Ready);
    assert_eq!(
        read_first_tab(&lapce, |tab| tab.agent.panel.agent_name.get_untracked()),
        Some("Fake ACP Agent".to_string())
    );
}

pub fn a_prompt_sent_with_enter_is_answered_in_the_transcript() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "hello there");
    lapce.wait_for("the agent's answer", |o| {
        says(o, "User message", "hello there")
            && says(o, "Agent message", "You said: hello there")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert_eq!(
        message(&lapce),
        "",
        "the sent message is taken from the input"
    );

    // An answer that comes in pieces is one message.
    prompt(&mut lapce, "+chunks:3");
    lapce.wait_for("the streamed answer", |o| {
        o.contains("Label value=\"chunk 0chunk 1chunk 2\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    let outline = lapce.snapshot();
    assert_eq!(
        count_nodes(&outline, "Group \"User message\""),
        2,
        "{outline}"
    );
    assert_eq!(
        count_nodes(&outline, "Group \"Agent message\""),
        2,
        "{outline}"
    );
}

pub fn shift_enter_breaks_the_line_of_a_message_and_does_not_send_it() {
    let mut lapce = start_ready();
    lapce.type_text("one");
    lapce.press_key("Enter", &["shift"]);
    lapce.type_text("two");
    lapce.settle();
    assert_eq!(message(&lapce), "one\ntwo");
    assert!(transcript(&lapce).is_empty(), "nothing is sent");
    let outline = lapce.snapshot();
    assert!(!has_node(&outline, "Group \"User message\""), "{outline}");

    lapce.press_key("Enter", &[]);
    lapce.wait_for("the message of two lines is sent", |o| {
        has_node(o, "Group \"User message\"") && has_node(o, "Label value=\"Ready\"")
    });
    let transcript = transcript(&lapce);
    assert!(
        matches!(transcript.first(), Some(EntrySnapshot::User(text)) if text == "one\ntwo"),
        "{transcript:?}"
    );
}

pub fn a_tool_call_of_the_agent_shows_a_card_with_how_it_ended() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+tool");
    let outline = lapce.wait_for("the completed tool call", |o| {
        has_node(o, "Group \"Edit /tmp/demo.txt (completed)\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert!(
        has_node(&outline, "Button \"Edit /tmp/demo.txt\""),
        "{outline}"
    );

    prompt(&mut lapce, "+tool_fail");
    lapce.wait_for("the failed tool call", |o| {
        has_node(o, "Group \"Edit /tmp/demo.txt (failed)\"")
    });
}

pub fn a_permission_the_agent_asks_for_is_given_by_its_button() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+permission");
    let outline = lapce.wait_for("the options of the permission request", |o| {
        has_node(o, "Button \"Allow\"") && has_node(o, "Button \"Reject\"")
    });
    assert!(has_node(&outline, "Button \"Always allow\""), "{outline}");
    assert!(has_node(&outline, "Button \"Never allow\""), "{outline}");
    assert!(has_node(&outline, "Label value=\"Working…\""), "{outline}");

    lapce.scroll_into_view("Button \"Allow\"");
    lapce.click_node("Button \"Allow\"");
    let outline = lapce.wait_for("the request is answered and the turn ends", |o| {
        has_node(o, "Label value=\"Allowed: Allow\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert!(!has_node(&outline, "Button \"Allow\""), "{outline}");
    assert!(
        has_node(&outline, "Group \"Run `rm -rf build` (completed)\""),
        "{outline}"
    );
    assert!(outline.contains("permission:allow"), "{outline}");
}

/// Sends a prompt whose answer never ends and waits for it to run.
fn prompt_forever(lapce: &mut Lapce) {
    // A piece each 200 ms: Lapce is at rest in between, so the waits can look at it.
    prompt(lapce, "+forever:200");
    lapce.wait_for("the turn runs and can be stopped", |o| {
        has_node(o, "Button \"Stop\"") && has_node(o, "Label value=\"Working…\"")
    });
    // The text that streams in is shown a moment after it comes, by a timer: the clock of
    // the headless app stands still, so the test moves it.
    lapce.with_headless(|lapce| {
        lapce
            .app
            .advance_clock(std::time::Duration::from_millis(100))
    });
    lapce.wait_for("the answer so far is shown while the turn runs", |o| {
        o.contains("Label value=\"tick 0") && has_node(o, "Button \"Stop\"")
    });
}

fn wait_for_cancelled(lapce: &mut Lapce, turns: usize) {
    let outline = lapce.wait_for("the turn ends as cancelled", |o| {
        count_nodes(o, "Group \"Turn ended: cancelled\"") == turns
            && has_node(o, "Label value=\"Ready\"")
    });
    assert!(has_node(&outline, "Button \"Send\""), "{outline}");
    assert!(!has_node(&outline, "Button \"Stop\""), "{outline}");
}

pub fn the_stop_button_cancels_the_turn_that_runs() {
    let mut lapce = start_ready();
    prompt_forever(&mut lapce);
    lapce.click_node("Button \"Stop\"");
    wait_for_cancelled(&mut lapce, 1);

    // The agent goes on with the next prompt.
    prompt(&mut lapce, "after the stop");
    lapce.wait_for("the answer after a cancelled turn", |o| {
        says(o, "Agent message", "You said: after the stop")
    });
}

pub fn escape_and_the_stop_command_cancel_the_turn_that_runs() {
    let mut lapce = start_ready();
    prompt_forever(&mut lapce);
    lapce.press_key("Escape", &[]);
    wait_for_cancelled(&mut lapce, 1);

    prompt_forever(&mut lapce);
    lapce.run_command("Agent: Stop");
    wait_for_cancelled(&mut lapce, 2);

    // With no turn to stop, Escape is the editor's and the command does nothing.
    lapce.run_command("Agent: Stop");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_eq!(connection(&lapce), ConnectionState::Ready);
}

pub fn a_new_thread_empties_the_transcript() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "first thread");
    lapce.wait_for("the answer of the first thread", |o| {
        says(o, "Agent message", "You said: first thread")
            && has_node(o, "Label value=\"Ready\"")
    });
    let first =
        read_first_tab(&lapce, |tab| tab.agent.panel.session.get_untracked());

    lapce.run_command("Agent: New Thread");
    let outline = lapce.wait_for("an empty transcript and a new session", |o| {
        !has_node(o, "Group \"User message\"")
            && !has_node(o, "Group \"Agent message\"")
            && has_node(o, "Label value=\"Ready\"")
    });
    assert!(has_node(&outline, "Group \"Agent Panel\""), "{outline}");
    lapce.wait_until_app("the new thread has a session of its own", move |lapce| {
        let session =
            read_first_tab(lapce, |tab| tab.agent.panel.session.get_untracked());
        session.is_some() && session != first
    });
    assert!(transcript(&lapce).is_empty());

    // From the palette the panel does not have the focus, so only the visual toggle hides it.
    lapce.run_command("Toggle Agent Visual");
    lapce.wait_for("the panel is hidden by its command", |o| {
        !has_node(o, "Group \"Agent Panel\"")
    });
    lapce.run_command("Toggle Agent Focus");
    lapce.wait_for("the panel is shown again by its other command", |o| {
        has_node(o, "Group \"Agent Panel\"") && has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "second thread");
    lapce.wait_for("the answer of the second thread", |o| {
        says(o, "Agent message", "You said: second thread")
    });
}

pub fn an_agent_that_crashes_is_told_and_can_be_restarted() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+chunks:1 +crash");
    let outline = lapce.wait_for("the crash is shown", |o| {
        has_node(o, "Label value=\"Exited\"") && has_node(o, "Button \"Restart\"")
    });
    assert!(!has_node(&outline, "Button \"Stop\""), "{outline}");
    assert!(
        matches!(
            connection(&lapce),
            ConnectionState::Exited {
                expected: false,
                ..
            }
        ),
        "{:?}",
        connection(&lapce)
    );

    lapce.click_node("Button \"Restart\"");
    lapce.wait_for("the agent runs again", |o| {
        has_node(o, "Label value=\"Ready\"") && !has_node(o, "Button \"Restart\"")
    });
    prompt(&mut lapce, "back again");
    lapce.wait_for("the restarted agent answers", |o| {
        says(o, "Agent message", "You said: back again")
    });
}

pub fn an_agent_that_is_not_installed_is_told_in_the_panel() {
    let fixture =
        Fixture::new().settings(&agent_settings("no-such-agent-program-xyz"));
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce.run_command("Toggle Agent Focus");
    let outline = lapce.wait_for("the failed start is shown", |o| {
        has_node(o, "Label value=\"Failed\"") && has_node(o, "Button \"Retry\"")
    });
    assert!(outline.contains("no-such-agent-program-xyz"), "{outline}");
    let ConnectionState::Failed { message } = connection(&lapce) else {
        panic!("{:?}", connection(&lapce));
    };
    assert!(
        message.starts_with("could not start `no-such-agent-program-xyz`"),
        "{message}"
    );

    // Trying again fails the same way: the button asks the proxy once more.
    lapce.click_node("Button \"Retry\"");
    lapce.wait_for("the second failed start is shown", |o| {
        has_node(o, "Label value=\"Failed\"") && has_node(o, "Button \"Retry\"")
    });
    let log = logged(lapce.fixture.profile());
    assert_eq!(
        log.matches("could not start `no-such-agent-program-xyz`")
            .count(),
        2,
        "each start is logged once, at WARN:\n{log}"
    );
}

pub fn a_file_the_agent_writes_is_shown_in_its_open_editor() {
    let mut lapce = Lapce::start(fixture());
    open_confirmed(&mut lapce, "notes.txt");
    assert_eq!(
        lapce.document_text("notes.txt").as_deref(),
        Some("before the agent\n")
    );
    open_ready(&mut lapce);
    prompt(&mut lapce, "+write:notes.txt");
    lapce.wait_for("the agent's write is done", |o| {
        find_node(o, "Group \"Write ")
            .is_some_and(|node| node.contains("(completed)"))
            && has_node(o, "Label value=\"Ready\"")
    });
    lapce.wait_until_app("the open editor has the agent's text", |lapce| {
        lapce.document_text("notes.txt").as_deref()
            == Some(acp::fake_agent::WRITTEN_TEXT)
    });
    let outline = lapce.snapshot();
    assert!(
        !outline.contains("changed on disk"),
        "an unmodified file is reloaded, not marked:\n{outline}"
    );
}

pub fn a_file_a_tool_call_names_is_opened_from_its_card() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+write:made.txt");
    let outline = lapce.wait_for("the agent's write is done", |o| {
        find_node(o, "Group \"Write ")
            .is_some_and(|node| node.contains("(completed)"))
            && has_node(o, "Label value=\"Ready\"")
    });
    assert_eq!(lapce.document_text("made.txt"), None, "{outline}");

    // The card's header shows its details, which name the file twice: where the tool worked,
    // and what it changed there.
    if !has_node(&outline, "Button \"Open diff ") {
        lapce.click_node("Button \"Write ");
        lapce.wait_for("the details of the tool call", |o| {
            has_node(o, "Button \"Open diff ")
        });
    }
    lapce.scroll_into_view("Button \"Open diff ");
    lapce.click_node("Button \"Open diff ");
    lapce.wait_until_app("the file of the diff is open in an editor", |lapce| {
        lapce.document_text("made.txt").as_deref()
            == Some(acp::fake_agent::WRITTEN_TEXT)
    });
    lapce.wait_for("the file has a tab", |o| {
        has_node(o, "Label value=\"made.txt\"")
    });
}

/// Lapce with a running agent, and the file that agent writes when it leaves as asked.
fn with_an_agent_that_tells_of_its_stop() -> (Lapce, std::path::PathBuf) {
    let fixture = fixture();
    let marker = fixture.profile().join("agent-stopped");
    let fixture = fixture.settings(&format!(
        "[agent.env]\n{} = '{}'\n",
        acp::fake_agent::EXIT_MARKER_ENV,
        marker.display()
    ));
    let mut lapce = Lapce::start(fixture);
    open_ready(&mut lapce);
    assert!(!marker.exists(), "the agent runs");
    (lapce, marker)
}

/// Waits until the agent has left because its input ended, and Lapce has logged that.
fn wait_for_the_asked_stop(lapce: &mut Lapce, marker: &std::path::Path) {
    // The agent writes the marker when its input ends, which is how it is asked to stop: an
    // agent that is killed, or left behind, writes none.
    let stopped = marker.to_path_buf();
    lapce.wait_until("the agent leaves as asked", move || stopped.exists());
    assert_eq!(
        std::fs::read_to_string(marker).unwrap(),
        acp::fake_agent::EXIT_MARKER_TEXT
    );
    let profile = lapce.fixture.profile().to_path_buf();
    lapce.wait_until("the stop of the agent is logged", || {
        let log = logged(&profile);
        log.contains("stopping the agent, the workspace closes")
            && log.contains("acp: agent stopped (exit code 0)")
    });
}

pub fn closing_the_window_stops_the_agent() {
    let (mut lapce, marker) = with_an_agent_that_tells_of_its_stop();
    lapce.close_the_last_window_by_request();
    wait_for_the_asked_stop(&mut lapce, &marker);
}

/// A quit keeps the windows for the next start and closes none of them as a close does. Where
/// Lapce ends with its last window, as on Linux, closing that window is a quit too.
pub fn quitting_stops_the_agent() {
    let (mut lapce, marker) = with_an_agent_that_tells_of_its_stop();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    lapce.type_keys("Quit Editor");
    lapce.settle();
    lapce.press_key_closing_window("Enter", &[]);
    wait_for_the_asked_stop(&mut lapce, &marker);
}

//! Tests of the panel model alone: what the bridge says in, the state of the threads out.
//! No views, no application, no process.

mod common;

use std::{path::Path, rc::Rc};

use agent_ui::{
    AgentPanelData, AgentPanelOptions, EntrySnapshot, InputHandle, PermissionState,
    ThreadData, ThreadPhase, ThreadState, Threads, TurnState,
};
use bridge::session::{
    ContentBlock, PlanEntryStatus, StopReason, ToolCallContent, ToolCallStatus,
    ToolKind,
};
use bridge::{Done, Event, RpcError, agent};
use common::*;
use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate};
use serde_json::{Value, json};

struct Fixture {
    data: AgentPanelData,
    backend: Rc<Recorder>,
    input: RwSignal<String>,
    scope: Scope,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.scope.dispose();
    }
}

impl Fixture {
    fn new() -> Self {
        Self::sharing(None)
    }

    /// A panel that shares the threads of the projects with others.
    fn sharing(threads: Option<Threads>) -> Self {
        let scope = Scope::new();
        let backend = recorder();
        let mut options = AgentPanelOptions::new(CWD).immediate();
        options.threads = threads;
        let data = AgentPanelData::new(scope, backend.clone(), options);
        let input = scope.create_rw_signal(String::new());
        data.set_input(InputHandle::from_signal(input));
        Self {
            data,
            backend,
            input,
            scope,
        }
    }

    /// The new thread is open as [`THREAD`].
    fn ready() -> Self {
        let fixture = Self::new();
        fixture.open_new(THREAD);
        fixture
    }

    /// An open thread with a running turn.
    fn running() -> Self {
        let fixture = Self::ready();
        assert!(fixture.data.send("hello"));
        fixture
    }

    fn open_new(&self, id: &str) {
        self.data.start();
        self.backend.reply::<agent::New>(Ok(opened(id)));
    }

    fn thread(&self) -> ThreadData {
        self.data.active.get()
    }

    fn event(&self, event: Event) {
        self.data.handle_event(event);
    }

    fn update(&self, value: Value) {
        self.event(update(THREAD, value));
    }

    fn finish(&self, reason: &str) {
        self.backend.reply::<agent::Prompt>(Ok(finished(reason)));
    }

    fn snapshot(&self) -> Vec<EntrySnapshot> {
        self.thread().snapshot()
    }

    fn permission_state(&self) -> PermissionState {
        let state = self.snapshot().into_iter().find_map(|entry| match entry {
            EntrySnapshot::ToolCall { permission, .. } => Some(permission?.state),
            _ => None,
        });
        state.expect("a permission")
    }
}

fn user(text: &str) -> EntrySnapshot {
    EntrySnapshot::User(text.into())
}

fn assistant(text: &str, streaming: bool) -> EntrySnapshot {
    EntrySnapshot::Assistant {
        text: text.into(),
        streaming,
    }
}

fn tool(id: &str, title: &str) -> Value {
    json!({
        "sessionUpdate": "tool_call", "toolCallId": id, "title": title,
        "kind": "execute", "status": "in_progress",
    })
}

// -- a thread and its turns --------------------------------------------------

#[test]
fn a_new_thread_is_made_when_it_is_used() {
    let fixture = Fixture::new();
    assert_eq!(fixture.thread().phase.get(), ThreadPhase::New);
    assert!(fixture.backend.waiting().is_empty());

    fixture.data.focused();
    fixture.data.focused();
    assert_eq!(fixture.thread().phase.get(), ThreadPhase::Opening);
    assert_eq!(fixture.backend.waiting(), ["agent/new"], "asked once");
    let new = fixture.backend.reply::<agent::New>(Ok(opened(THREAD)));
    assert_eq!(new.cwd, Path::new(CWD));
    let thread = fixture.thread();
    assert_eq!(thread.phase.get(), ThreadPhase::Open);
    assert_eq!(thread.id.get(), Some(THREAD.into()));
    assert_eq!(thread.options.get(), Some(options()));
}

#[test]
fn a_message_waits_until_its_thread_is_open() {
    let fixture = Fixture::new();
    assert!(!fixture.data.send("  "));
    assert!(fixture.data.send(" hello "));
    assert_eq!(fixture.snapshot(), [user("hello")]);
    assert_eq!(fixture.thread().turn.get(), TurnState::Running);
    assert!(!fixture.data.send("more"), "there is no queue");
    assert_eq!(fixture.backend.waiting(), ["agent/new"]);

    fixture.backend.reply::<agent::New>(Ok(opened(THREAD)));
    let (prompt, done) = fixture.backend.take::<agent::Prompt>();
    assert_eq!(prompt.thread, THREAD.into());
    assert_eq!(prompt.content, [ContentBlock::text("hello")]);
    done(Ok(json!(finished("end_turn"))));
    assert_eq!(fixture.thread().turn.get(), TurnState::Idle);
}

#[test]
fn a_thread_that_cannot_be_made_tells_why_and_is_tried_again() {
    let fixture = Fixture::new();
    fixture.data.focused();
    let err = RpcError::new(-32000, "no such program");
    fixture.backend.reply::<agent::New>(Err(err.clone()));
    let failed = ThreadPhase::Failed {
        message: "no such program".to_string(),
    };
    assert_eq!(fixture.thread().phase.get(), failed);
    fixture.data.focused();
    assert!(fixture.backend.waiting().is_empty(), "not by the focus");

    assert!(fixture.data.send("hello"));
    fixture.backend.reply::<agent::New>(Err(err));
    assert_eq!(fixture.thread().turn.get(), TurnState::Idle);
    assert_eq!(
        fixture.snapshot(),
        [
            user("hello"),
            EntrySnapshot::Error(
                "The message could not be sent: no such program".to_string()
            )
        ]
    );
    fixture.open_new(THREAD);
    assert_eq!(fixture.thread().phase.get(), ThreadPhase::Open);
}

#[test]
fn the_echo_of_a_message_gives_it_its_id_and_shows_nothing_twice() {
    let fixture = Fixture::running();
    // A message of two blocks is echoed in two pieces.
    fixture.update(said_by_user("m1", "hello"));
    fixture.update(said_by_user("m1", "[image]"));
    fixture.update(message("Hi"));
    fixture.finish("end_turn");
    assert_eq!(fixture.snapshot(), [user("hello"), assistant("Hi", false)]);
    // One that was not sent from here is shown.
    fixture.update(said_by_user("m2", "from elsewhere"));
    assert_eq!(fixture.snapshot().len(), 3);
}

#[test]
fn chunks_are_one_message_until_it_ends() {
    let fixture = Fixture::running();
    for text in ["Hello", " ", "world"] {
        fixture.update(message(text));
    }
    assert_eq!(
        fixture.snapshot(),
        [user("hello"), assistant("Hello world", true)]
    );
    fixture.update(chunk("agent_thought_chunk", "hm"));
    fixture.update(message("More"));
    fixture.finish("end_turn");
    assert_eq!(
        fixture.snapshot(),
        [
            user("hello"),
            assistant("Hello world", false),
            EntrySnapshot::Thought {
                text: "hm".into(),
                streaming: false,
                collapsed: true,
            },
            assistant("More", false),
        ]
    );
}

#[test]
fn a_new_message_id_starts_a_new_message() {
    let fixture = Fixture::running();
    let chunk = |id: &str, text: &str| {
        let mut chunk = message(text);
        chunk["messageId"] = json!(id);
        chunk
    };
    fixture.update(chunk("m1", "one"));
    fixture.update(chunk("m1", " more"));
    fixture.update(chunk("m2", "two"));
    assert_eq!(
        fixture.snapshot()[1..],
        [assistant("one more", false), assistant("two", true)]
    );
}

#[test]
fn non_text_chunks_become_placeholders() {
    let fixture = Fixture::running();
    fixture.update(json!({
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "image", "data": "AAAA", "mimeType": "image/png"},
    }));
    fixture.update(json!({
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "resource_link", "uri": "file:///a.rs", "name": "a.rs"},
    }));
    assert_eq!(
        fixture.snapshot()[1],
        assistant("[image][a.rs](file:///a.rs)", true)
    );
}

#[test]
fn tool_call_updates_merge_into_one_card() {
    let fixture = Fixture::running();
    fixture.update(message("Running it."));
    fixture.update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "t1",
        "title": "Run tests",
        "kind": "execute",
        "status": "pending",
        "locations": [{"path": "/work/project/a.rs", "line": 7}],
    }));
    fixture.update(message("Still going."));
    fixture.update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "status": "completed",
        "title": "Ran tests",
        "content": [
            {"type": "content", "content": {"type": "text", "text": "ok"}},
            {"type": "diff", "path": "/work/project/a.rs", "oldText": "a", "newText": "b"},
        ],
    }));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 4, "{snapshot:#?}");
    let EntrySnapshot::ToolCall { call, .. } = &snapshot[2] else {
        panic!("not a tool call: {:?}", snapshot[2]);
    };
    assert_eq!(call.title, "Ran tests");
    assert_eq!(call.kind, ToolKind::Execute);
    assert_eq!(call.status, ToolCallStatus::Completed);
    assert_eq!(call.locations[0].line, Some(7));
    assert!(matches!(call.content[1], ToolCallContent::Diff(_)));
    // The update of the card did not interrupt the message after it.
    assert_eq!(snapshot[3], assistant("Still going.", true));

    // One that was never announced makes its card.
    fixture.update(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t9", "title": "Late",
    }));
    assert_eq!(fixture.snapshot().len(), 5);
}

#[test]
fn a_later_plan_replaces_the_plan_of_the_turn() {
    let fixture = Fixture::running();
    let plan = |first: &str| {
        json!({"sessionUpdate": "plan", "entries": [
            {"content": "Read the code", "priority": "high", "status": first},
        ]})
    };
    fixture.update(plan("in_progress"));
    fixture.update(message("working"));
    fixture.update(plan("completed"));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");
    let EntrySnapshot::Plan(entries) = &snapshot[1] else {
        panic!("not a plan");
    };
    assert_eq!(entries[0].status, PlanEntryStatus::Completed);

    // The next turn gets a plan entry of its own.
    fixture.finish("end_turn");
    assert!(fixture.data.send("next"));
    fixture.update(plan("pending"));
    assert!(matches!(fixture.snapshot()[4], EntrySnapshot::Plan(_)));
}

#[test]
fn what_a_subagent_does_is_in_its_tool_call() {
    let fixture = Fixture::running();
    fixture.update(tool("agent", "Look around"));
    fixture.event(update_in(THREAD, "agent", message("I look")));
    fixture.update(message("Meanwhile"));
    fixture.event(update_in(THREAD, "agent", message(" around")));
    fixture.event(update_in(THREAD, "agent", tool("inner", "ls")));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");
    let EntrySnapshot::ToolCall { children, .. } = &snapshot[1] else {
        panic!("not a tool call");
    };
    assert_eq!(children[0], assistant("I look around", false));
    assert!(matches!(children[1], EntrySnapshot::ToolCall { .. }));
    assert_eq!(snapshot[2], assistant("Meanwhile", true));
}

#[test]
fn every_stop_reason_but_end_turn_leaves_a_marker() {
    for (reason, expected) in [
        ("end_turn", None),
        ("max_tokens", Some(StopReason::MaxTokens)),
        ("cancelled", Some(StopReason::Cancelled)),
        ("exploded", Some(StopReason::Other("exploded".into()))),
    ] {
        let fixture = Fixture::running();
        fixture.update(message("partial"));
        fixture.finish(reason);
        let marker = expected.map(EntrySnapshot::TurnEnd);
        assert_eq!(fixture.snapshot().get(2), marker.as_ref(), "{reason}");
    }
}

#[test]
fn a_failed_turn_is_an_error_and_the_thread_goes_on() {
    let fixture = Fixture::running();
    let overloaded = RpcError::new(-32000, "Claude is overloaded");
    fixture.backend.reply::<agent::Prompt>(Err(overloaded));
    let error = EntrySnapshot::Error("Claude is overloaded".to_string());
    assert_eq!(fixture.snapshot(), [user("hello"), error]);
    assert_eq!(fixture.thread().phase.get(), ThreadPhase::Open);

    assert!(fixture.data.send("again"));
    let signed_out = RpcError::new(-32003, "Please run /login");
    fixture.backend.reply::<agent::Prompt>(Err(signed_out));
    let Some(EntrySnapshot::Error(message)) = fixture.snapshot().pop() else {
        panic!("an error");
    };
    assert!(
        message.starts_with("The agent is not signed in: Please"),
        "{message}"
    );
}

#[test]
fn enter_submits_the_input_and_escape_cancels() {
    let fixture = Fixture::ready();
    fixture.input.set("a message".into());
    assert!(!fixture.data.on_enter(true), "it breaks the line");
    assert!(!fixture.data.on_escape(), "nothing runs");
    assert!(fixture.data.on_enter(false));
    assert_eq!(fixture.input.get(), "");
    assert_eq!(fixture.snapshot(), [user("a message")]);

    fixture.input.set("another".into());
    assert!(fixture.data.on_enter(false), "the key is used all the same");
    assert_eq!(fixture.input.get(), "", "it waits in the queue");
    assert!(fixture.data.on_escape());
    assert!(fixture.thread().cancelling.get());
    let cancel = fixture.backend.reply::<agent::Cancel>(Ok(Done {}));
    assert_eq!(cancel.thread, THREAD.into());
    fixture.finish("cancelled");
    assert!(!fixture.thread().cancelling.get());
    assert!(fixture.backend.waiting().is_empty(), "nor is it sent now");
}

// -- questions ---------------------------------------------------------------

#[test]
fn a_permission_is_answered_once() {
    let fixture = Fixture::running();
    fixture.update(tool("t1", "Remove files"));
    fixture.event(permission(4, THREAD, "t1", None));
    assert_eq!(fixture.snapshot().len(), 2, "it is shown on its tool call");
    assert_eq!(fixture.permission_state(), PermissionState::Pending);

    assert!(!fixture.data.decide(4, "no-such-option".into()));
    assert!(!fixture.data.decide(99, "allow".into()));
    assert!(fixture.backend.answers().is_empty());
    assert!(fixture.data.decide(4, "allow".into()));
    let outcome = json!({"outcome": "selected", "optionId": "allow"});
    assert_eq!(fixture.backend.answers(), [(4, outcome)]);
    assert_eq!(
        fixture.permission_state(),
        PermissionState::Selected("allow".into())
    );
    assert!(!fixture.data.decide(4, "reject".into()));
    assert!(fixture.backend.answers().is_empty());
}

#[test]
fn a_digit_decides_unless_a_message_is_written() {
    let fixture = Fixture::running();
    assert!(!fixture.data.on_text("1"), "nothing is asked");
    fixture.event(permission(4, THREAD, "t1", None));
    fixture.input.set("version ".into());
    assert!(!fixture.data.on_text("3"));
    fixture.input.set(String::new());
    assert!(!fixture.data.on_text("4"), "there are three");
    assert!(!fixture.data.on_text("0"));
    assert!(!fixture.data.on_text("y"));
    assert!(fixture.data.on_text("3"));
    let outcome = json!({"outcome": "selected", "optionId": "reject"});
    assert_eq!(fixture.backend.answers(), [(4, outcome)]);
}

#[test]
fn a_question_that_is_not_needed_any_more_closes() {
    // The bridge takes it back.
    let fixture = Fixture::running();
    fixture.event(permission(1, THREAD, "t1", None));
    fixture.event(Event::Withdrawn { id: 1 });
    assert_eq!(fixture.permission_state(), PermissionState::Cancelled);
    assert!(!fixture.data.decide(1, "allow".into()));

    // The user cancels the turn.
    let fixture = Fixture::running();
    fixture.event(permission(1, THREAD, "t1", None));
    fixture.data.cancel();
    assert_eq!(fixture.permission_state(), PermissionState::Cancelled);

    // The turn ends.
    let fixture = Fixture::running();
    fixture.event(permission(1, THREAD, "t1", None));
    fixture.finish("end_turn");
    assert_eq!(fixture.permission_state(), PermissionState::Cancelled);
    assert!(fixture.backend.answers().is_empty());
}

#[test]
fn what_a_subagent_asks_is_shown_outside_of_its_card_until_it_is_decided() {
    let fixture = Fixture::running();
    fixture.update(tool("agent", "Look around"));
    fixture.event(update_in(THREAD, "agent", tool("inner", "rm")));
    fixture.event(permission(7, THREAD, "inner", Some("agent")));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");
    assert!(matches!(&snapshot[2], EntrySnapshot::Asking(of) if of.id == 7));
    assert!(fixture.data.decide(7, "allow".into()));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 2, "{snapshot:#?}");
    let EntrySnapshot::ToolCall { children, .. } = &snapshot[1] else {
        panic!("not a tool call");
    };
    let EntrySnapshot::ToolCall { permission, .. } = &children[0] else {
        panic!("not a tool call");
    };
    let state = &permission.as_ref().unwrap().state;
    assert_eq!(*state, PermissionState::Selected("allow".into()));
}

#[test]
fn questions_are_answered_by_digits_and_in_words() {
    let fixture = Fixture::running();
    let mut call = tool("q", "Which currency?");
    call["_meta"] = json!({"toolName": "AskUserQuestion"});
    fixture.update(call);
    fixture.event(questions(3, THREAD));
    assert_eq!(
        fixture.snapshot().len(),
        2,
        "its tool call is not shown too"
    );

    // One answer can be picked, so the next question is shown.
    assert!(fixture.data.on_text("2"));
    // More can be picked here, and a second time takes it back.
    for digit in ["3", "1", "2", "2"] {
        assert!(fixture.data.on_text(digit));
    }
    assert!(!fixture.data.on_text("4"));
    fixture.input.set("Ostrava".into());
    assert!(fixture.data.on_enter(false));
    assert_eq!(fixture.input.get(), "");
    assert!(fixture.backend.answers().is_empty(), "nothing is sent yet");
    assert!(fixture.data.on_enter(false));
    let answers = json!({"answers": {
        "Which currency?": "EUR", "Which shops?": "Praha, Plzeň, Ostrava",
    }});
    assert_eq!(fixture.backend.answers(), [(3, answers)]);
    let EntrySnapshot::Question {
        answers, pending, ..
    } = &fixture.snapshot()[1]
    else {
        panic!("a question");
    };
    assert!(!pending);
    assert_eq!(answers.as_ref().unwrap().len(), 2);
    assert_eq!(fixture.snapshot().len(), 2, "the words were no message");
}

#[test]
fn enter_goes_to_the_question_without_an_answer() {
    let fixture = Fixture::running();
    fixture.event(questions(3, THREAD));
    fixture.input.set("Bitcoin".into());
    fixture.data.on_enter(false);
    fixture.data.on_enter(false);
    assert!(fixture.backend.answers().is_empty(), "the second is open");
    fixture.data.on_text("1");
    fixture.data.on_enter(false);
    let answers = json!({"answers": {
        "Which currency?": "Bitcoin", "Which shops?": "Praha",
    }});
    assert_eq!(fixture.backend.answers(), [(3, answers)]);
}

#[test]
fn a_question_for_nobody_is_answered_as_cancelled() {
    let fixture = Fixture::ready();
    fixture.event(permission(1, "unknown", "t1", None));
    fixture.event(questions(2, "unknown"));
    let cancelled = json!({"outcome": "cancelled"});
    assert_eq!(
        fixture.backend.answers(),
        [(1, cancelled.clone()), (2, cancelled)]
    );
}

// -- several threads ---------------------------------------------------------

#[test]
fn threads_run_at_once_and_each_keeps_what_is_its() {
    let fixture = Fixture::running();
    let first = fixture.thread();
    fixture.input.set("draft of the first".into());

    fixture.data.new_thread();
    assert_eq!(fixture.input.get(), "");
    assert!(fixture.snapshot().is_empty());
    assert!(fixture.data.send("second"));
    fixture.backend.reply::<agent::New>(Ok(opened("s2")));
    fixture.event(update(THREAD, message("one")));
    fixture.event(update("s2", message("two")));
    fixture.event(permission(1, THREAD, "t1", None));
    assert_eq!(fixture.snapshot(), [user("second"), assistant("two", true)]);
    assert!(!fixture.data.on_text("1"), "the other thread asks");

    fixture.input.set("draft of the second".into());
    fixture.data.open_thread(Path::new(CWD), &THREAD.into());
    assert_eq!(fixture.input.get(), "draft of the first");
    assert_eq!(first.snapshot(), fixture.snapshot());
    assert_eq!(fixture.snapshot()[1], assistant("one", false));
    assert_eq!(fixture.thread().turn.get(), TurnState::Running);
    assert!(
        !fixture.backend.waiting().contains(&"agent/load"),
        "it is here"
    );
    // The answer to the first prompt is the first thread's.
    fixture.finish("end_turn");
    assert_eq!(fixture.thread().turn.get(), TurnState::Idle);
    fixture.data.open_thread(Path::new(CWD), &"s2".into());
    assert_eq!(fixture.input.get(), "draft of the second");
    assert_eq!(fixture.thread().turn.get(), TurnState::Running);
}

#[test]
fn what_comes_for_a_thread_before_its_id_is_kept() {
    let fixture = Fixture::new();
    fixture.data.start();
    fixture.event(update(
        THREAD,
        json!({"sessionUpdate": "usage_update", "used": 5, "size": 10}),
    ));
    fixture.backend.reply::<agent::New>(Ok(opened(THREAD)));
    assert_eq!(fixture.thread().usage.get().unwrap().used, 5);
}

#[test]
fn a_thread_that_was_not_used_is_closed_when_it_is_left() {
    let fixture = Fixture::ready();
    fixture.data.new_thread();
    assert!(
        fixture.backend.waiting().is_empty(),
        "it is a new one already"
    );
    fixture.data.open_thread(Path::new(CWD), &"old".into());
    let closed = fixture.backend.reply::<agent::Close>(Ok(Done {}));
    assert_eq!(closed.thread, THREAD.into());

    // One that is left before it is open is closed then.
    fixture.data.new_thread();
    fixture.data.start();
    fixture.data.open_thread(Path::new(CWD), &"old".into());
    fixture.backend.reply::<agent::New>(Ok(opened("late")));
    let closed = fixture.backend.reply::<agent::Close>(Ok(Done {}));
    assert_eq!(closed.thread, "late".into());
}

#[test]
fn a_stored_thread_is_loaded_with_its_history_and_its_agent_waits() {
    let fixture = Fixture::new();
    fixture.data.open_thread(Path::new(CWD), &"old".into());
    fixture.event(update("old", said_by_user("m1", "before")));
    fixture.event(update("old", message("an answer")));
    fixture.event(update("old", tool("t1", "ls")));
    assert!(fixture.snapshot().is_empty(), "shown when it is complete");
    // A message does not have to wait for that.
    assert!(fixture.data.send("go on"));
    let loaded = agent::Opened {
        thread: "old".into(),
        options: None,
    };
    let load = fixture.backend.reply::<agent::Load>(Ok(loaded));
    assert_eq!(load.start, Some(false));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 4, "{snapshot:#?}");
    assert_eq!(
        snapshot[..2],
        [user("before"), assistant("an answer", false)]
    );
    assert_eq!(snapshot[3], user("go on"));
    assert_eq!(fixture.thread().options.get(), None);

    fixture.event(told(
        "agent/options",
        json!({"thread": "old", "options": options()}),
    ));
    fixture.event(update("old", said_by_user("m2", "go on")));
    fixture.finish("end_turn");
    assert_eq!(fixture.thread().options.get(), Some(options()));
    assert_eq!(fixture.snapshot().len(), 4);
}

#[test]
fn a_stored_thread_whose_agent_does_not_start_can_be_tried_again() {
    let fixture = Fixture::new();
    fixture.data.open_thread(Path::new(CWD), &"old".into());
    let loaded = agent::Opened {
        thread: "old".into(),
        options: None,
    };
    fixture.backend.reply::<agent::Load>(Ok(loaded));
    assert!(fixture.data.send("go on"));
    let failed = RpcError::new(-32000, "Claude could not be started");
    fixture.backend.reply::<agent::Prompt>(Err(failed));
    assert_eq!(fixture.thread().phase.get(), ThreadPhase::Open);
    assert_eq!(fixture.thread().turn.get(), TurnState::Idle);
    let error = EntrySnapshot::Error("Claude could not be started".to_string());
    assert_eq!(fixture.snapshot(), [user("go on"), error]);

    assert!(fixture.data.send("again"));
    fixture.finish("end_turn");
    assert_eq!(fixture.snapshot().len(), 3);
}

#[test]
fn a_history_that_breaks_off_is_read_from_the_start_again() {
    let fixture = Fixture::new();
    fixture.data.open_thread(Path::new(CWD), &"old".into());
    fixture.event(update("old", said_by_user("m1", "before")));
    fixture
        .backend
        .reply::<agent::Load>(Err(connection_closed()));
    assert!(fixture.snapshot().is_empty());
    fixture.data.start();
    fixture.event(update("old", said_by_user("m1", "before")));
    fixture.event(update("old", message("an answer")));
    fixture.backend.reply::<agent::Load>(Ok(opened("old")));
    assert_eq!(
        fixture.snapshot(),
        [user("before"), assistant("an answer", false)]
    );
}

#[test]
fn a_thread_goes_on_after_the_bridge_has_ended() {
    let fixture = Fixture::running();
    fixture.update(message("half"));
    fixture.event(permission(1, THREAD, "t1", None));
    fixture
        .backend
        .reply::<agent::Prompt>(Err(connection_closed()));
    fixture.event(Event::Exited {
        message: "The bridge ended".to_string(),
    });
    assert_eq!(fixture.permission_state(), PermissionState::Cancelled);
    let lost = ThreadPhase::Lost {
        message: "The bridge ended".to_string(),
    };
    assert_eq!(fixture.thread().phase.get(), lost);
    assert_eq!(fixture.thread().turn.get(), TurnState::Idle);
    let before = fixture.snapshot();
    assert_eq!(before[1], assistant("half", false));
    assert!(matches!(before.last(), Some(EntrySnapshot::Error(_))));

    // The next message loads it again. The history is here already.
    assert!(fixture.data.send("go on"));
    fixture.update(said_by_user("m1", "hello"));
    fixture.update(message("half"));
    fixture.backend.reply::<agent::Load>(Ok(opened(THREAD)));
    let after = fixture.snapshot();
    assert_eq!(after[..before.len()], before);
    assert_eq!(after[before.len()..], [user("go on")]);
    fixture.finish("end_turn");
}

#[test]
fn a_thread_the_bridge_does_not_have_open_is_loaded_once() {
    let fixture = Fixture::running();
    let not_open = || RpcError::new(-32001, "This thread is not open");
    fixture.backend.reply::<agent::Prompt>(Err(not_open()));
    let loaded = agent::Opened {
        thread: THREAD.into(),
        options: None,
    };
    fixture.backend.reply::<agent::Load>(Ok(loaded));
    let again = fixture.backend.reply::<agent::Prompt>(Err(not_open()));
    assert_eq!(again.content, [ContentBlock::text("hello")]);
    assert!(fixture.backend.waiting().is_empty());
    assert_eq!(fixture.thread().turn.get(), TurnState::Idle);
    assert_eq!(fixture.snapshot().len(), 2);
}

// -- the list ----------------------------------------------------------------

#[test]
fn the_threads_of_any_project_are_listed_by_pages() {
    let fixture = Fixture::new();
    let elsewhere = Path::new("/work/other");
    let titles = |cwd: &Path| {
        let threads = fixture.data.threads_of(cwd);
        threads
            .into_iter()
            .map(|info| info.thread.title)
            .collect::<Vec<_>>()
    };
    fixture.data.list_threads(elsewhere, false);
    fixture.data.list_threads(elsewhere, false);
    let page = agent::ThreadList {
        threads: vec![
            listed("b", "newer", "2026-07-02"),
            listed("a", "older", "2026-07-01"),
        ],
        next_cursor: Some("2".to_string()),
    };
    let request = fixture.backend.reply::<agent::Threads>(Ok(page));
    assert_eq!(request.cwd, elsewhere);
    assert!(fixture.backend.waiting().is_empty(), "asked once");
    fixture.data.list_threads(elsewhere, true);
    let page = agent::ThreadList {
        threads: vec![
            listed("a", "older", "2026-07-01"),
            listed("c", "oldest", "2026-06-01"),
        ],
        next_cursor: None,
    };
    let request = fixture.backend.reply::<agent::Threads>(Ok(page));
    assert_eq!(request.cursor.as_deref(), Some("2"));
    assert_eq!(titles(elsewhere), ["newer", "older", "oldest"]);
    assert!(titles(Path::new(CWD)).is_empty());

    // A thread that works comes to the front, one that is new is added.
    fixture.event(status("c", "working", None));
    fixture.event(status("c", "idle", Some("oldest, renamed")));
    fixture.event(status("new", "working", Some("brand new")));
    fixture.event(status("blank", "idle", None));
    assert_eq!(titles(elsewhere)[2], "older");
    assert_eq!(titles(Path::new(CWD)), ["brand new"]);

    fixture
        .data
        .rename_thread(elsewhere, &"a".into(), " better ");
    let rename = fixture.backend.reply::<agent::Rename>(Ok(Done {}));
    assert_eq!(rename.title, "better");
    assert!(titles(elsewhere).contains(&"better".to_string()));
    fixture.data.archive_thread(elsewhere, &"a".into());
    fixture.backend.reply::<agent::Archive>(Ok(Done {}));
    assert_eq!(titles(elsewhere).len(), 2);
}

#[test]
fn panels_that_share_the_threads_know_what_runs_in_the_others() {
    let threads = Threads::new(Scope::new());
    let one = Fixture::sharing(Some(threads));
    let other = Fixture::sharing(Some(threads));
    let cwd = Path::new(CWD);
    let page = || agent::ThreadList {
        threads: ["a", "b", "c"]
            .map(|id| listed(id, id, "2026-07-01"))
            .to_vec(),
        next_cursor: None,
    };
    let state = |id: &str| threads.info(cwd, &id.into()).unwrap().state();
    one.event(status("a", "waiting", Some("a")));
    other.event(status("b", "working", Some("b")));
    other.data.list_threads(cwd, false);
    other.backend.reply::<agent::Threads>(Ok(page()));
    assert_eq!(state("a"), ThreadState::Waiting, "the other cannot know");
    assert_eq!(state("b"), ThreadState::Working);
    assert_eq!(threads.state(cwd), ThreadState::Waiting, "the worst");

    one.event(Event::Exited {
        message: "ended".to_string(),
    });
    assert_eq!(state("a"), ThreadState::Failed);
    assert_eq!(state("b"), ThreadState::Working, "its bridge runs");

    other.data.list_threads(cwd, false);
    assert!(threads.project(cwd).loading);
    other.data.closed();
    assert_eq!(state("b"), ThreadState::Idle);
    assert!(!threads.project(cwd).loading, "nobody will answer");
    one.data.list_threads(cwd, false);
    one.backend.reply::<agent::Threads>(Ok(page()));
    assert_eq!(threads.state(cwd), ThreadState::Idle);
}

#[test]
fn projects_are_listed_one_after_another_until_one_cannot_be() {
    let fixture = Fixture::new();
    let projects = ["/one", "/two", "/three"].map(Into::into);
    fixture.data.list_projects(projects.into());
    let page = agent::ThreadList {
        threads: Vec::new(),
        next_cursor: None,
    };
    assert_eq!(fixture.backend.waiting().len(), 1);
    let first = fixture.backend.reply::<agent::Threads>(Ok(page));
    assert_eq!(first.cwd, Path::new("/one"));
    let second = fixture
        .backend
        .reply::<agent::Threads>(Err(connection_closed()));
    assert_eq!(second.cwd, Path::new("/two"));
    assert!(fixture.backend.waiting().is_empty());
}

#[test]
fn a_turn_that_ends_unseen_makes_its_thread_unread() {
    let fixture = Fixture::running();
    let unread = || {
        let threads = fixture.data.threads_of(Path::new(CWD));
        threads.iter().any(|info| info.unread)
    };
    let turn = || {
        fixture.event(status(THREAD, "working", Some("hello")));
        fixture.event(status(THREAD, "idle", Some("hello")));
    };
    turn();
    assert!(!unread(), "the user looks at it");

    fixture.data.shown.set(false);
    turn();
    assert!(unread());
    fixture.data.shown.set(true);
    assert!(!unread());

    fixture.finish("end_turn");
    fixture.data.new_thread();
    turn();
    assert!(unread());
    fixture.data.open_thread(Path::new(CWD), &THREAD.into());
    assert!(!unread());
}

#[test]
fn archiving_the_shown_thread_shows_a_new_one() {
    let fixture = Fixture::running();
    fixture.finish("end_turn");
    fixture.data.archive_thread(Path::new(CWD), &THREAD.into());
    fixture.backend.reply::<agent::Archive>(Ok(Done {}));
    assert!(fixture.snapshot().is_empty());
    assert_eq!(fixture.thread().phase.get(), ThreadPhase::New);
    assert!(
        fixture.backend.waiting().is_empty(),
        "archive has closed it"
    );
}

#[test]
fn the_thread_shown_last_is_told_and_shown_again() {
    let fixture = Fixture::ready();
    let last = || fixture.data.last.get();
    assert_eq!(last(), None, "nothing was said in it");
    assert!(fixture.data.send("hello"));
    fixture.event(status(THREAD, "working", Some("hello")));
    let hello = Some((THREAD.into(), "hello".to_string()));
    assert_eq!(last(), hello);
    fixture.finish("end_turn");
    fixture.data.new_thread();
    assert_eq!(last(), hello, "a new one is nothing to go back to");
    fixture.data.archive_thread(Path::new(CWD), &THREAD.into());
    fixture.backend.reply::<agent::Archive>(Ok(Done {}));
    assert_eq!(last(), None);

    let fixture = Fixture::new();
    fixture.data.restore("old".into(), "an old one".to_string());
    let thread = fixture.thread();
    assert_eq!(thread.title.get().as_deref(), Some("an old one"));
    assert_eq!(thread.phase.get(), ThreadPhase::Stored);
    assert!(fixture.backend.waiting().is_empty());
    fixture.data.focused();
    assert_eq!(fixture.backend.waiting(), ["agent/load"]);
}

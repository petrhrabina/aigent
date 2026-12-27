//! Tests of the panel model alone: scripted events in, transcript state out.
//! No views, no application, no agent process.

use std::{cell::RefCell, rc::Rc};

use acp::{
    ContentBlock, Event, ExitStatus, PermissionOptionId, PermissionOutcome,
    PermissionRequestId, PlanEntryStatus, PromptResponse, RpcError, SessionId,
    SessionUpdate, StopReason, ToolCallContent, ToolCallStatus, ToolKind,
};
use agent_ui::{
    AgentEvent, AgentPanelData, AgentPanelOptions, AgentRequest, AgentStart,
    ConnectionState, EntrySnapshot, FailedRequest, InputHandle, PermissionState,
    TurnState,
};
use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate};
use serde_json::{Value, json};

const CWD: &str = "/work/project";
const SESSION: &str = "s1";

/// A model whose backend records every request.
struct Fixture {
    data: AgentPanelData,
    requests: Rc<RefCell<Vec<AgentRequest>>>,
    scope: Scope,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.scope.dispose();
    }
}

impl Fixture {
    fn new() -> Self {
        let scope = Scope::new();
        let requests: Rc<RefCell<Vec<AgentRequest>>> = Rc::default();
        let sink = requests.clone();
        let data = AgentPanelData::new(
            scope,
            Rc::new(move |request| sink.borrow_mut().push(request)),
            AgentPanelOptions::new(CWD).immediate(),
        );
        Self {
            data,
            requests,
            scope,
        }
    }

    /// A model with a started agent and the session [`SESSION`].
    fn ready() -> Self {
        let fixture = Self::new();
        fixture.data.start();
        fixture.data.handle_events([
            AgentEvent::Started {
                agent_name: "Fake Agent".into(),
                protocol: 1,
            },
            session_created(SESSION),
        ]);
        fixture.take_requests();
        fixture
    }

    /// A ready model with a running turn.
    fn running() -> Self {
        let fixture = Self::ready();
        assert!(fixture.data.send("hello"));
        fixture.take_requests();
        fixture
    }

    fn take_requests(&self) -> Vec<AgentRequest> {
        std::mem::take(&mut self.requests.borrow_mut())
    }

    fn update(&self, update: Value) {
        self.data.handle_event(session_update(SESSION, update));
    }

    fn finish(&self, reason: &str) {
        self.data.handle_event(finished(SESSION, reason));
    }

    fn snapshot(&self) -> Vec<EntrySnapshot> {
        self.data.snapshot()
    }
}

fn session_created(session: &str) -> AgentEvent {
    AgentEvent::SessionCreated {
        session: session.into(),
        modes: None,
        config_options: Vec::new(),
    }
}

fn session_update(session: &str, update: Value) -> AgentEvent {
    AgentEvent::Acp(Event::SessionUpdate {
        session: session.into(),
        update: SessionUpdate::from_value(update),
        meta: None,
    })
}

fn message(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn thought(text: &str) -> Value {
    json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}})
}

fn finished(session: &str, reason: &str) -> AgentEvent {
    AgentEvent::Acp(Event::PromptFinished {
        session: session.into(),
        result: Ok(PromptResponse {
            stop_reason: StopReason::from(reason),
            usage: None,
            meta: None,
        }),
    })
}

fn failed(session: &str, error: RpcError) -> AgentEvent {
    AgentEvent::Acp(Event::PromptFinished {
        session: session.into(),
        result: Err(error),
    })
}

fn connection_closed() -> RpcError {
    RpcError::new(
        RpcError::CONNECTION_CLOSED,
        "connection to the agent is closed",
    )
}

fn permission(request: u64, session: &str, tool_call: &str) -> AgentEvent {
    let options = json!([
        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
    ]);
    AgentEvent::Acp(Event::PermissionRequest {
        request_id: PermissionRequestId(request),
        session: session.into(),
        tool_call: serde_json::from_value(
            json!({"toolCallId": tool_call, "title": "Run rm"}),
        )
        .unwrap(),
        options: serde_json::from_value(options).unwrap(),
        meta: None,
    })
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

#[test]
fn start_goes_through_starting_to_ready() {
    let fixture = Fixture::new();
    let data = &fixture.data;
    assert_eq!(data.connection.get(), ConnectionState::Idle);
    assert!(!data.can_send());

    data.start();
    assert_eq!(data.connection.get(), ConnectionState::Starting);
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::Start(AgentStart::new(CWD))]
    );
    // A second start while starting does nothing.
    data.start();
    assert!(fixture.take_requests().is_empty());

    data.handle_event(AgentEvent::Started {
        agent_name: "Fake Agent".into(),
        protocol: 1,
    });
    assert_eq!(data.connection.get(), ConnectionState::Starting);
    assert_eq!(data.agent_name.get().as_deref(), Some("Fake Agent"));
    assert_eq!(data.protocol.get(), Some(1));
    assert!(!data.can_send());

    data.handle_event(AgentEvent::SessionCreated {
        session: SESSION.into(),
        modes: serde_json::from_value(json!({
            "currentModeId": "default",
            "availableModes": [{"id": "default", "name": "Default"}],
        }))
        .unwrap(),
        config_options: vec![json!({"id": "model"})],
    });
    assert_eq!(data.connection.get(), ConnectionState::Ready);
    assert_eq!(data.session.get(), Some(SessionId::new(SESSION)));
    assert_eq!(
        data.modes.get().unwrap().current_mode_id.as_str(),
        "default"
    );
    assert_eq!(data.config_options.get(), [json!({"id": "model"})]);
    assert!(data.can_send());
}

#[test]
fn send_adds_the_user_message_and_starts_a_turn() {
    let fixture = Fixture::ready();
    let data = &fixture.data;
    assert!(!data.send("   \n"), "blank text is not sent");
    assert!(fixture.take_requests().is_empty());

    assert!(data.send("  hello agent\n"));
    assert_eq!(data.turn.get(), TurnState::Running);
    assert_eq!(fixture.snapshot(), [user("hello agent")]);
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::Prompt {
            session: SESSION.into(),
            content: vec![ContentBlock::text("hello agent")],
        }]
    );

    // No queueing: a second prompt during the turn is refused.
    assert!(!data.can_send());
    assert!(!data.send("again"));
    assert!(fixture.take_requests().is_empty());
    assert_eq!(fixture.snapshot().len(), 1);
}

#[test]
fn send_is_refused_when_the_agent_is_not_ready() {
    let fixture = Fixture::new();
    assert!(!fixture.data.send("hello"));
    fixture.data.start();
    assert!(!fixture.data.send("hello"));
    assert_eq!(fixture.take_requests().len(), 1, "only the start request");
    assert!(fixture.snapshot().is_empty());
}

#[test]
fn chunks_are_coalesced_into_one_message() {
    let fixture = Fixture::running();
    for text in ["Hello", " ", "world"] {
        fixture.update(message(text));
    }
    assert_eq!(
        fixture.snapshot(),
        [user("hello"), assistant("Hello world", true)]
    );
    let entries = fixture.data.entries.get();
    let first_id = entries[1].id;

    fixture.update(message("!"));
    let entries = fixture.data.entries.get();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].id, first_id, "the entry keeps its key");

    fixture.finish("end_turn");
    assert_eq!(
        fixture.snapshot(),
        [user("hello"), assistant("Hello world!", false)]
    );
    assert_eq!(fixture.data.turn.get(), TurnState::Idle);
    assert!(fixture.data.can_send());
}

#[test]
fn a_new_message_id_starts_a_new_message() {
    let fixture = Fixture::running();
    let chunk = |id: &str, text: &str| {
        json!({
            "sessionUpdate": "agent_message_chunk",
            "messageId": id,
            "content": {"type": "text", "text": text},
        })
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
fn thought_comes_before_the_message_and_collapses_when_done() {
    let fixture = Fixture::running();
    fixture.update(thought("let me "));
    fixture.update(thought("think"));
    assert_eq!(
        fixture.snapshot()[1],
        EntrySnapshot::Thought {
            text: "let me think".into(),
            streaming: true,
            collapsed: false,
        }
    );

    fixture.update(message("Answer"));
    assert_eq!(
        fixture.snapshot(),
        [
            user("hello"),
            EntrySnapshot::Thought {
                text: "let me think".into(),
                streaming: false,
                collapsed: true,
            },
            assistant("Answer", true),
        ]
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
    fixture.update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "status": "in_progress",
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
            {"type": "terminal", "terminalId": "term1"},
        ],
    }));

    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 4, "{snapshot:#?}");
    assert_eq!(snapshot[1], assistant("Running it.", false));
    let EntrySnapshot::ToolCall { call, permission } = &snapshot[2] else {
        panic!("not a tool call: {:?}", snapshot[2]);
    };
    assert_eq!(call.tool_call_id.as_str(), "t1");
    assert_eq!(call.title, "Ran tests");
    assert_eq!(call.kind, ToolKind::Execute);
    assert_eq!(call.status, ToolCallStatus::Completed);
    assert_eq!(call.locations.len(), 1);
    assert_eq!(call.locations[0].line, Some(7));
    assert!(matches!(call.content[0], ToolCallContent::Content(_)));
    assert!(matches!(call.content[1], ToolCallContent::Diff(_)));
    assert!(matches!(call.content[2], ToolCallContent::Terminal(_)));
    assert_eq!(*permission, None);
    // The update of the card did not interrupt the message after it.
    assert_eq!(snapshot[3], assistant("Still going.", true));
}

#[test]
fn an_update_for_an_unannounced_tool_call_creates_the_card() {
    let fixture = Fixture::running();
    fixture.update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t9",
        "title": "Late",
        "status": "failed",
    }));
    let EntrySnapshot::ToolCall { call, .. } = &fixture.snapshot()[1] else {
        panic!("not a tool call");
    };
    assert_eq!(call.title, "Late");
    assert_eq!(call.status, ToolCallStatus::Failed);
}

#[test]
fn permission_request_is_answered_once() {
    let fixture = Fixture::running();
    fixture.update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "t1",
        "title": "Remove files",
        "kind": "execute",
    }));
    fixture.data.handle_event(permission(4, SESSION, "t1"));

    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 2, "the request is shown on its tool call");
    let EntrySnapshot::ToolCall { call, permission } = &snapshot[1] else {
        panic!("not a tool call");
    };
    assert_eq!(call.title, "Run rm", "the request's tool call is merged");
    let request = permission.as_ref().expect("a permission request");
    assert_eq!(request.request_id, PermissionRequestId(4));
    assert_eq!(request.state, PermissionState::Pending);
    assert_eq!(
        request
            .options
            .iter()
            .map(|option| option.name.as_str())
            .collect::<Vec<_>>(),
        ["Allow", "Reject"]
    );

    assert!(
        !fixture
            .data
            .respond_permission(PermissionRequestId(4), "no-such-option".into()),
    );
    assert!(
        !fixture
            .data
            .respond_permission(PermissionRequestId(99), "allow".into()),
    );
    assert!(fixture.take_requests().is_empty());

    assert!(
        fixture
            .data
            .respond_permission(PermissionRequestId(4), "allow".into())
    );
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::RespondPermission {
            request_id: PermissionRequestId(4),
            outcome: PermissionOutcome::selected("allow"),
        }]
    );
    let EntrySnapshot::ToolCall { permission, .. } = &fixture.snapshot()[1] else {
        panic!("not a tool call");
    };
    let request = permission.as_ref().unwrap();
    assert_eq!(
        request.state,
        PermissionState::Selected(PermissionOptionId::new("allow"))
    );
    assert_eq!(request.selected_option().unwrap().name, "Allow");

    // Answering twice does nothing.
    assert!(
        !fixture
            .data
            .respond_permission(PermissionRequestId(4), "reject".into())
    );
    assert!(fixture.take_requests().is_empty());
}

#[test]
fn a_permission_request_creates_its_card_when_needed() {
    let fixture = Fixture::running();
    fixture.data.handle_event(permission(1, SESSION, "t7"));
    let EntrySnapshot::ToolCall { call, permission } = &fixture.snapshot()[1] else {
        panic!("not a tool call");
    };
    assert_eq!(call.tool_call_id.as_str(), "t7");
    assert_eq!(call.title, "Run rm");
    assert!(permission.is_some());
}

#[test]
fn cancel_dismisses_pending_permission_requests() {
    let fixture = Fixture::running();
    fixture.data.handle_event(permission(1, SESSION, "t1"));

    fixture.data.cancel();
    assert!(fixture.data.cancelling.get());
    assert_eq!(fixture.data.turn.get(), TurnState::Running);
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::Cancel {
            session: SESSION.into()
        }]
    );
    let EntrySnapshot::ToolCall { permission, .. } = &fixture.snapshot()[1] else {
        panic!("not a tool call");
    };
    assert_eq!(
        permission.as_ref().unwrap().state,
        PermissionState::Cancelled
    );
    assert!(
        !fixture
            .data
            .respond_permission(PermissionRequestId(1), "allow".into()),
        "a dismissed request cannot be answered"
    );

    fixture.finish("cancelled");
    assert!(!fixture.data.cancelling.get());
    assert_eq!(fixture.data.turn.get(), TurnState::Idle);
    assert_eq!(
        fixture.snapshot().last(),
        Some(&EntrySnapshot::TurnEnd(StopReason::Cancelled))
    );
}

#[test]
fn a_turn_that_ends_dismisses_unanswered_permission_requests() {
    let fixture = Fixture::running();
    fixture.data.handle_event(permission(1, SESSION, "t1"));
    fixture.finish("end_turn");
    let EntrySnapshot::ToolCall { permission, .. } = &fixture.snapshot()[1] else {
        panic!("not a tool call");
    };
    assert_eq!(
        permission.as_ref().unwrap().state,
        PermissionState::Cancelled
    );
}

#[test]
fn cancel_and_escape_do_nothing_without_a_turn() {
    let fixture = Fixture::ready();
    fixture.data.cancel();
    assert!(!fixture.data.on_escape());
    assert!(fixture.take_requests().is_empty());
    assert!(!fixture.data.cancelling.get());
}

#[test]
fn a_later_plan_replaces_the_plan_of_the_turn() {
    let fixture = Fixture::running();
    let plan = |first: &str| {
        json!({
            "sessionUpdate": "plan",
            "entries": [
                {"content": "Read the code", "priority": "high", "status": first},
                {"content": "Fix the bug", "priority": "medium", "status": "pending"},
            ],
        })
    };
    fixture.update(plan("in_progress"));
    fixture.update(message("working"));
    fixture.update(plan("completed"));

    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");
    let EntrySnapshot::Plan(entries) = &snapshot[1] else {
        panic!("not a plan");
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].status, PlanEntryStatus::Completed);
    assert_eq!(entries[0].content, "Read the code");

    // The next turn gets a plan entry of its own.
    fixture.finish("end_turn");
    assert!(fixture.data.send("next"));
    fixture.update(plan("pending"));
    let snapshot = fixture.snapshot();
    assert!(matches!(snapshot[1], EntrySnapshot::Plan(_)));
    let EntrySnapshot::Plan(entries) = &snapshot[4] else {
        panic!("not a plan: {snapshot:#?}");
    };
    assert_eq!(entries[0].status, PlanEntryStatus::Pending);
}

#[test]
fn every_stop_reason_but_end_turn_leaves_a_marker() {
    for (reason, expected) in [
        ("end_turn", None),
        ("max_tokens", Some(StopReason::MaxTokens)),
        ("max_turn_requests", Some(StopReason::MaxTurnRequests)),
        ("refusal", Some(StopReason::Refusal)),
        ("cancelled", Some(StopReason::Cancelled)),
        ("exploded", Some(StopReason::Other("exploded".into()))),
    ] {
        let fixture = Fixture::running();
        fixture.update(message("partial"));
        fixture.finish(reason);
        let mut wanted = vec![user("hello"), assistant("partial", false)];
        wanted.extend(expected.map(EntrySnapshot::TurnEnd));
        assert_eq!(fixture.snapshot(), wanted, "stop reason {reason}");
        assert_eq!(fixture.data.turn.get(), TurnState::Idle);
        assert!(fixture.data.can_send());
    }
}

#[test]
fn a_failed_prompt_shows_an_error_and_ends_the_turn() {
    let fixture = Fixture::running();
    fixture
        .data
        .handle_event(failed(SESSION, RpcError::new(-32603, "scripted failure")));
    let snapshot = fixture.snapshot();
    let EntrySnapshot::Error(message) = &snapshot[1] else {
        panic!("not an error: {snapshot:#?}");
    };
    assert!(message.contains("scripted failure"), "{message}");
    assert_eq!(fixture.data.turn.get(), TurnState::Idle);
    assert_eq!(fixture.data.connection.get(), ConnectionState::Ready);

    assert!(fixture.data.send("again"));
    fixture.data.handle_event(failed(
        SESSION,
        RpcError::new(RpcError::AUTH_REQUIRED, "Authentication required"),
    ));
    let EntrySnapshot::Error(message) = fixture.snapshot().pop().unwrap() else {
        panic!("not an error");
    };
    assert!(message.contains("authentication"), "{message}");
}

#[test]
fn a_prompt_that_could_not_be_sent_ends_the_turn() {
    let fixture = Fixture::running();
    fixture.data.handle_event(AgentEvent::RequestFailed {
        request: FailedRequest::Prompt {
            session: SESSION.into(),
        },
        message: "connection to the agent is closed".into(),
    });
    assert_eq!(fixture.data.turn.get(), TurnState::Idle);
    assert!(matches!(
        fixture.snapshot().last(),
        Some(EntrySnapshot::Error(_))
    ));
}

#[test]
fn an_unexpected_exit_in_a_turn_is_an_error() {
    let fixture = Fixture::running();
    fixture.update(message("half an ans"));
    fixture.data.handle_event(permission(1, SESSION, "t1"));
    fixture.data.handle_events([
        failed(SESSION, connection_closed()),
        AgentEvent::Acp(Event::Exited {
            status: Some(ExitStatus {
                code: Some(3),
                signal: None,
            }),
            expected: false,
        }),
    ]);

    assert_eq!(
        fixture.data.connection.get(),
        ConnectionState::Exited {
            expected: false,
            status: Some(ExitStatus {
                code: Some(3),
                signal: None
            }),
        }
    );
    assert_eq!(fixture.data.turn.get(), TurnState::Idle);
    assert_eq!(fixture.data.session.get(), None);
    assert!(!fixture.data.can_send());
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot[1], assistant("half an ans", false));
    let EntrySnapshot::ToolCall { permission, .. } = &snapshot[2] else {
        panic!("not a tool call");
    };
    assert_eq!(
        permission.as_ref().unwrap().state,
        PermissionState::Cancelled
    );
    assert!(
        matches!(snapshot[3], EntrySnapshot::Error(_)),
        "{snapshot:#?}"
    );

    // The transcript stays readable until the agent is started again.
    fixture.data.start();
    assert_eq!(fixture.data.connection.get(), ConnectionState::Starting);
    assert!(fixture.snapshot().is_empty());
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::Start(AgentStart::new(CWD))]
    );
}

#[test]
fn a_requested_stop_is_an_expected_exit() {
    let fixture = Fixture::running();
    fixture.data.stop();
    assert_eq!(fixture.take_requests(), [AgentRequest::Stop]);
    fixture.data.handle_events([
        failed(SESSION, connection_closed()),
        AgentEvent::Acp(Event::Exited {
            status: None,
            expected: true,
        }),
    ]);
    assert_eq!(
        fixture.data.connection.get(),
        ConnectionState::Exited {
            expected: true,
            status: None
        }
    );
    assert_eq!(
        fixture.snapshot(),
        [user("hello"), EntrySnapshot::TurnEnd(StopReason::Cancelled)],
        "a stop the user asked for is not an error"
    );

    // Stopping a stopped agent does nothing.
    fixture.data.stop();
    assert!(fixture.take_requests().is_empty());
}

#[test]
fn a_failed_start_can_be_retried() {
    let fixture = Fixture::new();
    fixture.data.start();
    fixture.take_requests();
    fixture.data.handle_event(AgentEvent::StartFailed {
        message: "could not start agent `nope`: No such file".into(),
    });
    assert_eq!(
        fixture.data.connection.get(),
        ConnectionState::Failed {
            message: "could not start agent `nope`: No such file".into()
        }
    );
    assert!(!fixture.data.can_send());

    // The exit that follows a failed initialize keeps the failure visible.
    fixture.data.handle_event(AgentEvent::Acp(Event::Exited {
        status: None,
        expected: true,
    }));
    assert!(matches!(
        fixture.data.connection.get(),
        ConnectionState::Failed { .. }
    ));

    fixture.data.start();
    assert_eq!(fixture.data.connection.get(), ConnectionState::Starting);
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::Start(AgentStart::new(CWD))]
    );
}

#[test]
fn events_of_another_session_are_ignored() {
    let fixture = Fixture::running();
    fixture
        .data
        .handle_event(session_update("other", message("not for us")));
    fixture.data.handle_event(finished("other", "end_turn"));
    assert_eq!(fixture.snapshot(), [user("hello")]);
    assert_eq!(fixture.data.turn.get(), TurnState::Running);

    // Its permission request is turned down so that agent does not wait.
    fixture.data.handle_event(permission(8, "other", "t1"));
    assert_eq!(fixture.snapshot(), [user("hello")]);
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::RespondPermission {
            request_id: PermissionRequestId(8),
            outcome: PermissionOutcome::Cancelled,
        }]
    );
}

#[test]
fn new_thread_resets_the_transcript_and_the_session() {
    let fixture = Fixture::running();
    fixture.update(message("old answer"));
    fixture
        .update(json!({"sessionUpdate": "usage_update", "used": 10, "size": 100}));
    assert!(fixture.data.usage.get().is_some());

    fixture.data.new_thread();
    assert_eq!(
        fixture.take_requests(),
        [
            AgentRequest::Cancel {
                session: SESSION.into()
            },
            AgentRequest::NewSession,
        ],
        "the running turn is cancelled first"
    );
    assert!(fixture.snapshot().is_empty());
    assert_eq!(fixture.data.session.get(), None);
    assert_eq!(fixture.data.turn.get(), TurnState::Idle);
    assert_eq!(fixture.data.usage.get(), None);
    assert_eq!(fixture.data.connection.get(), ConnectionState::Ready);
    assert!(!fixture.data.can_send(), "no session yet");

    // The end of the old turn, and updates of the new session that arrive
    // before the session is announced.
    fixture.data.handle_event(finished(SESSION, "cancelled"));
    fixture.data.handle_event(session_update(
        "s2",
        json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [{"name": "help", "description": "Help"}],
        }),
    ));
    assert!(fixture.snapshot().is_empty());
    assert!(fixture.data.commands.get().is_empty());

    fixture.data.handle_event(session_created("s2"));
    assert_eq!(fixture.data.session.get(), Some(SessionId::new("s2")));
    assert!(fixture.snapshot().is_empty(), "the old turn end is dropped");
    assert_eq!(fixture.data.commands.get()[0].name, "help");
    assert!(fixture.data.can_send());

    // Late events of the old session stay out.
    fixture.update(message("ghost"));
    assert!(fixture.snapshot().is_empty());

    assert!(fixture.data.send("fresh"));
    fixture
        .data
        .handle_event(session_update("s2", message("new answer")));
    assert_eq!(
        fixture.snapshot(),
        [user("fresh"), assistant("new answer", true)]
    );
}

#[test]
fn new_thread_needs_a_running_agent() {
    let fixture = Fixture::new();
    fixture.data.new_thread();
    assert!(fixture.take_requests().is_empty());
}

#[test]
fn a_failed_new_session_is_reported() {
    let fixture = Fixture::ready();
    fixture.data.new_thread();
    fixture.data.handle_event(AgentEvent::RequestFailed {
        request: FailedRequest::NewSession,
        message: "boom".into(),
    });
    let snapshot = fixture.snapshot();
    assert!(
        matches!(&snapshot[..], [EntrySnapshot::Error(message)] if message.contains("boom")),
        "{snapshot:#?}"
    );
    assert!(!fixture.data.can_send());
}

#[test]
fn session_metadata_is_kept() {
    let fixture = Fixture::ready();
    fixture.update(
        json!({"sessionUpdate": "usage_update", "used": 12000, "size": 200000}),
    );
    fixture.update(json!({
        "sessionUpdate": "available_commands_update",
        "availableCommands": [
            {"name": "compact", "description": "Compact"},
            {"name": "context", "description": "Context"},
        ],
    }));
    fixture.update(
        json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"}),
    );
    fixture.update(json!({
        "sessionUpdate": "config_option_update",
        "configOptions": [{"id": "effort"}],
    }));
    fixture.update(
        json!({"sessionUpdate": "session_info_update", "title": "Fix the bug"}),
    );

    let data = &fixture.data;
    let usage = data.usage.get().unwrap();
    assert_eq!((usage.used, usage.size), (12000, 200000));
    assert_eq!(agent_ui::usage_text(&usage), "12k / 200k (6%)");
    assert_eq!(
        data.commands
            .get()
            .iter()
            .map(|command| command.name.clone())
            .collect::<Vec<_>>(),
        ["compact", "context"]
    );
    assert_eq!(data.modes.get().unwrap().current_mode_id.as_str(), "plan");
    assert_eq!(data.config_options.get(), [json!({"id": "effort"})]);
    assert_eq!(data.session_title.get().as_deref(), Some("Fix the bug"));
    assert!(
        fixture.snapshot().is_empty(),
        "none of it is in the transcript"
    );
}

#[test]
fn unknown_updates_notifications_and_stderr_stay_out_of_the_transcript() {
    let scope = Scope::new();
    let mut options = AgentPanelOptions::new(CWD).immediate();
    options.stderr_capacity = 3;
    let data = AgentPanelData::new(scope, Rc::new(|_: AgentRequest| {}), options);
    data.start();
    data.handle_event(session_created(SESSION));

    data.handle_event(session_update(
        SESSION,
        json!({"sessionUpdate": "frobnicate", "x": 1}),
    ));
    data.handle_event(AgentEvent::Acp(Event::Notification {
        method: "_auth/status_update".into(),
        params: json!({"ok": true}),
    }));
    for line in 0..5 {
        data.handle_event(AgentEvent::Acp(Event::Stderr(format!("line {line}"))));
    }
    assert!(data.snapshot().is_empty());
    assert_eq!(data.stderr_lines(), ["line 2", "line 3", "line 4"]);
    assert_eq!(data.connection.get(), ConnectionState::Ready);
    scope.dispose();
}

#[test]
fn replayed_user_chunks_become_a_user_message() {
    let fixture = Fixture::ready();
    let chunk = |text: &str| json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": text}});
    fixture.update(chunk("earlier "));
    fixture.update(chunk("question"));
    fixture.update(message("earlier answer"));
    assert_eq!(
        fixture.snapshot(),
        [user("earlier question"), assistant("earlier answer", true)]
    );
}

#[test]
fn enter_submits_the_input_and_escape_cancels() {
    let fixture = Fixture::ready();
    let data = &fixture.data;
    assert!(!data.submit(), "no input installed yet");

    let text = RwSignal::new("first line".to_string());
    data.set_input(InputHandle::from_signal(text));

    assert!(!data.on_enter(true), "Shift+Enter is left to the input");
    assert_eq!(text.get(), "first line");
    assert!(fixture.take_requests().is_empty());

    assert!(data.on_enter(false));
    assert_eq!(text.get(), "", "the input is cleared");
    assert_eq!(fixture.snapshot(), [user("first line")]);
    assert_eq!(fixture.take_requests().len(), 1);

    // During the turn Enter is consumed but sends nothing and keeps the text.
    text.set("typed ahead".into());
    assert!(data.on_enter(false));
    assert_eq!(text.get(), "typed ahead");
    assert!(fixture.take_requests().is_empty());

    assert!(data.on_escape());
    assert_eq!(
        fixture.take_requests(),
        [AgentRequest::Cancel {
            session: SESSION.into()
        }]
    );
    fixture.finish("cancelled");
    assert!(!data.on_escape());
}

#[test]
fn events_and_requests_survive_serialization() {
    let events = [
        AgentEvent::Started {
            agent_name: "Fake Agent".into(),
            protocol: 1,
        },
        session_created(SESSION),
        AgentEvent::StartFailed {
            message: "no".into(),
        },
        AgentEvent::RequestFailed {
            request: FailedRequest::RespondPermission {
                request_id: PermissionRequestId(3),
            },
            message: "gone".into(),
        },
        session_update(SESSION, message("hi")),
        permission(1, SESSION, "t1"),
        finished(SESSION, "end_turn"),
        failed(SESSION, connection_closed()),
        AgentEvent::Acp(Event::Exited {
            status: Some(ExitStatus {
                code: None,
                signal: Some(9),
            }),
            expected: false,
        }),
    ];
    for event in events {
        let text = serde_json::to_string(&event).unwrap();
        let back: AgentEvent = serde_json::from_str(&text).unwrap();
        assert_eq!(back, event, "{text}");
    }

    let requests = [
        AgentRequest::Start(AgentStart::new(CWD)),
        AgentRequest::NewSession,
        AgentRequest::Prompt {
            session: SESSION.into(),
            content: vec![ContentBlock::text("hello")],
        },
        AgentRequest::Cancel {
            session: SESSION.into(),
        },
        AgentRequest::RespondPermission {
            request_id: PermissionRequestId(2),
            outcome: PermissionOutcome::selected("allow"),
        },
        AgentRequest::Stop,
    ];
    for request in requests {
        let text = serde_json::to_string(&request).unwrap();
        let back: AgentRequest = serde_json::from_str(&text).unwrap();
        assert_eq!(back, request, "{text}");
    }
}

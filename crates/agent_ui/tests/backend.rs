//! The model driven by [`LocalBackend`] and the scriptable fake agent: real
//! processes, real pipes, no views.
//!
//! Nothing here sleeps: each test applies events as they arrive until the
//! model is in the state it waits for, with a generous upper bound.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use acp::{
    AgentCommand, ConnectionOptions, ExitStatus, PermissionOptionId, StopReason,
    ToolCallContent, ToolCallStatus,
};
use agent_ui::{
    AgentBackend, AgentEvent, AgentPanelData, AgentPanelOptions, ConnectionState,
    EntrySnapshot, LocalBackend, LocalBackendOptions, PermissionRequest,
    PermissionState, TurnState,
};
use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use floem::reactive::{Scope, SignalGet};

/// Upper bound for anything that should happen "immediately". Never reached
/// when the tests pass.
const TIMEOUT: Duration = Duration::from_secs(30);

fn fake_agent() -> AgentCommand {
    AgentCommand::new(env!("CARGO_BIN_EXE_agent_ui_fake_agent"))
}

/// A model wired to a [`LocalBackend`]; events are applied by [`Live::until`].
struct Live {
    data: AgentPanelData,
    events: Receiver<AgentEvent>,
    seen: Vec<AgentEvent>,
    scope: Scope,
}

impl Drop for Live {
    fn drop(&mut self) {
        // Dropping the model drops the last backend handle, which shuts the
        // agent down.
        self.scope.dispose();
    }
}

impl Live {
    fn new(command: AgentCommand) -> Self {
        let (sender, events) = unbounded();
        let options = LocalBackendOptions {
            connection: ConnectionOptions {
                shutdown_grace: Duration::from_millis(200),
                ..ConnectionOptions::default()
            },
            ..LocalBackendOptions::default()
        };
        let backend = LocalBackend::spawn_with(command, options, move |event| {
            // The test is over when the receiver is gone.
            let _ = sender.send(event);
        })
        .expect("backend thread");
        let scope = Scope::new();
        let data = AgentPanelData::new(
            scope,
            Rc::new(move |request| backend.send(request)),
            AgentPanelOptions::new(std::env::temp_dir()).immediate(),
        );
        Self {
            data,
            events,
            seen: Vec::new(),
            scope,
        }
    }

    /// A model whose agent has started and has a session.
    fn ready() -> Self {
        let mut live = Self::new(fake_agent());
        live.data.start();
        live.until("the agent is ready", |data| {
            data.connection.get() == ConnectionState::Ready
        });
        live
    }

    /// Applies events until `done` holds.
    fn until(&mut self, what: &str, done: impl Fn(&AgentPanelData) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(&self.data) {
            match self.events.recv_deadline(deadline) {
                Ok(event) => {
                    self.seen.push(event.clone());
                    self.data.handle_event(event);
                }
                Err(RecvTimeoutError::Timeout) => panic!(
                    "timed out waiting until {what}; state: {:?}; transcript: {:#?}",
                    self.data,
                    self.data.snapshot()
                ),
                Err(RecvTimeoutError::Disconnected) => panic!(
                    "the backend ended before {what}; transcript: {:#?}",
                    self.data.snapshot()
                ),
            }
        }
    }

    /// Sends a prompt and applies events until the turn has ended.
    fn turn(&mut self, prompt: &str) -> Vec<EntrySnapshot> {
        assert!(self.data.send(prompt), "could not send {prompt:?}");
        self.until("the turn has ended", |data| {
            data.turn.get() == TurnState::Idle
        });
        self.data.snapshot()
    }

    fn pending_permission(&self) -> Option<PermissionRequest> {
        self.data
            .snapshot()
            .into_iter()
            .find_map(|entry| match entry {
                EntrySnapshot::ToolCall {
                    permission: Some(request),
                    ..
                } if request.state == PermissionState::Pending => Some(request),
                _ => None,
            })
    }

    fn until_permission(&mut self) -> PermissionRequest {
        self.until("a permission request is pending", |data| {
            data.snapshot().iter().any(|entry| {
                matches!(
                    entry,
                    EntrySnapshot::ToolCall { permission: Some(request), .. }
                        if request.state == PermissionState::Pending
                )
            })
        });
        self.pending_permission().expect("a pending request")
    }
}

fn assistant_text(snapshot: &[EntrySnapshot]) -> String {
    snapshot
        .iter()
        .filter_map(|entry| match entry {
            EntrySnapshot::Assistant { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn happy_path() {
    let mut live = Live::ready();
    assert_eq!(
        live.data.agent_name.get().as_deref(),
        Some("Fake ACP Agent")
    );
    assert_eq!(live.data.protocol.get(), Some(1));
    assert_eq!(live.data.session.get().unwrap().as_str(), "fake-session-1");
    assert_eq!(live.data.modes.get().unwrap().available_modes.len(), 2);
    assert_eq!(live.data.config_options.get().len(), 1);

    let snapshot = live.turn("+thought:2 +chunks:3 +plan");
    assert_eq!(snapshot.len(), 4, "{snapshot:#?}");
    assert_eq!(
        snapshot[0],
        EntrySnapshot::User("+thought:2 +chunks:3 +plan".into())
    );
    assert_eq!(
        snapshot[1],
        EntrySnapshot::Thought {
            text: "thought 0thought 1".into(),
            streaming: false,
            collapsed: true,
        }
    );
    assert_eq!(
        snapshot[2],
        EntrySnapshot::Assistant {
            text: "chunk 0chunk 1chunk 2".into(),
            streaming: false,
        }
    );
    let EntrySnapshot::Plan(plan) = &snapshot[3] else {
        panic!("not a plan: {snapshot:#?}");
    };
    assert_eq!(plan.len(), 3);
    assert!(live.data.can_send());

    // A second turn in the same session; the default script echoes.
    let snapshot = live.turn("and again");
    assert_eq!(snapshot.len(), 6, "{snapshot:#?}");
    assert_eq!(
        snapshot[5],
        EntrySnapshot::Assistant {
            text: "You said: and again".into(),
            streaming: false,
        }
    );
}

#[test]
fn tool_calls_end_completed_or_failed() {
    let mut live = Live::ready();
    let snapshot = live.turn("+tool +tool_fail");
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");

    let EntrySnapshot::ToolCall { call, permission } = &snapshot[1] else {
        panic!("not a tool call");
    };
    assert_eq!(call.title, "Edit /tmp/demo.txt");
    assert_eq!(call.status, ToolCallStatus::Completed);
    assert_eq!(call.locations[0].line, Some(1));
    assert!(matches!(call.content[0], ToolCallContent::Content(_)));
    let ToolCallContent::Diff(diff) = &call.content[1] else {
        panic!("not a diff");
    };
    assert_eq!(diff.old_text.as_deref(), Some("old\n"));
    assert_eq!(diff.new_text, "new\n");
    assert!(permission.is_none());

    let EntrySnapshot::ToolCall { call, .. } = &snapshot[2] else {
        panic!("not a tool call");
    };
    assert_eq!(call.status, ToolCallStatus::Failed);
    assert_eq!(call.tool_call_id.as_str(), "tool-2");
}

#[test]
fn permission_allowed() {
    let mut live = Live::ready();
    assert!(live.data.send("+permission"));
    let request = live.until_permission();
    assert_eq!(
        request
            .options
            .iter()
            .map(|option| option.name.as_str())
            .collect::<Vec<_>>(),
        ["Allow", "Always allow", "Reject", "Never allow"]
    );
    assert_eq!(live.data.turn.get(), TurnState::Running);

    assert!(
        live.data
            .respond_permission(request.request_id, "allow".into())
    );
    live.until("the turn has ended", |data| {
        data.turn.get() == TurnState::Idle
    });
    let snapshot = live.data.snapshot();
    let EntrySnapshot::ToolCall { call, permission } = &snapshot[1] else {
        panic!("not a tool call: {snapshot:#?}");
    };
    assert_eq!(call.status, ToolCallStatus::Completed);
    assert_eq!(
        permission.as_ref().unwrap().state,
        PermissionState::Selected(PermissionOptionId::new("allow"))
    );
    let text = assistant_text(&snapshot);
    assert!(text.ends_with("permission:allow"), "{text}");
    assert!(
        !snapshot
            .iter()
            .any(|entry| matches!(entry, EntrySnapshot::TurnEnd(_))),
        "{snapshot:#?}"
    );
}

#[test]
fn permission_rejected() {
    let mut live = Live::ready();
    assert!(live.data.send("+permission +chunks:1"));
    let request = live.until_permission();
    assert!(
        live.data
            .respond_permission(request.request_id, "reject".into())
    );
    live.until("the turn has ended", |data| {
        data.turn.get() == TurnState::Idle
    });
    let snapshot = live.data.snapshot();
    let EntrySnapshot::ToolCall { call, permission } = &snapshot[1] else {
        panic!("not a tool call: {snapshot:#?}");
    };
    assert_eq!(call.status, ToolCallStatus::Failed);
    let request = permission.as_ref().unwrap();
    assert_eq!(request.selected_option().unwrap().name, "Reject");
    let text = assistant_text(&snapshot);
    assert!(text.ends_with("permission:rejectchunk 0"), "{text}");
}

#[test]
fn cancel_while_a_permission_request_is_pending() {
    let mut live = Live::ready();
    assert!(live.data.send("+permission +chunks:5"));
    live.until_permission();

    live.data.cancel();
    assert!(live.pending_permission().is_none(), "dismissed at once");
    live.until("the turn has ended", |data| {
        data.turn.get() == TurnState::Idle
    });
    let snapshot = live.data.snapshot();
    let EntrySnapshot::ToolCall { permission, .. } = &snapshot[1] else {
        panic!("not a tool call: {snapshot:#?}");
    };
    assert_eq!(
        permission.as_ref().unwrap().state,
        PermissionState::Cancelled
    );
    assert_eq!(
        snapshot.last(),
        Some(&EntrySnapshot::TurnEnd(StopReason::Cancelled))
    );
    assert!(!live.data.cancelling.get());
    assert!(live.data.can_send(), "the session is usable again");
}

#[test]
fn cancel_during_endless_streaming() {
    let mut live = Live::ready();
    assert!(live.data.send("+forever"));
    live.until("some text has streamed", |data| {
        assistant_text(&data.snapshot()).contains("tick 3")
    });
    assert_eq!(live.data.turn.get(), TurnState::Running);

    assert!(live.data.on_escape());
    assert!(live.data.cancelling.get());
    live.until("the turn has ended", |data| {
        data.turn.get() == TurnState::Idle
    });
    let snapshot = live.data.snapshot();
    assert_eq!(
        snapshot.len(),
        3,
        "one message, then the marker: {snapshot:#?}"
    );
    assert!(matches!(
        &snapshot[1],
        EntrySnapshot::Assistant { streaming: false, text } if text.starts_with("tick 0tick 1")
    ));
    assert_eq!(snapshot[2], EntrySnapshot::TurnEnd(StopReason::Cancelled));

    let snapshot = live.turn("+chunks:1");
    assert_eq!(
        snapshot.last(),
        Some(&EntrySnapshot::Assistant {
            text: "chunk 0".into(),
            streaming: false
        })
    );
}

#[test]
fn crash_in_the_middle_of_a_turn_and_restart() {
    let mut live = Live::ready();
    assert!(live.data.send("+chunks:2 +crash"));
    live.until("the agent has exited", |data| {
        matches!(data.connection.get(), ConnectionState::Exited { .. })
    });
    assert_eq!(
        live.data.connection.get(),
        ConnectionState::Exited {
            expected: false,
            status: Some(ExitStatus {
                code: Some(3),
                signal: None
            }),
        }
    );
    assert_eq!(live.data.turn.get(), TurnState::Idle);
    assert!(!live.data.can_send());
    let snapshot = live.data.snapshot();
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");
    assert_eq!(
        snapshot[1],
        EntrySnapshot::Assistant {
            text: "chunk 0chunk 1".into(),
            streaming: false
        }
    );
    assert!(matches!(snapshot[2], EntrySnapshot::Error(_)));
    assert!(!live.data.send("anyone there?"));

    // Restart: a new process and a new session.
    live.data.start();
    live.until("the agent is ready again", |data| {
        data.connection.get() == ConnectionState::Ready
    });
    assert!(live.data.snapshot().is_empty());
    let snapshot = live.turn("+chunks:1");
    assert_eq!(snapshot.len(), 2, "{snapshot:#?}");
}

#[test]
fn stop_ends_an_agent_that_hangs() {
    let mut live = Live::ready();
    assert!(live.data.send("+chunks:1 +hang"));
    live.until("the first chunk has arrived", |data| {
        assistant_text(&data.snapshot()) == "chunk 0"
    });

    // The agent ignores the cancel and the end of its stdin.
    live.data.cancel();
    live.data.stop();
    live.until("the agent has exited", |data| {
        matches!(data.connection.get(), ConnectionState::Exited { .. })
    });
    assert!(matches!(
        live.data.connection.get(),
        ConnectionState::Exited { expected: true, .. }
    ));
    assert_eq!(live.data.turn.get(), TurnState::Idle);
    assert!(!live.data.cancelling.get());
    assert_eq!(
        live.data.snapshot().last(),
        Some(&EntrySnapshot::TurnEnd(StopReason::Cancelled)),
        "a requested stop is not an error"
    );
}

#[test]
fn stop_ends_an_agent_that_hangs_while_starting() {
    let mut live = Live::new(fake_agent().args(["--on-start", "+hang"]));
    live.data.start();
    assert_eq!(live.data.connection.get(), ConnectionState::Starting);
    live.data.stop();
    live.until("the agent has exited", |data| {
        data.connection.get() != ConnectionState::Starting
    });
    assert!(
        matches!(
            live.data.connection.get(),
            ConnectionState::Exited { expected: true, .. }
        ),
        "{:?}",
        live.data.connection.get()
    );
}

#[test]
fn a_prompt_error_leaves_the_session_usable() {
    let mut live = Live::ready();
    let snapshot = live.turn("+chunks:1 +error");
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");
    let EntrySnapshot::Error(message) = &snapshot[2] else {
        panic!("not an error: {snapshot:#?}");
    };
    assert!(message.contains("scripted failure"), "{message}");
    assert_eq!(live.data.connection.get(), ConnectionState::Ready);

    let snapshot = live.turn("+stop:max_tokens");
    assert_eq!(
        snapshot.last(),
        Some(&EntrySnapshot::TurnEnd(StopReason::MaxTokens))
    );
}

#[test]
fn a_program_that_does_not_exist_fails_the_start() {
    let mut live =
        Live::new(AgentCommand::new("/nonexistent/agent_ui-no-such-agent"));
    live.data.start();
    live.until("the start has failed", |data| {
        data.connection.get() != ConnectionState::Starting
    });
    let ConnectionState::Failed { message } = live.data.connection.get() else {
        panic!("not failed: {:?}", live.data.connection.get());
    };
    assert!(message.contains("agent_ui-no-such-agent"), "{message}");
    assert!(!live.data.can_send());
}

#[test]
fn an_agent_that_dies_while_starting_fails_the_start() {
    let mut live = Live::new(fake_agent().args(["--on-start", "+exit:7"]));
    live.data.start();
    live.until("the start has failed", |data| {
        data.connection.get() != ConnectionState::Starting
    });
    assert!(
        matches!(live.data.connection.get(), ConnectionState::Failed { .. }),
        "{:?}",
        live.data.connection.get()
    );
    // The exit that follows does not hide the failure.
    let deadline = Instant::now() + TIMEOUT;
    while !live
        .seen
        .iter()
        .any(|event| matches!(event, AgentEvent::Acp(acp::Event::Exited { .. })))
    {
        let event = live.events.recv_deadline(deadline).expect("the exit event");
        live.seen.push(event.clone());
        live.data.handle_event(event);
    }
    assert!(matches!(
        live.data.connection.get(),
        ConnectionState::Failed { .. }
    ));
}

#[test]
fn new_thread_gets_a_new_session() {
    let mut live = Live::ready();
    live.turn("+chunks:1");
    let first = live.data.session.get().unwrap();

    live.data.new_thread();
    assert!(live.data.snapshot().is_empty());
    assert!(!live.data.can_send());
    live.until("the new session exists", |data| {
        data.session.get().is_some()
    });
    let second = live.data.session.get().unwrap();
    assert_ne!(first, second);

    let snapshot = live.turn("+chunks:2");
    assert_eq!(
        snapshot,
        [
            EntrySnapshot::User("+chunks:2".into()),
            EntrySnapshot::Assistant {
                text: "chunk 0chunk 1".into(),
                streaming: false
            },
        ]
    );
}

#[test]
fn new_thread_during_a_turn_cancels_it() {
    let mut live = Live::ready();
    assert!(live.data.send("+forever"));
    live.until("some text has streamed", |data| {
        !assistant_text(&data.snapshot()).is_empty()
    });
    live.data.new_thread();
    live.until("the new session exists", |data| {
        data.session.get().is_some()
    });
    assert!(live.data.snapshot().is_empty());
    let snapshot = live.turn("+chunks:1");
    assert_eq!(snapshot.len(), 2, "no ticks of the old turn: {snapshot:#?}");
}

#[test]
fn session_metadata_and_stderr() {
    let mut live = Live::ready();
    let snapshot = live
        .turn("+updates +unknown_update +stderr:something_went_sideways +chunks:1");
    assert_eq!(
        snapshot[1],
        EntrySnapshot::User("replayed user message".into())
    );
    assert_eq!(
        snapshot.last(),
        Some(&EntrySnapshot::Assistant {
            text: "chunk 0".into(),
            streaming: false
        })
    );
    assert_eq!(snapshot.len(), 3, "{snapshot:#?}");
    assert_eq!(live.data.commands.get().len(), 2);
    assert_eq!(
        live.data.modes.get().unwrap().current_mode_id.as_str(),
        "plan"
    );
    assert!(live.data.usage.get().is_some());

    // stderr has its own pipe, so the line may arrive after the turn ended.
    live.until("the stderr line has arrived", |data| {
        data.stderr_lines()
            .iter()
            .any(|line| line == "something went sideways")
    });
    assert!(
        live.seen
            .iter()
            .any(|event| matches!(event, AgentEvent::Acp(acp::Event::Notification { method, .. }) if method == "_fake/ping"))
    );
}

#[test]
fn requests_without_an_agent_fail_instead_of_hanging() {
    let (sender, events) = unbounded();
    let backend = LocalBackend::spawn(fake_agent(), move |event| {
        let _ = sender.send(event);
    })
    .expect("backend thread");
    backend.prompt("nowhere".into(), vec!["hello".into()]);
    backend.new_session();
    backend.stop();
    let next = || events.recv_timeout(TIMEOUT).expect("an event");
    assert!(matches!(
        next(),
        AgentEvent::RequestFailed {
            request: agent_ui::FailedRequest::Prompt { .. },
            ..
        }
    ));
    assert!(matches!(
        next(),
        AgentEvent::RequestFailed {
            request: agent_ui::FailedRequest::NewSession,
            ..
        }
    ));
    assert_eq!(
        next(),
        AgentEvent::Acp(acp::Event::Exited {
            status: None,
            expected: true
        })
    );
    drop(backend);
    assert!(
        events.recv_timeout(TIMEOUT).is_err(),
        "the backend thread ends when its last handle is dropped"
    );
}

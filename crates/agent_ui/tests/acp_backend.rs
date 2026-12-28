//! An agent that speaks the Agent Client Protocol behind the panel's model: [`AcpBackend`] with
//! [`LocalBackend`] and the scriptable fake agent, real processes and pipes, no views.
//!
//! Nothing here sleeps: each test applies events as they arrive until the
//! model is in the state it waits for, with a generous upper bound.

use std::{
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use acp::{AgentCommand, ConnectionOptions, StopReason, ToolCallStatus};
use agent_ui::{
    AcpBackend, AgentBackend, AgentEvent, AgentPanelData, AgentPanelOptions,
    EntrySnapshot, LocalBackend, LocalBackendOptions, PermissionRequest,
    PermissionState, ThreadData, ThreadPhase, TurnState,
};
use crossbeam_channel::{Receiver, unbounded};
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
    threads: AcpBackend,
    events: Receiver<AgentEvent>,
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
        let threads = AcpBackend::new(
            Rc::new(move |request| backend.send(request)),
            std::env::temp_dir(),
        );
        let data = AgentPanelData::new(
            scope,
            Rc::new(threads.clone()),
            AgentPanelOptions::new(std::env::temp_dir()).immediate(),
        );
        Self {
            data,
            threads,
            events,
            scope,
        }
    }

    /// A model whose agent has started and has a session.
    fn ready() -> Self {
        let mut live = Self::new(fake_agent());
        live.data.start();
        live.until("the agent is ready", |thread| {
            thread.phase.get() == ThreadPhase::Open
        });
        live
    }

    fn thread(&self) -> ThreadData {
        self.data.active.get()
    }

    /// Applies events until `done` holds for the shown thread.
    fn until(&mut self, what: &str, done: impl Fn(&ThreadData) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(&self.thread()) {
            let event = self.events.recv_deadline(deadline).unwrap_or_else(|err| {
                panic!(
                    "{err} before {what}; {:?}: {:#?}",
                    self.data,
                    self.thread().snapshot()
                )
            });
            self.threads.handle_event(event, &self.data);
        }
    }

    fn until_idle(&mut self) -> Vec<EntrySnapshot> {
        self.until("the turn has ended", |thread| {
            thread.turn.get() == TurnState::Idle
        });
        self.thread().snapshot()
    }

    /// Sends a prompt and applies events until the turn has ended.
    fn turn(&mut self, prompt: &str) -> Vec<EntrySnapshot> {
        assert!(self.data.send(prompt), "could not send {prompt:?}");
        self.until_idle()
    }

    fn until_permission(&mut self) -> PermissionRequest {
        self.until("a permission is asked for", |thread| {
            permission(thread).is_some_and(|of| of.state == PermissionState::Pending)
        });
        permission(&self.thread()).expect("a permission")
    }
}

fn permission(thread: &ThreadData) -> Option<PermissionRequest> {
    let mut entries = thread.snapshot().into_iter();
    entries.find_map(|entry| match entry {
        EntrySnapshot::ToolCall { permission, .. } => permission,
        _ => None,
    })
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
fn a_thread_is_a_session_of_the_agent() {
    let mut live = Live::ready();
    let thread = live.thread();
    assert_eq!(thread.id.get().unwrap().as_str(), "fake-session-1");
    assert_eq!(thread.options.get().unwrap().modes.len(), 2);

    let snapshot = live.turn("+thought:2 +chunks:3 +plan");
    assert_eq!(snapshot.len(), 4, "{snapshot:#?}");
    assert_eq!(assistant_text(&snapshot), "chunk 0chunk 1chunk 2");
    assert_eq!(
        thread.title.get().as_deref(),
        Some("+thought:2 +chunks:3 +plan"),
        "the first message is the title"
    );
    let snapshot = live.turn("and again");
    assert_eq!(snapshot.len(), 6, "{snapshot:#?}");
    assert!(assistant_text(&snapshot).ends_with("You said: and again"));
}

#[test]
fn what_the_agent_tells_of_a_session_is_the_options_of_its_thread() {
    let mut live = Live::ready();
    live.turn("+updates +unknown_update +chunks:1");
    let options = live.thread().options.get().unwrap();
    assert_eq!(options.commands.len(), 2);
    assert_eq!(options.mode, "plan");
    assert!(live.thread().usage.get().is_some());
}

#[test]
fn a_permission_is_given_or_refused() {
    for (option, ended) in [
        ("allow", ToolCallStatus::Completed),
        ("reject", ToolCallStatus::Failed),
    ] {
        let mut live = Live::ready();
        assert!(live.data.send("+permission"));
        let request = live.until_permission();
        assert_eq!(request.options.len(), 4);
        assert!(live.data.decide(request.id, option.into()));
        let snapshot = live.until_idle();
        let EntrySnapshot::ToolCall { call, .. } = &snapshot[1] else {
            panic!("not a tool call: {snapshot:#?}");
        };
        assert_eq!(call.status, ended);
        let text = assistant_text(&snapshot);
        assert!(text.ends_with(&format!("permission:{option}")), "{text}");
    }
}

#[test]
fn a_turn_is_cancelled_while_it_streams_and_while_it_asks() {
    let mut live = Live::ready();
    assert!(live.data.send("+forever"));
    live.until("some text has streamed", |thread| {
        assistant_text(&thread.snapshot()).contains("tick 3")
    });
    assert!(live.data.on_escape());
    let cancelled = EntrySnapshot::TurnEnd(StopReason::Cancelled);
    assert_eq!(live.until_idle().last(), Some(&cancelled));

    assert!(live.data.send("+permission +chunks:5"));
    live.until_permission();
    live.data.cancel();
    let state = permission(&live.thread()).unwrap().state;
    assert_eq!(state, PermissionState::Cancelled, "dismissed at once");
    assert_eq!(live.until_idle().last(), Some(&cancelled));
    assert!(assistant_text(&live.turn("still there?")).ends_with("still there?"));
}

#[test]
fn a_prompt_error_leaves_the_thread_usable() {
    let mut live = Live::ready();
    let snapshot = live.turn("+chunks:1 +error");
    let Some(EntrySnapshot::Error(message)) = snapshot.last() else {
        panic!("not an error: {snapshot:#?}");
    };
    assert!(message.contains("scripted failure"), "{message}");
    let snapshot = live.turn("+stop:max_tokens");
    let marker = EntrySnapshot::TurnEnd(StopReason::MaxTokens);
    assert_eq!(snapshot.last(), Some(&marker));
}

#[test]
fn an_agent_has_several_threads() {
    let mut live = Live::ready();
    live.turn("the first");
    let first = live.thread();
    live.data.new_thread();
    let snapshot = live.turn("+chunks:2");
    assert_eq!(assistant_text(&snapshot), "chunk 0chunk 1");
    assert_ne!(live.thread().id.get(), first.id.get());

    let cwd = std::env::temp_dir();
    live.data.list_threads(&cwd, false);
    assert_eq!(live.data.threads_of(&cwd).len(), 2);
    live.data.open_thread(&cwd, &first.id.get().unwrap());
    assert_eq!(live.turn("and more").len(), 4);
}

#[test]
fn an_agent_that_crashes_forgets_its_threads_and_a_new_one_starts_it_again() {
    let mut live = Live::ready();
    assert!(live.data.send("+chunks:2 +crash"));
    live.until("the agent has exited", |thread| {
        matches!(thread.phase.get(), ThreadPhase::Lost { .. })
    });
    let snapshot = live.thread().snapshot();
    assert_eq!(assistant_text(&snapshot), "chunk 0chunk 1");
    assert!(matches!(snapshot[2], EntrySnapshot::Error(_)));

    let snapshot = live.turn("anyone there?");
    let Some(EntrySnapshot::Error(message)) = snapshot.last() else {
        panic!("not an error: {snapshot:#?}");
    };
    assert!(message.contains("does not remember"), "{message}");

    live.data.new_thread();
    let snapshot = live.turn("+chunks:1");
    assert_eq!(assistant_text(&snapshot), "chunk 0", "{snapshot:#?}");
}

#[test]
fn an_agent_that_cannot_be_started_fails_the_thread() {
    let commands = [
        AgentCommand::new("/nonexistent/agent_ui-no-such-agent"),
        fake_agent().args(["--on-start", "+exit:7"]),
    ];
    for command in commands {
        let mut live = Live::new(command);
        live.data.start();
        live.until("the start has failed", |thread| {
            matches!(thread.phase.get(), ThreadPhase::Failed { .. })
        });
        assert!(live.data.threads_of(Path::new("/")).is_empty());
    }
}

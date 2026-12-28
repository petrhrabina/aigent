//! The panel's model over a bridge that runs: the client of the bridge and the fake one, real
//! processes and pipes, no views.
//!
//! Nothing here sleeps: each test applies events as they arrive until the model is in the state
//! it waits for, with a generous upper bound.

mod common;

use std::{
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use agent_ui::{
    AgentPanelData, AgentPanelOptions, EntrySnapshot, PermissionRequest,
    PermissionState, ThreadData, ThreadPhase, TurnState,
};
use bridge::{
    Command, Event,
    session::{StopReason, ToolCallStatus},
};
use common::live::LiveBridge;
use crossbeam_channel::{Receiver, unbounded};
use floem::reactive::{Scope, SignalGet};

/// Upper bound for anything that should happen "immediately". Never reached when the tests pass.
const TIMEOUT: Duration = Duration::from_secs(30);

fn fake_bridge() -> Command {
    let program = env!("CARGO_BIN_EXE_agent_ui_fake_bridge");
    Command::new(program).args(["--agent", ""])
}

/// A model with a bridge; events are applied by [`Live::until`].
struct Live {
    data: AgentPanelData,
    bridge: Rc<LiveBridge>,
    events: Receiver<Event>,
    scope: Scope,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.scope.dispose();
    }
}

impl Live {
    fn new(command: Command) -> Self {
        let (sender, events) = unbounded();
        let cwd = std::env::temp_dir();
        let bridge = Rc::new(LiveBridge::new(command, cwd.clone(), move |event| {
            // The test is over when the receiver is gone.
            let _ = sender.send(event);
        }));
        let scope = Scope::new();
        let options = AgentPanelOptions::new(cwd).immediate();
        Self {
            data: AgentPanelData::new(scope, bridge.clone(), options),
            bridge,
            events,
            scope,
        }
    }

    /// A model whose thread is open.
    fn ready() -> Self {
        let mut live = Self::new(fake_bridge());
        live.data.start();
        live.until("the thread is open", |thread| {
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
            self.bridge.handle_event(event, &self.data);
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

/// The last permission that was asked for.
fn permission(thread: &ThreadData) -> Option<PermissionRequest> {
    let mut entries = thread.snapshot().into_iter().rev();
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
fn a_turn_is_told_piece_by_piece() {
    let mut live = Live::ready();
    let snapshot = live.turn("+thought +chunks:3 +todo");
    assert_eq!(snapshot.len(), 4, "{snapshot:#?}");
    assert_eq!(assistant_text(&snapshot), "chunk 0chunk 1chunk 2");
    assert_eq!(
        live.thread().title.get().as_deref(),
        Some("+thought +chunks:3 +todo"),
        "the first message is the title"
    );
    let snapshot = live.turn("and again");
    assert_eq!(snapshot.len(), 6, "{snapshot:#?}");
    assert!(assistant_text(&snapshot).ends_with("You said: and again"));
}

#[test]
fn a_thread_has_options_and_tells_its_usage() {
    let mut live = Live::ready();
    let options = live.thread().options.get().unwrap();
    assert_eq!((options.modes.len(), options.commands.len()), (4, 2));
    assert_eq!(options.mode, "default");
    live.turn("+usage:10");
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
        assert_eq!(request.options.len(), 3);
        assert!(live.data.decide(request.id, option.into()));
        let snapshot = live.until_idle();
        let EntrySnapshot::ToolCall { call, .. } = &snapshot[1] else {
            panic!("not a tool call: {snapshot:#?}");
        };
        assert_eq!(call.status, ended);
        assert_eq!(assistant_text(&snapshot), format!("answer: {option}"));
    }
}

#[test]
fn a_turn_is_cancelled_while_it_works_and_while_it_asks() {
    let mut live = Live::ready();
    assert!(live.data.send("+chunks:4 +hold"));
    live.until("some text has streamed", |thread| {
        assistant_text(&thread.snapshot()).contains("chunk 3")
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
fn a_failed_turn_leaves_the_thread_usable() {
    let mut live = Live::ready();
    let snapshot = live.turn("+chunks:1 +fail");
    let Some(EntrySnapshot::Error(message)) = snapshot.last() else {
        panic!("not an error: {snapshot:#?}");
    };
    assert!(message.contains("Claude is overloaded"), "{message}");
    assert!(assistant_text(&live.turn("go on")).ends_with("You said: go on"));
}

#[test]
fn a_bridge_has_several_threads() {
    let mut live = Live::ready();
    live.turn("the first");
    let first = live.thread();
    live.data.new_thread();
    let snapshot = live.turn("+chunks:2");
    assert_eq!(assistant_text(&snapshot), "chunk 0chunk 1");
    assert_ne!(live.thread().id.get(), first.id.get());

    let cwd = std::env::temp_dir();
    let data = live.data.clone();
    data.list_threads(&cwd, false);
    live.until("they are listed", |_| data.threads_of(&cwd).len() == 2);
    data.open_thread(&cwd, &first.id.get().unwrap());
    assert_eq!(live.turn("and more").len(), 4);
}

#[test]
fn a_bridge_that_crashes_ends_its_threads_and_a_new_one_starts_it_again() {
    let mut live = Live::ready();
    assert!(live.data.send("+chunks:2 +exit:3"));
    live.until("the bridge has ended", |thread| {
        matches!(thread.phase.get(), ThreadPhase::Lost { .. })
    });
    let snapshot = live.thread().snapshot();
    assert_eq!(assistant_text(&snapshot), "chunk 0chunk 1");
    assert!(matches!(snapshot[2], EntrySnapshot::Error(_)));

    live.data.new_thread();
    let snapshot = live.turn("+chunks:1");
    assert_eq!(assistant_text(&snapshot), "chunk 0", "{snapshot:#?}");
}

#[test]
fn a_bridge_that_cannot_be_started_fails_the_thread() {
    let commands = [
        Command::new("/nonexistent/agent_ui-no-such-bridge"),
        fake_bridge().args(["--exit", "7"]),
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

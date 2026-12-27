//! [`LocalBackend`] against the scriptable fake agent: real processes, real
//! pipes, no UI. Nothing here sleeps; each wait has a generous upper bound.

use std::time::Duration;

use acp::{
    AgentCommand, ConnectionOptions, ContentBlock, Event, SessionId, SessionUpdate,
    ToolCallContent, ToolCallStatus,
};
use agent::{
    AgentBackend, AgentEvent, AgentRequest, AgentStart, FailedRequest, LocalBackend,
    LocalBackendOptions,
};
use crossbeam_channel::{Receiver, unbounded};

/// Upper bound for anything that should happen "immediately". Never reached
/// when the tests pass.
const TIMEOUT: Duration = Duration::from_secs(30);

fn fake_agent() -> AgentCommand {
    AgentCommand::new(env!("CARGO_BIN_EXE_agent_fake_agent"))
}

fn options() -> LocalBackendOptions {
    LocalBackendOptions {
        connection: ConnectionOptions {
            shutdown_grace: Duration::from_millis(200),
            ..ConnectionOptions::default()
        },
        ..LocalBackendOptions::default()
    }
}

/// A backend without a command of its own, as the proxy has it.
fn backend() -> (LocalBackend, Receiver<AgentEvent>) {
    let (sender, events) = unbounded();
    let backend = LocalBackend::spawn_without_command(options(), move |event| {
        // The test is over when the receiver is gone.
        let _ = sender.send(event);
    })
    .expect("backend thread");
    (backend, events)
}

/// The next event that `pick` takes; the others are dropped.
fn wait_for<T>(
    events: &Receiver<AgentEvent>,
    what: &str,
    pick: impl Fn(&AgentEvent) -> Option<T>,
) -> T {
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        let event = events
            .recv_deadline(deadline)
            .unwrap_or_else(|err| panic!("waiting for {what}: {err}"));
        if let Some(found) = pick(&event) {
            return found;
        }
    }
}

fn session(events: &Receiver<AgentEvent>) -> SessionId {
    wait_for(events, "a session", |event| match event {
        AgentEvent::SessionCreated { session, .. } => Some(session.clone()),
        AgentEvent::StartFailed { message } => panic!("start failed: {message}"),
        _ => None,
    })
}

fn exited(events: &Receiver<AgentEvent>) -> bool {
    wait_for(events, "the exit", |event| match event {
        AgentEvent::Acp(Event::Exited { expected, .. }) => Some(*expected),
        _ => None,
    })
}

#[test]
fn the_command_of_the_start_request_is_run_in_its_folder() {
    let folder = tempfile::tempdir().expect("folder");
    let (backend, events) = backend();
    backend.start(AgentStart::new(folder.path()).with_command(fake_agent()));
    let name = wait_for(&events, "the start", |event| match event {
        AgentEvent::Started { agent_name, .. } => Some(agent_name.clone()),
        AgentEvent::StartFailed { message } => panic!("start failed: {message}"),
        _ => None,
    });
    assert_eq!(name, "Fake ACP Agent");
    let session = session(&events);

    // The agent's working directory is the folder of the start request: a
    // relative path it writes to is in it.
    backend.prompt(session, vec![ContentBlock::text("+write:made.txt")]);
    let content = wait_for(&events, "the completed write", |event| match event {
        AgentEvent::Acp(Event::SessionUpdate {
            update: SessionUpdate::ToolCallUpdate(update),
            ..
        }) if update.status == Some(ToolCallStatus::Completed) => {
            Some(update.content.clone().unwrap_or_default())
        }
        _ => None,
    });
    let written = std::fs::read_to_string(folder.path().join("made.txt"))
        .expect("the file the agent wrote");
    assert_eq!(written, acp::fake_agent::WRITTEN_TEXT);
    assert!(
        matches!(
            content.as_slice(),
            [ToolCallContent::Diff(diff)]
                if diff.new_text == acp::fake_agent::WRITTEN_TEXT
                    && diff.old_text.is_none()
                    && diff.path.ends_with("made.txt")
        ),
        "{content:?}"
    );

    backend.stop();
    assert!(exited(&events), "a stop that was asked for is expected");
}

#[test]
fn a_start_without_any_command_fails() {
    let (backend, events) = backend();
    backend.start(AgentStart::new(std::env::temp_dir()));
    let message = wait_for(&events, "the failure", |event| match event {
        AgentEvent::StartFailed { message } => Some(message.clone()),
        _ => None,
    });
    assert_eq!(message, "no agent command is configured");
}

#[test]
fn a_program_that_is_not_installed_fails_the_start_by_its_name() {
    let (backend, events) = backend();
    backend.start(
        AgentStart::new(std::env::temp_dir())
            .with_command(AgentCommand::new("no-such-agent-program-xyz")),
    );
    let message = wait_for(&events, "the failure", |event| match event {
        AgentEvent::StartFailed { message } => Some(message.clone()),
        _ => None,
    });
    assert!(
        message.starts_with("could not start `no-such-agent-program-xyz`: "),
        "{message}"
    );
    // Nothing runs, so a prompt fails instead of hanging.
    backend.prompt(SessionId::new("none"), vec![ContentBlock::text("hello")]);
    let failed = wait_for(&events, "the failed prompt", |event| match event {
        AgentEvent::RequestFailed { request, .. } => Some(request.clone()),
        _ => None,
    });
    assert!(matches!(failed, FailedRequest::Prompt { .. }), "{failed:?}");
}

#[test]
fn the_next_start_without_a_command_runs_the_one_before() {
    let (backend, events) = backend();
    let folder = std::env::temp_dir();
    backend.start(AgentStart::new(&folder).with_command(fake_agent()));
    let first = session(&events);
    // A start without a command runs the command of the start before it.
    // The first agent is stopped for the second, whose session is new.
    backend.start(AgentStart::new(&folder));
    let second = wait_for(&events, "the second start", |event| match event {
        AgentEvent::Started { .. } => Some(()),
        AgentEvent::StartFailed { message } => panic!("start failed: {message}"),
        _ => None,
    });
    let _: () = second;
    assert_eq!(
        session(&events),
        first,
        "a new process counts from one again"
    );
}

#[test]
fn dropping_the_backend_stops_the_agent_as_asked_for() {
    let folder = tempfile::tempdir().expect("folder");
    let marker = folder.path().join("stopped");
    let (backend, events) = backend();
    let command = fake_agent().env(
        acp::fake_agent::EXIT_MARKER_ENV,
        marker.display().to_string(),
    );
    backend.start(AgentStart::new(folder.path()).with_command(command));
    session(&events);
    drop(backend);
    assert!(
        exited(&events),
        "the end of the backend is a stop asked for"
    );
    // The agent left by itself when its input ended; nothing killed it.
    assert_eq!(
        std::fs::read_to_string(&marker).expect("the marker of a clean exit"),
        acp::fake_agent::EXIT_MARKER_TEXT
    );
}

#[test]
fn requests_and_events_survive_the_rpc_encoding() {
    let start = AgentRequest::Start(
        AgentStart::new("/work").with_command(
            AgentCommand::new("claude-agent-acp")
                .arg("--verbose")
                .env("KEY", "value"),
        ),
    );
    let json = serde_json::to_string(&start).expect("encode");
    let back: AgentRequest = serde_json::from_str(&json).expect("decode");
    assert_eq!(back, start);

    // A start request written before the command was part of it.
    let old: AgentRequest =
        serde_json::from_str(r#"{"Start":{"cwd":"/work"}}"#).expect("decode");
    assert_eq!(old, AgentRequest::Start(AgentStart::new("/work")));

    let event = AgentEvent::StartFailed {
        message: "could not start".to_string(),
    };
    let json = serde_json::to_string(&event).expect("encode");
    let back: AgentEvent = serde_json::from_str(&json).expect("decode");
    assert_eq!(back, event);
}

//! Checks what the client logs: agent noise is WARN, a requested shutdown is
//! silent above INFO, and an unexpected exit is one WARN: nothing the agent
//! does is an ERROR, which is for faults of the application.
//!
//! The collector is global, so the tests of this file take turns.

use std::{
    fmt::Debug,
    sync::{Mutex, MutexGuard, OnceLock},
    time::Duration,
};

use acp::{
    AgentCommand, Client, Connection, ConnectionOptions, ContentBlock, Event,
    Implementation, InitializeRequest, SessionId,
};
use crossbeam_channel::Receiver;
use tracing::{
    Level, Metadata,
    field::{Field, Visit},
    span,
};

const TIMEOUT: Duration = Duration::from_secs(30);

static RECORDS: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());
static TURN: Mutex<()> = Mutex::new(());

struct Recorder;

struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl tracing::Collect for Recorder {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}
    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut visitor = MessageVisitor(String::new());
        event.record(&mut visitor);
        RECORDS
            .lock()
            .unwrap()
            .push((*event.metadata().level(), visitor.0));
    }
    fn enter(&self, _span: &span::Id) {}
    fn exit(&self, _span: &span::Id) {}
    fn current_span(&self) -> tracing_core::span::Current {
        tracing_core::span::Current::none()
    }
}

/// Installs the recorder (once), waits for the other tests of this file and
/// starts with an empty record list.
fn recording() -> MutexGuard<'static, ()> {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        tracing::collect::set_global_default(Recorder).expect("install recorder");
    });
    let guard = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    RECORDS.lock().unwrap().clear();
    guard
}

fn records(level: Level) -> Vec<String> {
    RECORDS
        .lock()
        .unwrap()
        .iter()
        .filter(|(l, _)| *l == level)
        .map(|(_, message)| message.clone())
        .collect()
}

fn connect(options: ConnectionOptions) -> (Client, Receiver<Event>, SessionId) {
    let command = AgentCommand::new(env!("CARGO_BIN_EXE_fake_acp_agent"));
    let (client, events) = Connection::spawn_with(command, options).expect("spawn");
    client
        .initialize(InitializeRequest::new(Implementation::new("t", "0")))
        .wait_timeout(TIMEOUT)
        .expect("initialize");
    let session = client
        .new_session(std::env::temp_dir())
        .wait_timeout(TIMEOUT)
        .expect("session")
        .session_id;
    (client, events, session)
}

/// Sends a prompt and waits for the end of the turn.
fn run_turn(
    client: &Client,
    events: &Receiver<Event>,
    session: &SessionId,
    text: &str,
) {
    client
        .prompt(session, vec![ContentBlock::text(text)])
        .expect("prompt");
    loop {
        if let Event::PromptFinished { .. } =
            events.recv_timeout(TIMEOUT).expect("event")
        {
            return;
        }
    }
}

/// Waits until every thread of the connection has finished, so that all log
/// records of the connection exist.
fn finish(client: Client, events: &Receiver<Event>) {
    drop(client);
    while events.recv_timeout(TIMEOUT).is_ok() {}
}

#[test]
fn clean_session_and_shutdown_log_nothing_above_info() {
    let _turn = recording();
    let (client, events, session) = connect(ConnectionOptions::default());
    run_turn(
        &client,
        &events,
        &session,
        "+thought:1 +chunks:3 +tool +plan +updates +unknown_update",
    );
    client.shutdown();
    assert!(client.wait_exited(TIMEOUT));
    finish(client, &events);

    assert_eq!(records(Level::ERROR), Vec::<String>::new());
    assert_eq!(records(Level::WARN), Vec::<String>::new());
    let info = records(Level::INFO);
    assert!(info.iter().any(|m| m.contains("started agent")), "{info:?}");
    assert!(info.iter().any(|m| m.contains("agent stopped")), "{info:?}");
}

#[test]
fn dropping_the_client_mid_turn_logs_no_error() {
    let _turn = recording();
    let (client, events, session) = connect(ConnectionOptions::default());
    client
        .prompt(&session, vec![ContentBlock::text("+forever")])
        .expect("prompt");
    events.recv_timeout(TIMEOUT).expect("first chunk");
    finish(client, &events);
    assert_eq!(records(Level::ERROR), Vec::<String>::new());
    assert_eq!(records(Level::WARN), Vec::<String>::new());
}

#[test]
fn agent_noise_is_warn_never_error() {
    let _turn = recording();
    let options = ConnectionOptions {
        max_line_bytes: 4096,
        ..ConnectionOptions::default()
    };
    let (client, events, session) = connect(options);
    run_turn(
        &client,
        &events,
        &session,
        "+stderr:something_odd +garbage +unknown_request +big:10000 +sleep:20",
    );
    client.shutdown();
    finish(client, &events);

    assert_eq!(records(Level::ERROR), Vec::<String>::new());
    let warnings = records(Level::WARN);
    let has = |needle: &str| warnings.iter().any(|m| m.contains(needle));
    assert!(has("agent stderr: something odd"), "{warnings:?}");
    assert!(has("non-JSON line"), "{warnings:?}");
    assert!(has("not an object"), "{warnings:?}");
    assert!(has("without id and method"), "{warnings:?}");
    assert!(has("response with unknown id"), "{warnings:?}");
    assert!(has("non-string method"), "{warnings:?}");
    assert!(has("invalid sessionId"), "{warnings:?}");
    assert!(
        has("unsupported method `fs/read_text_file`"),
        "{warnings:?}"
    );
    assert!(has("skipping line of"), "{warnings:?}");
}

#[test]
fn unexpected_exit_is_one_warning_and_no_error() {
    let _turn = recording();
    let (client, events, session) = connect(ConnectionOptions::default());
    client
        .prompt(&session, vec![ContentBlock::text("+chunks:1 +exit:9")])
        .expect("prompt");
    assert!(client.wait_exited(TIMEOUT));
    finish(client, &events);

    assert_eq!(records(Level::ERROR), Vec::<String>::new());
    let warnings = records(Level::WARN);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("exited unexpectedly"), "{warnings:?}");
    assert!(warnings[0].contains("exit code 9"), "{warnings:?}");
}

#[test]
fn killing_a_hung_agent_on_shutdown_is_a_warning() {
    let _turn = recording();
    let options = ConnectionOptions {
        shutdown_grace: Duration::from_millis(100),
        ..ConnectionOptions::default()
    };
    let (client, events, session) = connect(options);
    client
        .prompt(&session, vec![ContentBlock::text("+chunks:1 +hang")])
        .expect("prompt");
    // Make sure the agent is inside the turn (and hanging) before stdin closes.
    events.recv_timeout(TIMEOUT).expect("first chunk");
    client.shutdown();
    assert!(client.wait_exited(TIMEOUT));
    finish(client, &events);

    assert_eq!(records(Level::ERROR), Vec::<String>::new());
    let warnings = records(Level::WARN);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("did not exit within"), "{warnings:?}");
}

//! Integration tests of the ACP client against the fake agent process.

use std::{
    collections::HashMap,
    thread,
    time::{Duration, Instant},
};

use acp::{
    AgentCommand, Client, Connection, ConnectionOptions, ContentBlock, Error, Event,
    Implementation, InitializeRequest, PermissionOptionKind, PermissionOutcome,
    PermissionRequestId, PlanEntryStatus, PromptResponse, RpcError, SessionId,
    SessionUpdate, StopReason, ToolCall, ToolCallContent, ToolCallStatus, ToolKind,
};
use crossbeam_channel::{Receiver, RecvTimeoutError};
use serde_json::{Value, json};

/// Upper bound for anything that should happen "immediately". Generous, so a
/// loaded machine does not make the tests flaky; never reached when they pass.
const TIMEOUT: Duration = Duration::from_secs(30);

fn fake_agent() -> AgentCommand {
    AgentCommand::new(env!("CARGO_BIN_EXE_fake_acp_agent"))
}

fn initialize(client: &Client) -> acp::InitializeResponse {
    client
        .initialize(InitializeRequest::new(Implementation::new(
            "acp-tests",
            "0",
        )))
        .wait_timeout(TIMEOUT)
        .expect("initialize")
}

fn connect_with(
    command: AgentCommand,
    options: ConnectionOptions,
) -> (Client, Receiver<Event>) {
    let (client, events) = Connection::spawn_with(command, options).expect("spawn");
    initialize(&client);
    (client, events)
}

fn connect() -> (Client, Receiver<Event>) {
    connect_with(fake_agent(), ConnectionOptions::default())
}

fn new_session(client: &Client) -> SessionId {
    client
        .new_session(std::env::temp_dir())
        .wait_timeout(TIMEOUT)
        .expect("session/new")
        .session_id
}

fn prompt(client: &Client, session: &SessionId, text: &str) {
    client
        .prompt(session, vec![ContentBlock::text(text)])
        .expect("prompt");
}

fn next(events: &Receiver<Event>) -> Event {
    match events.recv_timeout(TIMEOUT) {
        Ok(event) => event,
        Err(err) => panic!("no event within {TIMEOUT:?}: {err}"),
    }
}

/// Collects events up to and including the next `PromptFinished`.
fn turn(events: &Receiver<Event>) -> (Vec<Event>, Result<PromptResponse, RpcError>) {
    let mut seen = Vec::new();
    loop {
        match next(events) {
            Event::PromptFinished { result, .. } => return (seen, result),
            Event::Exited { status, expected } => {
                panic!("agent exited mid-turn: {status:?} expected={expected}")
            }
            event => seen.push(event),
        }
    }
}

fn stop_reason(result: Result<PromptResponse, RpcError>) -> StopReason {
    result.expect("prompt result").stop_reason
}

/// Texts of the agent message chunks among `events`.
fn messages(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::SessionUpdate {
                update: SessionUpdate::AgentMessageChunk(chunk),
                ..
            } => chunk.content.as_text().map(str::to_string),
            _ => None,
        })
        .collect()
}

fn updates(events: &[Event]) -> Vec<&SessionUpdate> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::SessionUpdate { update, .. } => Some(update),
            _ => None,
        })
        .collect()
}

/// Waits for `Exited`, returning it together with everything before it.
fn until_exited(events: &Receiver<Event>) -> (Vec<Event>, Event) {
    let mut seen = Vec::new();
    loop {
        match next(events) {
            event @ Event::Exited { .. } => return (seen, event),
            event => seen.push(event),
        }
    }
}

/// Drains the channel until every thread of the connection is gone (the
/// channel disconnects) and returns what was still in it.
fn drain_to_disconnect(events: &Receiver<Event>) -> Vec<Event> {
    let mut rest = Vec::new();
    loop {
        match events.recv_timeout(TIMEOUT) {
            Ok(event) => rest.push(event),
            Err(RecvTimeoutError::Disconnected) => return rest,
            Err(RecvTimeoutError::Timeout) => {
                panic!("connection threads still alive after {TIMEOUT:?}")
            }
        }
    }
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .expect("run kill -0")
        .success()
}

#[cfg(unix)]
fn assert_process_gone(pid: u32) {
    let deadline = Instant::now() + TIMEOUT;
    while process_exists(pid) {
        assert!(Instant::now() < deadline, "process {pid} is still alive");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn happy_path_streams_chunks_in_order() {
    let (client, events) = Connection::spawn(fake_agent()).expect("spawn");
    let init = initialize(&client);
    assert!(init.is_supported_version());
    assert_eq!(init.agent_info.expect("agent info").name, "fake-acp-agent");
    assert!(init.agent_capabilities.prompt_capabilities.image);
    assert!(init.auth_methods.is_empty());

    let response = client
        .new_session(std::env::temp_dir())
        .wait_timeout(TIMEOUT)
        .expect("session/new");
    let session = response.session_id;
    let modes = response.modes.expect("modes");
    assert_eq!(modes.current_mode_id.as_str(), "default");
    assert_eq!(modes.available_modes.len(), 2);
    assert_eq!(response.config_options.expect("config").len(), 1);

    prompt(&client, &session, "+delay:1 +chunks:5");
    let (seen, result) = turn(&events);
    assert_eq!(
        messages(&seen),
        ["chunk 0", "chunk 1", "chunk 2", "chunk 3", "chunk 4"]
    );
    assert!(seen.iter().all(|event| matches!(
        event,
        Event::SessionUpdate { session: s, .. } if *s == session
    )));
    assert_eq!(stop_reason(result), StopReason::EndTurn);

    // A prompt without directives is echoed.
    prompt(&client, &session, "hello there");
    let (seen, result) = turn(&events);
    assert_eq!(messages(&seen), ["You said: hello there"]);
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn thoughts_are_separate_from_messages() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+thought:2 +chunks:1");
    let (seen, result) = turn(&events);
    let kinds: Vec<_> = updates(&seen)
        .iter()
        .map(|u| u.kind().map(str::to_string))
        .collect();
    assert_eq!(
        kinds,
        [
            Some("agent_thought_chunk".to_string()),
            Some("agent_thought_chunk".to_string()),
            Some("agent_message_chunk".to_string()),
        ]
    );
    let SessionUpdate::AgentThoughtChunk(thought) = updates(&seen)[1] else {
        panic!("not a thought");
    };
    assert_eq!(thought.content.as_text(), Some("thought 1"));
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn tool_call_lifecycle() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+tool +tool_fail");
    let (seen, result) = turn(&events);
    assert_eq!(stop_reason(result), StopReason::EndTurn);

    // Rebuild the tool calls the way a UI would.
    let mut calls: Vec<ToolCall> = Vec::new();
    let mut statuses: HashMap<String, Vec<ToolCallStatus>> = HashMap::new();
    for update in updates(&seen) {
        match update {
            SessionUpdate::ToolCall(call) => {
                statuses
                    .entry(call.tool_call_id.to_string())
                    .or_default()
                    .push(call.status.clone());
                calls.push(call.clone());
            }
            SessionUpdate::ToolCallUpdate(update) => {
                let call = calls
                    .iter_mut()
                    .find(|call| call.tool_call_id == update.tool_call_id)
                    .expect("update for a known tool call");
                call.apply(update);
                statuses
                    .entry(call.tool_call_id.to_string())
                    .or_default()
                    .push(call.status.clone());
            }
            other => panic!("unexpected update {other:?}"),
        }
    }
    assert_eq!(calls.len(), 2);
    use ToolCallStatus::*;
    assert_eq!(statuses["tool-1"], [Pending, InProgress, Completed]);
    assert_eq!(statuses["tool-2"], [Pending, InProgress, Failed]);

    let ok = &calls[0];
    assert_eq!(ok.title, "Edit /tmp/demo.txt");
    assert_eq!(ok.kind, ToolKind::Edit);
    assert_eq!(ok.locations[0].path.to_str(), Some("/tmp/demo.txt"));
    assert_eq!(ok.locations[0].line, Some(1));
    assert_eq!(ok.raw_input, Some(json!({"file_path": "/tmp/demo.txt"})));
    assert_eq!(ok.raw_output, Some(json!({"ok": true})));
    let ToolCallContent::Content(text) = &ok.content[0] else {
        panic!("first content is not text");
    };
    assert_eq!(text.content.as_text(), Some("edited 1 line"));
    let ToolCallContent::Diff(diff) = &ok.content[1] else {
        panic!("second content is not a diff");
    };
    assert_eq!(diff.path.to_str(), Some("/tmp/demo.txt"));
    assert_eq!(diff.old_text.as_deref(), Some("old\n"));
    assert_eq!(diff.new_text, "new\n");

    let failed = &calls[1];
    let ToolCallContent::Content(text) = &failed.content[0] else {
        panic!("failure content is not text");
    };
    assert_eq!(text.content.as_text(), Some("file not found"));
}

/// Runs `+permission` up to the point where the request and the three chunks
/// the agent streams while waiting have arrived, without answering.
fn pending_permission(
    client: &Client,
    events: &Receiver<Event>,
    session: &SessionId,
) -> PermissionRequestId {
    prompt(client, session, "+permission +chunks:1");
    let Event::SessionUpdate {
        update: SessionUpdate::ToolCall(call),
        ..
    } = next(events)
    else {
        panic!("expected the tool call first");
    };
    assert_eq!(call.status, ToolCallStatus::Pending);
    assert_eq!(call.kind, ToolKind::Execute);

    let Event::PermissionRequest {
        request_id,
        session: asked_by,
        tool_call,
        options,
        ..
    } = next(events)
    else {
        panic!("expected the permission request");
    };
    assert_eq!(&asked_by, session);
    assert_eq!(tool_call.tool_call_id, call.tool_call_id);
    assert_eq!(tool_call.title.as_deref(), Some("Run `rm -rf build`"));
    let kinds: Vec<_> = options.iter().map(|o| o.kind.clone()).collect();
    use PermissionOptionKind::*;
    assert_eq!(kinds, [AllowOnce, AllowAlways, RejectOnce, RejectAlways]);
    assert_eq!(options[0].option_id.as_str(), "allow");
    assert_eq!(options[0].name, "Allow");

    // The request is unanswered, yet streaming goes on: the reader thread
    // does not wait for us.
    let streamed: Vec<Event> = (0..3).map(|_| next(events)).collect();
    assert_eq!(messages(&streamed), ["pending 0", "pending 1", "pending 2"]);
    request_id
}

#[test]
fn permission_allow_continues_the_turn() {
    let (client, events) = connect();
    let session = new_session(&client);
    let request_id = pending_permission(&client, &events, &session);

    client
        .respond_permission(request_id, PermissionOutcome::selected("allow"))
        .expect("respond");
    let (seen, result) = turn(&events);
    assert_eq!(messages(&seen), ["permission:allow", "chunk 0"]);
    let SessionUpdate::ToolCallUpdate(update) = updates(&seen)[1] else {
        panic!("expected a tool call update");
    };
    assert_eq!(update.status, Some(ToolCallStatus::Completed));
    assert_eq!(stop_reason(result), StopReason::EndTurn);

    // Answering twice is an error, not a second response on the wire.
    let again =
        client.respond_permission(request_id, PermissionOutcome::selected("allow"));
    assert!(
        matches!(again, Err(Error::UnknownPermissionRequest(id)) if id == request_id)
    );
}

#[test]
fn permission_reject_fails_the_tool_call() {
    let (client, events) = connect();
    let session = new_session(&client);
    let request_id = pending_permission(&client, &events, &session);

    client
        .respond_permission(request_id, PermissionOutcome::selected("reject_always"))
        .expect("respond");
    let (seen, result) = turn(&events);
    assert_eq!(messages(&seen), ["permission:reject_always", "chunk 0"]);
    let SessionUpdate::ToolCallUpdate(update) = updates(&seen)[1] else {
        panic!("expected a tool call update");
    };
    assert_eq!(update.status, Some(ToolCallStatus::Failed));
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn cancel_answers_pending_permission_with_cancelled() {
    let (client, events) = connect();
    let session = new_session(&client);
    let request_id = pending_permission(&client, &events, &session);

    let cancelled = client.cancel(&session).expect("cancel");
    assert_eq!(cancelled, [request_id]);
    let (seen, result) = turn(&events);
    // The agent saw the `cancelled` outcome (it says so) and did not go on to
    // the `+chunks:1` step.
    assert_eq!(messages(&seen), ["permission:cancelled"]);
    assert_eq!(stop_reason(result), StopReason::Cancelled);

    let late =
        client.respond_permission(request_id, PermissionOutcome::selected("allow"));
    assert!(matches!(late, Err(Error::UnknownPermissionRequest(_))));

    // The session is usable again and asks for permission anew.
    let request_id = pending_permission(&client, &events, &session);
    client
        .respond_permission(request_id, PermissionOutcome::selected("allow"))
        .expect("respond");
    let (_, result) = turn(&events);
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn cancel_stops_a_streaming_turn() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+forever");
    // Let it stream for a few chunks first.
    let first: Vec<Event> = (0..5).map(|_| next(&events)).collect();
    assert_eq!(messages(&first)[..2], ["tick 0", "tick 1"]);

    assert_eq!(client.cancel(&session).expect("cancel"), []);
    let (_, result) = turn(&events);
    assert_eq!(stop_reason(result), StopReason::Cancelled);

    // Cancelling an idle session is harmless.
    assert_eq!(client.cancel(&session).expect("cancel idle"), []);
    prompt(&client, &session, "+chunks:1");
    let (seen, result) = turn(&events);
    assert_eq!(messages(&seen), ["chunk 0"]);
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn two_sessions_do_not_mix() {
    let (client, events) = connect();
    let first = new_session(&client);
    let second = new_session(&client);
    assert_ne!(first, second);

    prompt(&client, &first, "+delay:1 +chunks:10 +stop:max_tokens");
    prompt(&client, &second, "+thought:1 +chunks:4 +stop:refusal");

    let mut texts: HashMap<SessionId, Vec<String>> = HashMap::new();
    let mut reasons: HashMap<SessionId, StopReason> = HashMap::new();
    while reasons.len() < 2 {
        match next(&events) {
            Event::SessionUpdate {
                session,
                update: SessionUpdate::AgentMessageChunk(chunk),
                ..
            } => texts
                .entry(session)
                .or_default()
                .push(chunk.content.as_text().expect("text").to_string()),
            Event::SessionUpdate {
                session,
                update: SessionUpdate::AgentThoughtChunk(_),
                ..
            } => assert_eq!(session, second),
            Event::PromptFinished { session, result } => {
                let previous = reasons.insert(session, stop_reason(result));
                assert!(previous.is_none(), "two PromptFinished for one turn");
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    let expected: Vec<String> = (0..10).map(|i| format!("chunk {i}")).collect();
    assert_eq!(texts[&first], expected);
    assert_eq!(texts[&second], expected[..4]);
    assert_eq!(reasons[&first], StopReason::MaxTokens);
    assert_eq!(reasons[&second], StopReason::Refusal);
}

#[test]
fn unknown_update_kind_is_surfaced() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+unknown_update +chunks:1");
    let (seen, result) = turn(&events);
    let all = updates(&seen);
    assert_eq!(
        *all[0],
        SessionUpdate::Unknown(json!({"sessionUpdate": "frobnicate", "level": 11}))
    );
    assert_eq!(all[0].kind(), Some("frobnicate"));
    assert_eq!(messages(&seen), ["chunk 0"]);
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn unknown_request_gets_method_not_found() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+unknown_request +chunks:1");
    let (seen, result) = turn(&events);
    // The fake agent reports the error code it received for fs/read_text_file.
    assert_eq!(messages(&seen), ["unknown_request:error:-32601", "chunk 0"]);
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn malformed_lines_are_skipped() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+chunks:1 +garbage +chunks:1");
    let (seen, result) = turn(&events);
    assert_eq!(messages(&seen), ["chunk 0", "after garbage", "chunk 0"]);
    assert_eq!(seen.len(), 3, "garbage produced events: {seen:?}");
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn huge_message_arrives_intact() {
    const SIZE: usize = 8 * 1024 * 1024;
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, &format!("+big:{SIZE} +chunks:1"));
    let (seen, result) = turn(&events);
    let texts = messages(&seen);
    assert_eq!(texts.len(), 2);
    assert_eq!(texts[0].len(), SIZE);
    assert!(texts[0].bytes().all(|byte| byte == b'x'));
    assert_eq!(texts[1], "chunk 0");
    assert_eq!(stop_reason(result), StopReason::EndTurn);

    // And in the other direction: a large prompt is written completely.
    let big_prompt = format!("{} +echo", "y".repeat(2 * 1024 * 1024));
    prompt(&client, &session, &big_prompt);
    let (seen, result) = turn(&events);
    assert_eq!(
        messages(&seen)[0].len(),
        "You said: ".len() + big_prompt.len()
    );
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn line_over_the_limit_is_skipped_without_breaking_the_connection() {
    let options = ConnectionOptions {
        max_line_bytes: 4096,
        ..ConnectionOptions::default()
    };
    let (client, events) = connect_with(fake_agent(), options);
    let session = new_session(&client);
    prompt(&client, &session, "+chunks:1 +big:100000 +chunks:2");
    let (seen, result) = turn(&events);
    assert_eq!(messages(&seen), ["chunk 0", "chunk 0", "chunk 1"]);
    assert_eq!(stop_reason(result), StopReason::EndTurn);
}

#[test]
fn crash_mid_turn_fails_the_prompt_and_reports_one_exit() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+chunks:2 +stderr:about_to_die +exit:7");

    let (before, exited) = until_exited(&events);
    assert_eq!(messages(&before), ["chunk 0", "chunk 1"]);
    assert!(before.contains(&Event::Stderr("about to die".to_string())));
    let finished: Vec<_> = before
        .iter()
        .filter_map(|event| match event {
            Event::PromptFinished { session, result } => Some((session, result)),
            _ => None,
        })
        .collect();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].0, &session);
    let error = finished[0].1.as_ref().expect_err("prompt must fail");
    assert!(error.is_connection_closed(), "{error:?}");
    let Event::Exited { status, expected } = exited else {
        unreachable!()
    };
    assert!(!expected);
    assert_eq!(status.expect("status").code, Some(7));

    // The connection is dead: everything fails fast, nothing hangs.
    assert!(client.is_closed());
    assert!(client.wait_exited(TIMEOUT));
    let result = client.new_session("/tmp").wait_timeout(TIMEOUT);
    assert!(matches!(result, Err(Error::Closed)), "{result:?}");
    let result = client.prompt(&session, vec!["again".into()]);
    assert!(matches!(result, Err(Error::Closed)));
    assert!(matches!(client.cancel(&session), Err(Error::Closed)));

    // Exactly one `Exited`: nothing follows it, even after shutdown and drop.
    client.shutdown();
    drop(client);
    assert_eq!(drain_to_disconnect(&events), []);
}

#[test]
fn agent_dying_at_start_fails_initialize() {
    let command = fake_agent().args(["--on-start", "+stderr:boom +exit:1"]);
    let (client, events) = Connection::spawn(command).expect("spawn");
    let result = client
        .initialize(InitializeRequest::new(Implementation::new("t", "0")))
        .wait_timeout(TIMEOUT);
    assert!(matches!(result, Err(Error::Closed)), "{result:?}");
    let (before, exited) = until_exited(&events);
    assert_eq!(before, [Event::Stderr("boom".to_string())]);
    assert_eq!(
        exited,
        Event::Exited {
            status: Some(acp::ExitStatus {
                code: Some(1),
                signal: None
            }),
            expected: false
        }
    );
}

#[test]
fn requested_shutdown_is_expected_and_leaves_no_process() {
    let (client, events) = connect();
    let session = new_session(&client);
    let pid = client.pid().expect("pid");
    prompt(&client, &session, "+chunks:1");
    let (_, result) = turn(&events);
    assert_eq!(stop_reason(result), StopReason::EndTurn);

    client.shutdown();
    client.shutdown(); // idempotent
    let (before, exited) = until_exited(&events);
    assert_eq!(before, []);
    let Event::Exited { status, expected } = exited else {
        unreachable!()
    };
    assert!(expected);
    // The fake agent exits by itself when its stdin closes.
    assert!(status.expect("status").success());
    assert!(client.wait_exited(TIMEOUT));
    #[cfg(unix)]
    assert_process_gone(pid);
    #[cfg(not(unix))]
    let _ = pid;

    let result = client.new_session("/tmp").wait_timeout(TIMEOUT);
    assert!(matches!(result, Err(Error::Closed)), "{result:?}");
    drop(client);
    assert_eq!(drain_to_disconnect(&events), []);
}

#[test]
fn shutdown_during_a_turn_fails_the_prompt() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+forever");
    next(&events);
    client.shutdown();
    let (before, exited) = until_exited(&events);
    let failed = before.iter().any(|event| {
        matches!(
            event,
            Event::PromptFinished { result: Err(error), .. } if error.is_connection_closed()
        )
    });
    assert!(failed, "no failed PromptFinished in {before:?}");
    assert!(matches!(exited, Event::Exited { expected: true, .. }));
}

#[test]
fn spawning_a_missing_program_is_an_error() {
    let result = Connection::spawn(AgentCommand::new(
        "/nonexistent/definitely-not-an-acp-agent",
    ));
    match result {
        Err(Error::Spawn { program, .. }) => {
            assert!(program.contains("definitely-not-an-acp-agent"));
        }
        Err(other) => panic!("wrong error: {other}"),
        Ok(_) => panic!("spawn of a missing program succeeded"),
    }
}

#[test]
fn dropping_the_client_cleans_up() {
    let (client, events) = connect();
    let session = new_session(&client);
    let pid = client.pid().expect("pid");
    prompt(&client, &session, "+forever");
    next(&events);

    let clone = client.clone();
    drop(client);
    // A clone keeps the connection alive.
    assert!(!clone.is_closed());
    next(&events);
    drop(clone);

    let rest = drain_to_disconnect(&events);
    let exits: Vec<_> = rest
        .iter()
        .filter(|event| matches!(event, Event::Exited { .. }))
        .collect();
    assert_eq!(exits.len(), 1);
    assert!(matches!(exits[0], Event::Exited { expected: true, .. }));
    assert!(matches!(rest.last(), Some(Event::Exited { .. })));
    #[cfg(unix)]
    assert_process_gone(pid);
    #[cfg(not(unix))]
    let _ = pid;
}

#[test]
fn hanging_agent_is_killed_after_the_grace_period() {
    let grace = Duration::from_millis(300);
    let options = ConnectionOptions {
        shutdown_grace: grace,
        ..ConnectionOptions::default()
    };
    let (client, events) = connect_with(fake_agent(), options);
    let session = new_session(&client);
    let pid = client.pid().expect("pid");
    prompt(&client, &session, "+chunks:1 +hang");
    assert_eq!(messages(&[next(&events)]), ["chunk 0"]);

    // A request to a hanging agent can be given up on.
    let result = client
        .new_session("/tmp")
        .wait_timeout(Duration::from_millis(50));
    assert!(matches!(result, Err(Error::Timeout { .. })), "{result:?}");

    let started = Instant::now();
    client.shutdown();
    let (before, exited) = until_exited(&events);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= grace,
        "killed before the grace period: {elapsed:?}"
    );
    assert!(elapsed < TIMEOUT);
    assert!(before.iter().any(|event| matches!(
        event,
        Event::PromptFinished { result: Err(error), .. } if error.is_connection_closed()
    )));
    let Event::Exited { status, expected } = exited else {
        unreachable!()
    };
    assert!(expected);
    #[cfg(unix)]
    {
        assert_eq!(status.expect("status").signal, Some(9));
        assert_process_gone(pid);
    }
    #[cfg(not(unix))]
    let _ = (status, pid);
}

#[cfg(unix)]
#[test]
fn grandchildren_die_with_the_agent() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+spawn_child");
    let (seen, _) = turn(&events);
    let text = messages(&seen).remove(0);
    let child: u32 = text
        .strip_prefix("child:")
        .and_then(|pid| pid.parse().ok())
        .unwrap_or_else(|| panic!("no child pid in {text:?}"));
    assert!(process_exists(child));

    client.shutdown();
    let (_, exited) = until_exited(&events);
    assert!(matches!(exited, Event::Exited { expected: true, .. }));
    assert_process_gone(child);
}

#[cfg(unix)]
#[test]
fn grandchildren_die_when_the_agent_crashes() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+spawn_child +exit:2");
    let (before, exited) = until_exited(&events);
    let text = messages(&before).remove(0);
    let child: u32 = text["child:".len()..].parse().expect("child pid");
    assert!(matches!(
        exited,
        Event::Exited {
            expected: false,
            ..
        }
    ));
    assert_process_gone(child);
    drop(client);
}

#[test]
fn concurrent_callers_from_many_threads() {
    const THREADS: usize = 8;
    const CHUNKS: usize = 5;
    let (client, events) = connect();

    let handles: Vec<_> = (0..THREADS)
        .map(|_| {
            let client = client.clone();
            thread::spawn(move || {
                let session = new_session(&client);
                prompt(&client, &session, &format!("+chunks:{CHUNKS} +tool"));
                // Unrelated requests while turns are running.
                client
                    .set_mode(&session, "plan")
                    .wait_timeout(TIMEOUT)
                    .expect("set_mode");
                session
            })
        })
        .collect();
    let sessions: Vec<SessionId> = handles
        .into_iter()
        .map(|handle| handle.join().expect("caller thread"))
        .collect();
    let unique: std::collections::HashSet<_> = sessions.iter().collect();
    assert_eq!(unique.len(), THREADS);

    let mut texts: HashMap<SessionId, Vec<String>> = HashMap::new();
    let mut finished = 0;
    while finished < THREADS {
        match next(&events) {
            Event::SessionUpdate {
                session,
                update: SessionUpdate::AgentMessageChunk(chunk),
                ..
            } => texts
                .entry(session)
                .or_default()
                .push(chunk.content.as_text().expect("text").to_string()),
            Event::SessionUpdate { .. } => {}
            Event::PromptFinished { result, .. } => {
                assert_eq!(stop_reason(result), StopReason::EndTurn);
                finished += 1;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    let expected: Vec<String> = (0..CHUNKS).map(|i| format!("chunk {i}")).collect();
    for session in &sessions {
        assert_eq!(texts[session], expected, "session {session}");
    }
}

#[test]
fn stderr_lines_become_events() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(
        &client,
        &session,
        "+stderr:first_line +stderr:second +sleep:20",
    );
    // Stdout and stderr are separate pipes, so only the order within stderr
    // is defined.
    let mut lines = Vec::new();
    let mut done = false;
    while lines.len() < 2 || !done {
        match next(&events) {
            Event::Stderr(line) => lines.push(line),
            Event::PromptFinished { .. } => done = true,
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(lines, ["first line", "second"]);
}

#[test]
fn prompt_errors_are_reported_in_prompt_finished() {
    let (client, events) = connect();
    let session = new_session(&client);

    prompt(&client, &session, "+chunks:1 +error");
    let (seen, result) = turn(&events);
    assert_eq!(messages(&seen), ["chunk 0"]);
    let error = result.expect_err("scripted failure");
    assert_eq!(error.code, RpcError::INTERNAL_ERROR);
    assert_eq!(error.message, "scripted failure");
    assert!(!error.is_connection_closed());

    prompt(&client, &session, "+auth_required");
    let (_, result) = turn(&events);
    assert!(result.expect_err("auth").is_auth_required());

    // Unknown stop reasons survive.
    prompt(&client, &session, "+stop:out_of_coffee");
    let (_, result) = turn(&events);
    assert_eq!(
        stop_reason(result),
        StopReason::Other("out_of_coffee".to_string())
    );
    prompt(&client, &session, "+stop:max_turn_requests");
    let (_, result) = turn(&events);
    assert_eq!(stop_reason(result), StopReason::MaxTurnRequests);
}

#[test]
fn remaining_update_kinds_are_typed() {
    let (client, events) = connect();
    let session = new_session(&client);
    prompt(&client, &session, "+plan +updates");
    let (seen, result) = turn(&events);
    assert_eq!(stop_reason(result), StopReason::EndTurn);
    let all = updates(&seen);

    let SessionUpdate::Plan(plan) = all[0] else {
        panic!("expected plan, got {:?}", all[0]);
    };
    assert_eq!(plan.entries.len(), 3);
    assert_eq!(plan.entries[1].content, "Change the code");
    assert_eq!(plan.entries[1].status, PlanEntryStatus::InProgress);

    let SessionUpdate::UserMessageChunk(chunk) = all[1] else {
        panic!("expected user chunk");
    };
    assert_eq!(chunk.content.as_text(), Some("replayed user message"));
    let SessionUpdate::AvailableCommandsUpdate(commands) = all[2] else {
        panic!("expected commands");
    };
    assert_eq!(commands.available_commands[1].name, "review");
    assert_eq!(
        commands.available_commands[1].input,
        Some(json!({"hint": "what to review"}))
    );
    let SessionUpdate::CurrentModeUpdate(mode) = all[3] else {
        panic!("expected mode");
    };
    assert_eq!(mode.current_mode_id.as_str(), "plan");
    let SessionUpdate::ConfigOptionUpdate(config) = all[4] else {
        panic!("expected config");
    };
    assert_eq!(config.config_options[0]["currentValue"], "fake-model-2");
    let SessionUpdate::UsageUpdate(usage) = all[5] else {
        panic!("expected usage");
    };
    assert_eq!((usage.used, usage.size), (1234, 200000));
    assert_eq!(usage.cost.as_ref().expect("cost").currency, "USD");
    let SessionUpdate::SessionInfoUpdate(info) = all[6] else {
        panic!("expected session info");
    };
    assert_eq!(info.title.as_deref(), Some("Fake session"));
    assert_eq!(info.meta, Some(json!({"fake": true})));
    assert_eq!(all.len(), 7);

    // The extension notification is passed through untouched.
    assert_eq!(
        seen.last(),
        Some(&Event::Notification {
            method: "_fake/ping".to_string(),
            params: json!({"sessionId": session}),
        })
    );

    // Every event survives a trip over another RPC boundary.
    for event in &seen {
        let wire = serde_json::to_string(event).expect("serialize event");
        let back: Event = serde_json::from_str(&wire).expect("deserialize event");
        assert_eq!(&back, event);
    }
}

#[test]
fn other_requests_and_agent_errors() {
    let (client, events) = connect();
    let session = new_session(&client);

    client
        .authenticate("whatever")
        .wait_timeout(TIMEOUT)
        .expect("authenticate");

    client
        .set_mode(&session, "plan")
        .wait_timeout(TIMEOUT)
        .expect("set_mode");
    let Event::SessionUpdate {
        update: SessionUpdate::CurrentModeUpdate(mode),
        ..
    } = next(&events)
    else {
        panic!("expected current_mode_update");
    };
    assert_eq!(mode.current_mode_id.as_str(), "plan");

    let result = client.set_mode(&session, "nonsense").wait_timeout(TIMEOUT);
    match result {
        Err(Error::Rpc(error)) => assert_eq!(error.code, RpcError::INVALID_PARAMS),
        other => panic!("expected an RPC error, got {other:?}"),
    }

    let options = client
        .set_config_option(&session, "model", "fake-model-2")
        .wait_timeout(TIMEOUT)
        .expect("set_config_option");
    assert_eq!(options["configOptions"][0]["currentValue"], "fake-model-2");

    // The protocol wants an absolute cwd; the fake agent enforces it.
    let result = client.new_session("relative/dir").wait_timeout(TIMEOUT);
    assert!(matches!(result, Err(Error::Rpc(_))), "{result:?}");

    // Generic escape hatch: an unknown method is the agent's error to report.
    let result = client
        .request::<_, Value>("session/teleport", &json!({}))
        .wait_timeout(TIMEOUT);
    match result {
        Err(Error::Rpc(error)) => assert_eq!(error.code, RpcError::METHOD_NOT_FOUND),
        other => panic!("expected an RPC error, got {other:?}"),
    }

    // A response that does not fit the expected type is an error, not a panic.
    let result = client
        .request::<_, Vec<String>>("authenticate", &json!({"methodId": "x"}))
        .wait_timeout(TIMEOUT);
    assert!(
        matches!(result, Err(Error::InvalidResponse { .. })),
        "{result:?}"
    );

    // The raw channel form, for select loops.
    let receiver = client.new_session(std::env::temp_dir()).into_receiver();
    let raw = receiver.recv_timeout(TIMEOUT).expect("raw response");
    assert!(raw.expect("result")["sessionId"].is_string());
}

//! Tests over in-memory pipes: the fake agent running in a thread, and a
//! hand-played agent that checks the exact bytes the client puts on the wire.

use std::{
    io::{BufRead, BufReader, PipeReader, PipeWriter, Write},
    thread,
    time::Duration,
};

use acp::{
    Client, Connection, ConnectionOptions, ContentBlock, Error, Event,
    Implementation, InitializeRequest, PermissionOutcome, RpcError, SessionId,
    SessionUpdate, StopReason, fake_agent,
};
use crossbeam_channel::{Receiver, RecvTimeoutError};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(30);

fn next(events: &Receiver<Event>) -> Event {
    events.recv_timeout(TIMEOUT).expect("event")
}

/// Starts the fake agent in a thread, connected through OS pipes.
fn in_memory_agent() -> (Client, Receiver<Event>, thread::JoinHandle<i32>) {
    let (agent_stdin, client_writer) = std::io::pipe().expect("pipe");
    let (client_reader, agent_stdout) = std::io::pipe().expect("pipe");
    let agent = thread::spawn(move || {
        fake_agent::run(
            agent_stdin,
            agent_stdout,
            std::io::sink(),
            fake_agent::Config::default(),
        )
    });
    let (client, events) = Connection::from_streams(
        client_reader,
        client_writer,
        ConnectionOptions::default(),
    )
    .expect("connect");
    (client, events, agent)
}

#[test]
fn stream_connection_runs_a_turn_and_shuts_down() {
    let (client, events, agent) = in_memory_agent();
    assert_eq!(client.pid(), None);
    client
        .initialize(InitializeRequest::new(Implementation::new("t", "0")))
        .wait_timeout(TIMEOUT)
        .expect("initialize");
    let session = client
        .new_session("/work")
        .wait_timeout(TIMEOUT)
        .expect("session")
        .session_id;
    client
        .prompt(&session, vec![ContentBlock::text("+chunks:2")])
        .expect("prompt");
    for expected in ["chunk 0", "chunk 1"] {
        let Event::SessionUpdate {
            update: SessionUpdate::AgentMessageChunk(chunk),
            ..
        } = next(&events)
        else {
            panic!("expected a chunk");
        };
        assert_eq!(chunk.content.as_text(), Some(expected));
    }
    let Event::PromptFinished { result, .. } = next(&events) else {
        panic!("expected the end of the turn");
    };
    assert_eq!(result.expect("result").stop_reason, StopReason::EndTurn);

    client.shutdown();
    assert_eq!(
        next(&events),
        Event::Exited {
            status: None,
            expected: true
        }
    );
    assert!(client.wait_exited(TIMEOUT));
    // Closing our writer ended the agent's stdin, so it returned.
    assert_eq!(agent.join().expect("agent thread"), 0);
    drop(client);
    // The reader saw the agent's end of file: all threads are gone.
    assert_eq!(
        events.recv_timeout(TIMEOUT),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn stream_peer_closing_is_an_unexpected_exit() {
    let (client, events, agent) = in_memory_agent();
    client
        .initialize(InitializeRequest::new(Implementation::new("t", "0")))
        .wait_timeout(TIMEOUT)
        .expect("initialize");
    let session = client
        .new_session("/work")
        .wait_timeout(TIMEOUT)
        .expect("session")
        .session_id;
    client
        .prompt(&session, vec![ContentBlock::text("+chunks:1 +exit:5")])
        .expect("prompt");
    assert!(matches!(next(&events), Event::SessionUpdate { .. }));
    let Event::PromptFinished { result, .. } = next(&events) else {
        panic!("expected the failed turn");
    };
    assert!(result.expect_err("closed").is_connection_closed());
    assert_eq!(
        next(&events),
        Event::Exited {
            status: None,
            expected: false
        }
    );
    assert_eq!(agent.join().expect("agent thread"), 5);
    let result = client.new_session("/work").wait_timeout(TIMEOUT);
    assert!(matches!(result, Err(Error::Closed)));
}

/// The agent's side of a hand-played conversation.
struct Wire {
    from_client: BufReader<PipeReader>,
    to_client: PipeWriter,
}

impl Wire {
    fn read(&mut self) -> Value {
        let mut line = String::new();
        let read = self.from_client.read_line(&mut line).expect("read");
        assert!(read > 0, "client closed its writer");
        assert!(line.ends_with('\n'), "message without newline: {line:?}");
        assert!(!line[..line.len() - 1].contains('\n'));
        serde_json::from_str(&line).expect("client sent invalid JSON")
    }

    fn write(&mut self, message: Value) {
        self.write_raw(&format!("{message}\n"));
    }

    fn write_raw(&mut self, text: &str) {
        self.to_client.write_all(text.as_bytes()).expect("write");
        self.to_client.flush().expect("flush");
    }
}

fn wire() -> (Client, Receiver<Event>, Wire) {
    let (from_client, client_writer) = std::io::pipe().expect("pipe");
    let (client_reader, to_client) = std::io::pipe().expect("pipe");
    let (client, events) = Connection::from_streams(
        client_reader,
        client_writer,
        ConnectionOptions::default(),
    )
    .expect("connect");
    let wire = Wire {
        from_client: BufReader::new(from_client),
        to_client,
    };
    (client, events, wire)
}

fn permission_request(id: Value, session: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/request_permission",
        "params": {
            "sessionId": session,
            "toolCall": {"toolCallId": "t1", "title": "Do it"},
            "options": [{"optionId": "yes", "name": "Yes", "kind": "allow_once"}],
            "_meta": {"origin": "test"},
        },
    })
}

#[test]
fn wire_format_and_cancellation_protocol() {
    let (client, events, mut wire) = wire();

    // initialize: version 1, no fs/terminal capabilities.
    let pending = client
        .initialize(InitializeRequest::new(Implementation::new("editor", "1.2")));
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                },
                "clientInfo": {"name": "editor", "version": "1.2"},
            },
        })
    );
    // An agent that insists on a newer protocol is visible to the caller.
    wire.write(json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 2}}));
    let response = pending.wait_timeout(TIMEOUT).expect("initialize");
    assert!(!response.is_supported_version());

    // session/new, answered with CRLF and unknown fields.
    let pending = client.new_session("/work");
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {"cwd": "/work", "mcpServers": []},
        })
    );
    wire.write_raw(
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"s1\",\"models\":{}}}\r\n",
    );
    let s1 = pending.wait_timeout(TIMEOUT).expect("session").session_id;
    assert_eq!(s1, SessionId::new("s1"));
    let s2 = SessionId::new("s2");

    client
        .prompt(&s1, vec![ContentBlock::text("hi")])
        .expect("prompt");
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "session/prompt",
            "params": {
                "sessionId": "s1",
                "prompt": [{"type": "text", "text": "hi"}],
            },
        })
    );

    // Two permission requests, for two sessions, with a string and a number id
    // (the number collides with one of our own request ids on purpose).
    wire.write(permission_request(json!("perm-a"), "s1"));
    wire.write(permission_request(json!(3), "s2"));
    let Event::PermissionRequest {
        request_id: first,
        session,
        meta,
        ..
    } = next(&events)
    else {
        panic!("expected a permission request");
    };
    assert_eq!(session, s1);
    assert_eq!(meta, Some(json!({"origin": "test"})));
    let Event::PermissionRequest {
        request_id: second,
        session,
        ..
    } = next(&events)
    else {
        panic!("expected a permission request");
    };
    assert_eq!(session, s2);
    assert_ne!(first, second);

    // Cancel s1: the notification goes out first, then `cancelled` for the
    // pending request of s1 only.
    assert_eq!(client.cancel(&s1).expect("cancel"), [first]);
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": {"sessionId": "s1"},
        })
    );
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "id": "perm-a",
            "result": {"outcome": {"outcome": "cancelled"}},
        })
    );

    // A request that still arrives for the cancelled turn is answered at once
    // and never shown.
    wire.write(permission_request(json!(77), "s1"));
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "id": 77,
            "result": {"outcome": {"outcome": "cancelled"}},
        })
    );

    // The other session's request is untouched and can be answered.
    client
        .respond_permission(second, PermissionOutcome::selected("yes"))
        .expect("respond");
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "result": {"outcome": {"outcome": "selected", "optionId": "yes"}},
        })
    );

    // The turn ends; the next event is its end, not the hidden request.
    wire.write(json!({
        "jsonrpc": "2.0",
        "id": 3,
        "result": {"stopReason": "cancelled", "_meta": {"k": 1}},
    }));
    let Event::PromptFinished { session, result } = next(&events) else {
        panic!("expected the end of the turn");
    };
    assert_eq!(session, s1);
    let response = result.expect("result");
    assert_eq!(response.stop_reason, StopReason::Cancelled);
    assert_eq!(response.meta, Some(json!({"k": 1})));

    // With the turn over, the session asks normally again.
    wire.write(permission_request(json!(78), "s1"));
    let Event::PermissionRequest { request_id, .. } = next(&events) else {
        panic!("expected a permission request");
    };
    client
        .respond_permission(request_id, PermissionOutcome::Cancelled)
        .expect("respond");
    assert_eq!(wire.read()["id"], 78);

    // Unsupported and malformed requests get proper JSON-RPC errors.
    wire.write(json!({
        "jsonrpc": "2.0", "id": 80, "method": "terminal/create", "params": {},
    }));
    let reply = wire.read();
    assert_eq!(reply["id"], 80);
    assert_eq!(reply["error"]["code"], RpcError::METHOD_NOT_FOUND);
    wire.write(json!({
        "jsonrpc": "2.0",
        "id": "bad",
        "method": "session/request_permission",
        "params": {"sessionId": "s1"},
    }));
    let reply = wire.read();
    assert_eq!(reply["id"], "bad");
    assert_eq!(reply["error"]["code"], RpcError::INVALID_PARAMS);

    // A malformed error object still fails the request.
    let pending = client.authenticate("login");
    assert_eq!(wire.read()["params"], json!({"methodId": "login"}));
    wire.write(json!({"jsonrpc": "2.0", "id": 4, "error": "nope"}));
    match pending.wait_timeout(TIMEOUT) {
        Err(Error::Rpc(error)) => {
            assert_eq!(error.code, RpcError::INTERNAL_ERROR);
            assert_eq!(error.data, Some(json!("nope")));
        }
        other => panic!("expected an RPC error, got {other:?}"),
    }

    // Boolean config options carry their type; notifications have no id.
    let pending = client.set_config_option(&s1, "fast", true);
    assert_eq!(
        wire.read(),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "session/set_config_option",
            "params": {
                "sessionId": "s1", "configId": "fast", "value": true, "type": "boolean",
            },
        })
    );
    client
        .notify("_editor/hello", &json!({"a": 1}))
        .expect("notify");
    assert_eq!(
        wire.read(),
        json!({"jsonrpc": "2.0", "method": "_editor/hello", "params": {"a": 1}})
    );

    // The agent goes away: the pending request fails, nothing hangs.
    drop(wire);
    assert!(matches!(pending.wait_timeout(TIMEOUT), Err(Error::Closed)));
    assert_eq!(
        next(&events),
        Event::Exited {
            status: None,
            expected: false
        }
    );
    drop(client);
    assert_eq!(
        events.recv_timeout(TIMEOUT),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn stream_shutdown_closes_the_writer() {
    let (client, events, mut wire) = wire();
    let pending = client.new_session("/work");
    assert_eq!(wire.read()["method"], "session/new");
    client.shutdown();
    assert_eq!(
        next(&events),
        Event::Exited {
            status: None,
            expected: true
        }
    );
    assert!(matches!(pending.wait_timeout(TIMEOUT), Err(Error::Closed)));
    // The agent sees end of file on its input.
    let mut rest = String::new();
    assert_eq!(wire.from_client.read_line(&mut rest).expect("read"), 0);
}

#[test]
fn fake_agent_binary_can_be_located() {
    let path = fake_agent::binary_path().expect("fake_acp_agent next to the tests");
    assert_eq!(
        path.canonicalize().expect("canonical"),
        std::path::Path::new(env!("CARGO_BIN_EXE_fake_acp_agent"))
            .canonicalize()
            .expect("canonical")
    );
}

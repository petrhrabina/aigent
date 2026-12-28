//! Requests the peer sends, over pipes with the test as the peer.

use std::{
    io::{BufRead, BufReader, PipeReader, PipeWriter, Write},
    time::Duration,
};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jsonrpc::{
    Client, ConnectionOptions, ExitStatus, Handler, Peer, Responder, RpcError,
};
use serde_json::{Value, json};

/// Hands the requests to the test, which answers them when it likes.
struct Later(Sender<(String, Responder)>);

impl Handler for Later {
    fn request(&self, method: &str, _params: Value, responder: Responder) {
        self.0.send((method.to_string(), responder)).unwrap();
    }

    fn notification(&self, method: String, _params: Value) {
        panic!("{method}");
    }

    fn exited(&self, _status: Option<ExitStatus>, _expected: bool) {}
}

struct Wire {
    client: Client,
    requests: Receiver<(String, Responder)>,
    from_client: BufReader<PipeReader>,
    to_client: PipeWriter,
}

fn wire() -> Wire {
    let (from_client, writer) = std::io::pipe().unwrap();
    let (reader, to_client) = std::io::pipe().unwrap();
    let (sender, requests) = unbounded();
    let peer = Peer {
        log: "test",
        noun: "peer",
    };
    let options = ConnectionOptions::default();
    let client =
        Client::connect(reader, writer, peer, options, Later(sender)).unwrap();
    Wire {
        client,
        requests,
        from_client: BufReader::new(from_client),
        to_client,
    }
}

impl Wire {
    fn ask(&mut self, id: Value, method: &str) -> Responder {
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method});
        writeln!(self.to_client, "{message}").unwrap();
        let request = self.requests.recv_timeout(Duration::from_secs(30));
        let (of, responder) = request.unwrap();
        assert_eq!(of, method);
        responder
    }

    fn read(&mut self) -> Option<Value> {
        let mut line = String::new();
        let read = self.from_client.read_line(&mut line).unwrap();
        (read > 0).then(|| serde_json::from_str(&line).unwrap())
    }
}

#[test]
fn requests_are_answered_later_in_any_order_from_any_thread() {
    let mut wire = wire();
    let first = wire.ask(json!("a"), "first");
    // The first one is not answered, and the next one comes all the same.
    let second = wire.ask(json!(2), "second");
    std::thread::spawn(move || second.respond(Ok(json!({"n": 2}))))
        .join()
        .unwrap();
    assert_eq!(
        wire.read(),
        Some(json!({"jsonrpc": "2.0", "id": 2, "result": {"n": 2}}))
    );
    first.respond(Err(RpcError::new(-32000, "no")));
    assert_eq!(
        wire.read(),
        Some(json!({
            "jsonrpc": "2.0", "id": "a", "error": {"code": -32000, "message": "no"},
        }))
    );
}

#[test]
fn a_request_nobody_answers_is_answered_with_an_error() {
    let mut wire = wire();
    drop(wire.ask(json!(1), "forgotten"));
    let answer = wire.read().unwrap();
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["error"]["code"], RpcError::INTERNAL_ERROR);
}

#[test]
fn nothing_is_sent_after_the_shutdown() {
    let mut wire = wire();
    let late = wire.ask(json!(1), "late");
    wire.client.shutdown();
    late.respond(Ok(json!({})));
    assert_eq!(wire.read(), None);
}

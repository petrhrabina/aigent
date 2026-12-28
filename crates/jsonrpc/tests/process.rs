//! The process of the peer and what it writes, with shell scripts as the peer.
#![cfg(unix)]

use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jsonrpc::{
    Client, Command, ConnectionOptions, Error, ExitStatus, Handler, Peer, Responder,
    RpcError,
};
use serde_json::{Value, json};

/// Upper bound for anything that should happen at once.
const TIMEOUT: Duration = Duration::from_secs(30);

const PEER: Peer = Peer {
    log: "test",
    noun: "peer",
};

#[derive(Debug, PartialEq)]
enum Seen {
    Told(String, Value),
    Exited { code: Option<i32>, expected: bool },
}

struct Tell(Sender<Seen>);

impl Handler for Tell {
    fn request(&self, method: &str, _params: Value, _responder: Responder) {
        panic!("{method}");
    }

    fn notification(&self, method: String, params: Value) {
        let _ = self.0.send(Seen::Told(method, params));
    }

    fn exited(&self, status: Option<ExitStatus>, expected: bool) {
        let code = status.and_then(|status| status.code);
        let _ = self.0.send(Seen::Exited { code, expected });
    }
}

fn script(text: &str, options: ConnectionOptions) -> (Client, Receiver<Seen>) {
    let (sender, seen) = unbounded();
    let command = Command::new("/bin/sh").args(["-c", text]);
    let client = Client::spawn(&command, PEER, options, Tell(sender)).unwrap();
    (client, seen)
}

fn start(text: &str) -> (Client, Receiver<Seen>) {
    script(text, ConnectionOptions::default())
}

fn impatient() -> ConnectionOptions {
    ConnectionOptions {
        shutdown_grace: Duration::from_millis(100),
        ..ConnectionOptions::default()
    }
}

fn next(seen: &Receiver<Seen>) -> Seen {
    seen.recv_timeout(TIMEOUT).expect("something happens")
}

/// The number the script told of the process it started.
fn child(seen: &Receiver<Seen>) -> i32 {
    match next(seen) {
        Seen::Told(_, pid) => pid.as_i64().expect("a pid") as i32,
        other => panic!("{other:?}"),
    }
}

fn wait_until_gone(pid: i32) {
    let deadline = Instant::now() + TIMEOUT;
    // SAFETY: signal 0 only asks whether the process is there.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(Instant::now() < deadline, "{pid} still runs");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Starts a process that would outlive the script, and tells its number.
const WITH_CHILD: &str =
    r#"sleep 600 & echo "{\"method\":\"child\",\"params\":$!}"; "#;

#[test]
fn lines_that_are_no_messages_are_skipped() {
    let (_client, seen) = start(
        r#"echo hello; echo '[1]'; echo '{"method":7}'; echo '{}'; echo noise >&2
        echo '{"method":"after","params":1}'"#,
    );
    assert_eq!(next(&seen), Seen::Told("after".to_string(), json!(1)));
}

#[test]
fn a_line_over_the_limit_is_skipped_and_one_under_it_arrives() {
    let options = ConnectionOptions {
        max_line_bytes: 1000,
        ..ConnectionOptions::default()
    };
    let (_client, seen) = script(
        r#"long() { printf '{"method":"%s","params":"' $1; printf "%0$2d" 0; echo '"}'; }
        long over 5000; long under 500"#,
        options,
    );
    assert_eq!(
        next(&seen),
        Seen::Told("under".to_string(), json!("0".repeat(500)))
    );
}

#[test]
fn the_requests_fail_when_the_process_dies() {
    let (client, seen) = start("read line; exit 3");
    let (sender, answers) = unbounded();
    let sent = client.request_with("ask", json!({}), move |answer| {
        sender.send(answer).unwrap();
    });
    sent.unwrap();
    let answer: Result<Value, RpcError> = answers.recv_timeout(TIMEOUT).unwrap();
    assert!(answer.unwrap_err().is_connection_closed());
    let exited = Seen::Exited {
        code: Some(3),
        expected: false,
    };
    assert_eq!(next(&seen), exited);
    assert!(client.wait_exited(TIMEOUT) && client.is_closed());
    let late = client.request_with("ask", json!({}), |_| panic!("answered"));
    assert!(matches!(late, Err(Error::Closed)));
}

#[test]
fn requests_from_many_threads_get_their_own_answers() {
    // Answers each request with its parameters.
    let (client, _seen) = start(
        r#"while read -r line; do
            id=${line#*\"id\":}; id=${id%%[,\}]*}
            n=${line#*\"n\":}; n=${n%%[,\}]*}
            echo "{\"id\":$id,\"result\":$n}"
        done"#,
    );
    let (sender, answers) = unbounded();
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let (client, sender) = (client.clone(), sender.clone());
            scope.spawn(move || {
                for n in (0..20).map(|n| thread * 100 + n) {
                    let sender = sender.clone();
                    let done = move |answer| sender.send((n, answer)).unwrap();
                    client.request_with("echo", json!({"n": n}), done).unwrap();
                }
            });
        }
    });
    for _ in 0..160 {
        let (n, answer) = answers.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(answer.unwrap(), json!(n));
    }
}

#[test]
fn a_program_that_is_not_there_is_an_error() {
    let command = Command::new("/nonexistent/no-such-program");
    let (sender, _seen) = unbounded();
    let options = ConnectionOptions::default();
    let failed = Client::spawn(&command, PEER, options, Tell(sender)).unwrap_err();
    assert!(
        failed.to_string().contains("/nonexistent/no-such-program"),
        "{failed}"
    );
}

#[test]
fn the_shutdown_and_the_drop_of_the_client_let_the_process_leave() {
    let left = Seen::Exited {
        code: Some(5),
        expected: true,
    };
    let (client, seen) = start("cat; exit 5");
    client.shutdown();
    assert_eq!(next(&seen), left);

    let (client, seen) = start("cat; exit 5");
    drop(client);
    assert_eq!(next(&seen), left);
}

#[test]
fn a_process_that_does_not_leave_is_killed_with_what_it_started() {
    let (client, seen) =
        script(&format!("{WITH_CHILD} exec sleep 600"), impatient());
    let child = child(&seen);
    client.shutdown();
    let killed = Seen::Exited {
        code: None,
        expected: true,
    };
    assert_eq!(next(&seen), killed);
    wait_until_gone(child);
}

#[test]
fn what_a_process_started_dies_with_it() {
    let (_client, seen) = start(&format!("{WITH_CHILD} exit 1"));
    let child = child(&seen);
    let died = Seen::Exited {
        code: Some(1),
        expected: false,
    };
    assert_eq!(next(&seen), died);
    wait_until_gone(child);
}

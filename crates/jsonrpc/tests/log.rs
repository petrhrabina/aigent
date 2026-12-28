//! What is logged about a peer, and how loud. ERROR is for faults of Aigent itself, so nothing a
//! peer does is one, and an end that was asked for is no warning either.
#![cfg(unix)]

use std::{
    io::Write,
    sync::{Mutex, Once},
    time::Duration,
};

use jsonrpc::{
    Client, Command, ConnectionOptions, ExitStatus, Handler, Peer, Responder,
};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(30);

/// The log of all tests. Each has a peer of its own, whose name starts its lines.
static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Log;

impl Write for Log {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        LOG.lock().unwrap().write(line)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Deaf;

impl Handler for Deaf {
    fn request(&self, _method: &str, _params: Value, _responder: Responder) {}
    fn notification(&self, _method: String, _params: Value) {}
    fn exited(&self, _status: Option<ExitStatus>, _expected: bool) {}
}

fn start(name: &'static str, script: &str, options: ConnectionOptions) -> Client {
    static START: Once = Once::new();
    START.call_once(|| {
        tracing_subscriber::fmt()
            .with_writer(|| Log)
            .with_ansi(false)
            .without_time()
            .with_target(false)
            .init();
    });
    let peer = Peer {
        log: name,
        noun: "peer",
    };
    let command = Command::new("/bin/sh").args(["-c", script]);
    Client::spawn(&command, peer, options, Deaf).unwrap()
}

/// The lines about the peer `name` at `level`.
fn logged(name: &str, level: &str) -> Vec<String> {
    let log = String::from_utf8_lossy(&LOG.lock().unwrap()).into_owned();
    let start = format!("{level} {name}: ");
    log.lines()
        .filter_map(|line| line.trim_start().strip_prefix(&start))
        .map(str::to_string)
        .collect()
}

/// The warnings about the peer, which has no errors.
fn warnings(name: &str) -> Vec<String> {
    assert_eq!(logged(name, "ERROR"), Vec::<String>::new());
    logged(name, "WARN")
}

#[test]
fn a_start_and_an_end_that_was_asked_for_are_no_warnings() {
    let client = start("clean", "cat", ConnectionOptions::default());
    client.shutdown();
    assert!(client.wait_exited(TIMEOUT));
    assert_eq!(warnings("clean"), Vec::<String>::new());
    let info = logged("clean", "INFO");
    assert!(info.iter().any(|line| line.starts_with("started peer")));
    assert!(info.iter().any(|line| line.starts_with("peer stopped")));
}

#[test]
fn what_a_peer_does_wrong_is_a_warning() {
    let options = ConnectionOptions {
        max_line_bytes: 1000,
        ..ConnectionOptions::default()
    };
    let script = r#"echo odd >&2; echo garbage; echo '[1]'; echo '{}'
        echo '{"method":7}'; echo '{"id":99,"result":1}'; printf '%05000d\n' 0; cat"#;
    let client = start("noisy", script, options);
    // It leaves by itself, so everything it said was read by then.
    client.shutdown();
    assert!(client.wait_exited(TIMEOUT));
    let warnings = warnings("noisy");
    for part in [
        "peer stderr: odd",
        "non-JSON line",
        "not an object",
        "without id and method",
        "non-string method",
        "response with unknown id",
        "skipping line of",
    ] {
        let has = warnings.iter().any(|line| line.contains(part));
        assert!(has, "{part}: {warnings:?}");
    }
}

#[test]
fn a_crash_is_one_warning() {
    let client = start("crash", "exit 9", ConnectionOptions::default());
    assert!(client.wait_exited(TIMEOUT));
    let warnings = warnings("crash");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("exited unexpectedly (exit code 9)"),
        "{warnings:?}"
    );
}

#[test]
fn a_peer_that_has_to_be_killed_is_one_warning() {
    let options = ConnectionOptions {
        shutdown_grace: Duration::from_millis(100),
        ..ConnectionOptions::default()
    };
    let client = start("hung", "exec sleep 600", options);
    client.shutdown();
    assert!(client.wait_exited(TIMEOUT));
    let warnings = warnings("hung");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("did not exit within"), "{warnings:?}");
}

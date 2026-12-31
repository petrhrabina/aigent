//! What the tests of the plugins are made of, here and in `document`, whose tests run
//! the servers that a plugin starts.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::sync::atomic::Ordering;
use std::time::Duration;

use process::Environment;
use serde_json::{Value, json};

/// Has the servers of the proxies that start from now on end so long after their last file was closed.
pub fn end_servers_after(rest: Duration) {
    let rest = u64::try_from(rest.as_millis()).unwrap_or(u64::MAX);
    crate::catalog::REST.store(rest, Ordering::Relaxed);
}

/// A volt that answers `initialize`, so that Lapce sends it a second message, and tells of each
/// message once it has read its stdin until nothing is left. Then it does what `end` says.
///
/// # Panics
///
/// Never, the texts are its own.
#[must_use]
pub fn volt(end: &str) -> String {
    let answer =
        json!({ "jsonrpc": "2.0", "id": 0, "result": { "capabilities": {} } });
    let told = json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": { "type": 3, "message": "message 0" },
    });
    let (answer, told) = (answer.to_string(), told.to_string());
    let digit = 4096 + told.find("message 0").unwrap() + "message ".len();
    let (answer_len, told_len) = (answer.len(), told.len());
    let quoted = |text: &str| text.replace('"', "\\\"");
    let (answer, told) = (quoted(&answer), quoted(&told));
    format!(
        r#"(module
  (import "wasi_snapshot_preview1" "fd_read"
    (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (import "lapce" "host_handle_rpc" (func $host_handle_rpc))
  (memory (export "memory") 2)
  (data (i32.const 2048) "{answer}")
  (data (i32.const 4096) "{told}")
  (global $messages (mut i32) (i32.const 0))
  (func $send (param $text i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $text))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write
      (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
    (call $host_handle_rpc))
  (func $read (result i32)
    (local $all i32)
    (loop $more
      (i32.store (i32.const 0) (i32.const 65536))
      (i32.store (i32.const 4) (i32.const 65536))
      (drop (call $fd_read
        (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
      (local.set $all (i32.add (local.get $all) (i32.load (i32.const 8))))
      (br_if $more (i32.load (i32.const 8))))
    (local.get $all))
  (func (export "handle_rpc")
    (if (i32.eqz (call $read)) (then return))
    (global.set $messages (i32.add (global.get $messages) (i32.const 1)))
    (i32.store8 (i32.const {digit})
      (i32.add (i32.const 48) (global.get $messages)))
    (call $send (i32.const 4096) (i32.const {told_len}))
    (if (i32.eq (global.get $messages) (i32.const 1))
      (then (call $send (i32.const 2048) (i32.const {answer_len}))))
    {end}))"#
    )
}

/// Whether this is the process that runs `test` alone. If not, runs it in one and fails with it:
/// for a test that has folders of its own for all of Lapce, or can end the process.
///
/// # Panics
///
/// Panics when the test fails in its own process, or when there is none of this name.
#[must_use]
pub fn is_alone(test: &str) -> bool {
    const ALONE: &str = "LAPCE_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let output = Environment::inherited()
        .command(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(ALONE, "1")
        .output()
        .unwrap();
    let words = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let (told, errors) = (words(&output.stdout), words(&output.stderr));
    let status = output.status;
    assert!(status.success(), "{status}\n{told}\n{errors}");
    assert!(told.contains("1 passed"), "no such test: {told}");
    false
}

/// A volt that does `then` at its message number `at`, or at each for 0, with that message at
/// [`READ`] and its length in `$len`. It has `texts` in its memory, and answers `initialize` before
/// all else. `wasi` is the name it knows WASI by.
///
/// It can call `$tell`, for Lapce to show a text, `$write` and `$read_all` on a file, and
/// `$write_file` for a file of its folder.
#[must_use]
pub fn volt_that(wasi: &str, at: u32, texts: &[(u32, &str)], then: &str) -> String {
    volt_able_to(&json!({}), wasi, at, texts, then)
}

/// The same for a volt that is a server itself, which says that it can do `capabilities`.
#[must_use]
pub fn volt_able_to(
    capabilities: &Value,
    wasi: &str,
    at: u32,
    texts: &[(u32, &str)],
    then: &str,
) -> String {
    let quoted = |text: &str| text.replace('"', "\\\"");
    let texts = texts.iter().map(|(place, text)| {
        format!("  (data (i32.const {place}) \"{}\")\n", quoted(text))
    });
    let texts = texts.collect::<Vec<_>>().concat();
    let result = json!({ "capabilities": capabilities });
    let answer = json!({ "jsonrpc": "2.0", "id": 0, "result": result }).to_string();
    let before = r#"{"jsonrpc":"2.0","method":"window/showMessage","params":{"type":3,"message":""#;
    let after = "\"}}";
    format!(
        r#"(module
  (import "{wasi}" "fd_read"
    (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "{wasi}" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "{wasi}" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "{wasi}" "fd_prestat_dir_name"
    (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "{wasi}" "path_open" (func $path_open
    (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "{wasi}" "environ_sizes_get"
    (func $environ_sizes_get (param i32 i32) (result i32)))
  (import "{wasi}" "environ_get"
    (func $environ_get (param i32 i32) (result i32)))
  (import "lapce" "host_handle_rpc" (func $host_handle_rpc))
  (import "lapce" "host_handle_stderr" (func $host_handle_stderr))
  (import "wasi_experimental_http" "req" (func $http_req
    (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_experimental_http" "body_read"
    (func $http_body_read (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 64)
  (data (i32.const 1024) "{before}")
  (data (i32.const 2048) "{after}")
  (data (i32.const 3072) "{answer}")
{texts}
  (global $messages (mut i32) (i32.const 0))
  (global $len (mut i32) (i32.const 0))
  (func $need_none (param $error i32)
    (if (local.get $error) (then unreachable)))
  ;; As Rust's own does, until all is written.
  (func $write (param $file i32) (param $text i32) (param $len i32)
    (loop $more
      (i32.store (i32.const 0) (local.get $text))
      (i32.store (i32.const 4) (local.get $len))
      (call $need_none (call $fd_write
        (local.get $file) (i32.const 0) (i32.const 1) (i32.const 8)))
      (local.set $text (i32.add (local.get $text) (i32.load (i32.const 8))))
      (local.set $len (i32.sub (local.get $len) (i32.load (i32.const 8))))
      (br_if $more (local.get $len))))
  (func $tell (param $text i32) (param $len i32)
    (call $write (i32.const 1) (i32.const 1024) (i32.const {before_len}))
    (call $write (i32.const 1) (local.get $text) (local.get $len))
    (call $write (i32.const 1) (i32.const 2048) (i32.const {after_len}))
    (call $host_handle_rpc))
  (func $read_all (param $file i32) (param $to i32) (result i32)
    (local $all i32)
    (loop $more
      (i32.store (i32.const 0) (i32.add (local.get $to) (local.get $all)))
      (i32.store (i32.const 4) (i32.const 100000))
      (call $need_none (call $fd_read
        (local.get $file) (i32.const 0) (i32.const 1) (i32.const 8)))
      (local.set $all (i32.add (local.get $all) (i32.load (i32.const 8))))
      (br_if $more (i32.load (i32.const 8))))
    (local.get $all))
  ;; Opens a path of the folder, to make it anew or to read it, and gives the error.
  (func $open (param $path i32) (param $len i32) (param $to_write i32)
      (result i32)
    (call $path_open (i32.const 3) (i32.const 0)
      (local.get $path) (local.get $len)
      (if (result i32) (local.get $to_write)
        (then (i32.const 9)) (else (i32.const 0)))
      (if (result i64) (local.get $to_write)
        (then (i64.const 64)) (else (i64.const 2)))
      (i64.const 0) (i32.const 0) (i32.const 12)))
  (func $write_file (param $path i32) (param $path_len i32)
      (param $text i32) (param $len i32)
    (call $need_none (call $open
      (local.get $path) (local.get $path_len) (i32.const 1)))
    (call $write (i32.load (i32.const 12)) (local.get $text) (local.get $len))
    (call $need_none (call $fd_close (i32.load (i32.const 12)))))
  (func (export "handle_rpc")
    (global.set $messages (i32.add (global.get $messages) (i32.const 1)))
    (global.set $len (call $read_all (i32.const 0) (i32.const {READ})))
    (if (i32.eq (global.get $messages) (i32.const 1))
      (then
        (call $write (i32.const 1) (i32.const 3072) (i32.const {answer_len}))
        (call $host_handle_rpc)))
    (if (select (i32.eq (global.get $messages) (i32.const {at}))
        (i32.const 1) (i32.const {at}))
      (then
{then}))))"#,
        before_len = before.len(),
        after_len = after.len(),
        answer_len = answer.len(),
        before = quoted(before),
        after = quoted(after),
        answer = quoted(&answer),
    )
}

/// Where a volt of [`volt_that`] has the message that it was given.
pub const READ: u32 = 1 << 20;

//! The way out of the fake bridge.

use std::io::{Write, stdout};

use serde_json::{Value, json};

/// Sends `message`. Any thread may.
pub(crate) fn write(mut message: Value) {
    message["jsonrpc"] = json!("2.0");
    let mut out = stdout().lock();
    writeln!(out, "{message}").expect("write");
    out.flush().expect("flush");
}

//! What goes to the process with the SDK, and the answers to what it asks.

use std::sync::mpsc::Sender;

use serde_json::{Value, json};

use crate::{Error, Result, dropped};

/// The way to the input of the process, which is open as long as somebody has a copy.
#[derive(Clone)]
pub(crate) struct Outgoing(Sender<Vec<u8>>);

impl Outgoing {
    pub(crate) fn new(lines: Sender<Vec<u8>>) -> Self {
        Self(lines)
    }

    pub(crate) fn send(&self, mut message: Value) -> Result<()> {
        message["jsonrpc"] = "2.0".into();

        let mut line = serde_json::to_vec(&message)?;

        line.push(b'\n');
        self.0.send(line).map_err(|_| Error::Ended)
    }

    pub(crate) fn respond(&self, id: u64, result: &Value) {
        // When the sidecar is gone, nobody waits for the answer.
        dropped::failed(
            self.send(json!({ "id": id, "result": result })),
            "an answer to the sidecar was not sent",
        );
    }
}

/// The answer to a question. Dropped, it sends the one for when nobody answered.
#[derive(Default)]
pub(crate) struct Reply {
    asked: Option<(Outgoing, u64)>,
    otherwise: Value,
}

impl Reply {
    pub(crate) fn new(outgoing: &Outgoing, id: u64) -> Self {
        Self {
            asked: Some((outgoing.clone(), id)),
            otherwise: Value::Null,
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.asked.as_ref().map_or(0, |(_, id)| *id)
    }

    pub(crate) fn or(mut self, otherwise: Value) -> Self {
        self.otherwise = otherwise;
        self
    }

    pub(crate) fn send(mut self, answer: &Value) {
        if let Some((outgoing, id)) = self.asked.take() {
            outgoing.respond(id, answer);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some((outgoing, id)) = self.asked.take() {
            outgoing.respond(id, &self.otherwise);
        }
    }
}

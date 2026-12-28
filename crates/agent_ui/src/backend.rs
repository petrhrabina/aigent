//! The panel's way to the threads: the service `agent` of the bridge.
//!
//! The panel speaks the protocol of `docs/bridge-protocol.md` and nothing else. It sends requests
//! through a [`ThreadBackend`] and is told the rest with [`bridge::Event`]s.

use bridge::{Method, RpcError};
use serde::Deserialize;
use serde_json::Value;

/// Takes the answer to a request.
pub type Answered = Box<dyn FnOnce(Result<Value, RpcError>)>;

/// Carries the panel's requests to who can do them. Calls must not wait: the panel makes them on
/// the UI thread.
pub trait ThreadBackend {
    /// Whether the settings say how to start the bridge. Without that the panel sends nothing
    /// that needs an agent and tells the user what to do. Reactive.
    fn is_set_up(&self) -> bool {
        true
    }

    /// Sends the request `method` and calls `done` with the answer, exactly once, maybe before
    /// this returns. What was told before the answer has been handled by then.
    fn request(&self, method: &'static str, params: Value, done: Answered);

    /// Answers what was asked with [`bridge::Event::Asked`] under `id`.
    fn answer(&self, id: u64, answer: Value);
}

/// Sends a request of the protocol with its types.
pub(crate) fn request<M: Method>(
    backend: &dyn ThreadBackend,
    params: &M,
    done: impl FnOnce(Result<M::Result, RpcError>) + 'static,
) {
    let params = match serde_json::to_value(params) {
        Ok(params) => params,
        Err(err) => {
            tracing::error!("agent_ui: `{}` cannot be sent: {err}", M::NAME);
            return;
        }
    };
    let done = move |answer: Result<Value, RpcError>| {
        done(answer.and_then(|value| {
            M::Result::deserialize(&value).map_err(|err| {
                tracing::warn!("agent_ui: the answer to `{}`: {err}", M::NAME);
                RpcError::new(
                    RpcError::INVALID_MESSAGE,
                    format!("unexpected answer to `{}`: {err}", M::NAME),
                )
            })
        }))
    };
    backend.request(M::NAME, params, Box::new(done));
}

/// Answers a question with a type of the protocol.
pub(crate) fn answer<M: Method>(
    backend: &dyn ThreadBackend,
    id: u64,
    result: &M::Result,
) {
    match serde_json::to_value(result) {
        Ok(value) => backend.answer(id, value),
        Err(err) => {
            tracing::error!("agent_ui: an answer cannot be sent: {err}")
        }
    }
}

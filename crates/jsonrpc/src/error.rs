//! The error object of JSON-RPC 2.0 and the error type of this crate.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Peer;

/// A JSON-RPC error, either sent by the peer or synthesised locally when a
/// request could not be completed (see [`RpcError::CONNECTION_CLOSED`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    /// Error code. Negative codes from -32768 to -32000 are JSON-RPC's.
    #[serde(default)]
    pub code: i64,
    /// Short description.
    #[serde(default)]
    pub message: String,
    /// Additional data from the peer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    /// JSON-RPC: the method does not exist.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// JSON-RPC: invalid method parameters.
    pub const INVALID_PARAMS: i64 = -32602;
    /// JSON-RPC: internal error.
    pub const INTERNAL_ERROR: i64 = -32603;
    /// ACP: the agent wants `authenticate` first.
    pub(crate) const AUTH_REQUIRED: i64 = -32000;
    /// Local, never on the wire: the connection ended (the peer exited, pipe
    /// broke or the client shut down) before the response arrived.
    pub const CONNECTION_CLOSED: i64 = -1;
    /// Local, never on the wire: the peer's response did not have the
    /// expected shape, or the request could not be serialised.
    pub const INVALID_MESSAGE: i64 = -2;

    /// Creates an error without data.
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// The error of a request whose connection to `peer` ended.
    pub fn connection_closed(peer: Peer) -> Self {
        Self::new(
            Self::CONNECTION_CLOSED,
            format!("connection to the {} is closed", peer.noun),
        )
    }

    /// Whether this error was synthesised because the connection ended.
    pub fn is_connection_closed(&self) -> bool {
        self.code == Self::CONNECTION_CLOSED
    }

    /// Whether the agent asks for authentication.
    pub fn is_auth_required(&self) -> bool {
        self.code == Self::AUTH_REQUIRED
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (code {})", self.message, self.code)
    }
}

impl std::error::Error for RpcError {}

/// Everything that can go wrong when talking to a peer.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The program could not be started.
    #[error("could not start `{program}`: {source}")]
    Spawn {
        /// The program that was to be started.
        program: String,
        /// The operating system error.
        #[source]
        source: std::io::Error,
    },
    /// A helper thread could not be started.
    #[error("could not start a thread for the connection: {0}")]
    Thread(#[source] std::io::Error),
    /// The connection is closed: the peer exited, a pipe broke or
    /// [`Client::shutdown`](crate::Client::shutdown) was called.
    #[error("the connection is closed")]
    Closed,
    /// The peer answered the request with an error.
    #[error("{0}")]
    Rpc(#[source] RpcError),
    /// The answer to `method` did not have the expected shape.
    #[error("unexpected response to `{method}`: {source}")]
    InvalidResponse {
        /// The method that was called.
        method: String,
        /// The decoding error.
        #[source]
        source: serde_json::Error,
    },
    /// The parameters of `method` could not be turned into JSON.
    #[error("could not serialise the parameters of `{method}`: {source}")]
    Serialize {
        /// The method that was to be called.
        method: String,
        /// The encoding error.
        #[source]
        source: serde_json::Error,
    },
    /// No response arrived within the time given to
    /// [`PendingResponse::wait_timeout`](crate::PendingResponse::wait_timeout).
    #[error("timed out waiting for the response to `{method}`")]
    Timeout {
        /// The method that was called.
        method: String,
    },
}

impl From<RpcError> for Error {
    fn from(error: RpcError) -> Self {
        if error.is_connection_closed() {
            Self::Closed
        } else {
            Self::Rpc(error)
        }
    }
}

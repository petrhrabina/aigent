//! The error type of this crate.

use jsonrpc::RpcError;

use crate::types::PermissionRequestId;

/// Everything that can go wrong when talking to an agent.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The agent program could not be started.
    #[error("could not start agent `{program}`: {source}")]
    Spawn {
        /// The program that was to be started.
        program: String,
        /// The operating system error.
        #[source]
        source: std::io::Error,
    },
    /// A helper thread could not be started.
    #[error("could not start a thread for the agent connection: {0}")]
    Thread(#[source] std::io::Error),
    /// The connection is closed: the agent exited, a pipe broke or
    /// [`Client::shutdown`](crate::Client::shutdown) was called.
    #[error("connection to the agent is closed")]
    Closed,
    /// The agent answered the request with an error.
    #[error("agent returned an error: {0}")]
    Rpc(#[source] RpcError),
    /// The agent's answer to `method` did not have the expected shape.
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
    /// The permission request is not pending: it was already answered,
    /// cancelled together with its turn, or never existed.
    #[error("permission request {0} is not pending")]
    UnknownPermissionRequest(PermissionRequestId),
}

impl From<jsonrpc::Error> for Error {
    fn from(error: jsonrpc::Error) -> Self {
        match error {
            jsonrpc::Error::Spawn { program, source } => {
                Self::Spawn { program, source }
            }
            jsonrpc::Error::Thread(source) => Self::Thread(source),
            jsonrpc::Error::Closed => Self::Closed,
            jsonrpc::Error::Rpc(error) => Self::Rpc(error),
            jsonrpc::Error::InvalidResponse { method, source } => {
                Self::InvalidResponse { method, source }
            }
            jsonrpc::Error::Serialize { method, source } => {
                Self::Serialize { method, source }
            }
            jsonrpc::Error::Timeout { method } => Self::Timeout { method },
        }
    }
}

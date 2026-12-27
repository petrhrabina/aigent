//! The coding agent of the editor, without any UI code.
//!
//! The "Agent" panel (crate `agent_ui`) never owns the connection to the
//! agent. It sends [`AgentRequest`]s and is fed [`AgentEvent`]s; both are
//! plain serializable data, so the editor carries them over its RPC between
//! the UI and its backend process (the proxy), which may run on another
//! machine.
//!
//! * [`AgentRequest`], [`AgentEvent`], [`AgentStart`], [`FailedRequest`]: the
//!   messages.
//! * [`AgentBackend`]: the panel's way to send a request; any
//!   `Fn(AgentRequest)` is one.
//! * [`LocalBackend`]: the owner of the connection. It runs the agent as a
//!   child process through the crate `acp` and reports everything through
//!   one closure. The proxy holds one per workspace.
//!
//! The crate depends on no UI toolkit: the proxy is built from it.

#![warn(missing_docs)]

mod local_backend;
mod protocol;

pub use acp::AgentCommand;
pub use local_backend::{LocalBackend, LocalBackendOptions};
pub use protocol::{
    AgentBackend, AgentEvent, AgentRequest, AgentStart, FailedRequest,
};

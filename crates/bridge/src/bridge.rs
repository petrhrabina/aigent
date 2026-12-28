//! The protocol between Aigent and the bridge, the process that runs what Rust cannot. Its
//! contract is `docs/bridge-protocol.md`, with an example of each message in `fixtures/`.
//!
//! * The messages are in [`agent`], [`docs`], [`workflow`] and [`Initialize`]. A request is a
//!   struct of its parameters that implements [`Method`]; [`Notification`] has every
//!   notification.
//! * [`Client`] runs the process: the first [`Request`] starts it, and so does the first one
//!   after it ended. All that happens comes back as [`Event`]s, in order. What the bridge
//!   asks is an [`Event::Asked`], answered by [`Client::answer`].
//!
//! What a thread says and asks is in [`session`]. It has the shape of the Agent Client Protocol.

pub mod agent;
mod client;
pub mod docs;
#[cfg(feature = "test-support")]
pub mod fake_bridge;
#[cfg(feature = "test-support")]
pub mod fake_workflow;
mod method;
mod protocol;
pub mod session;
mod wire;
pub mod workflow;

pub use client::{Client, Launch};
pub use jsonrpc::{Command, RpcError};
pub use method::{Done, Method};
pub use protocol::{
    Ask, Event, Initialize, Initialized, Notification, PROTOCOL_VERSION, Program,
    Request,
};

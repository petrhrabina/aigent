//! A client for the [Agent Client Protocol](https://agentclientprotocol.com)
//! (ACP), version 1, built on plain threads and crossbeam channels. There is
//! no async runtime.
//!
//! ACP is JSON-RPC 2.0 with one JSON object per line. The client starts an
//! agent (for example the `claude-agent-acp` adapter) as a child process,
//! writes requests to its stdin and reads responses, notifications and
//! requests from its stdout.
//!
//! # Overview
//!
//! * [`Connection::spawn`] starts the agent and returns a [`Client`] and a
//!   `crossbeam_channel::Receiver<`[`Event`]`>`.
//! * Methods of [`Client`] never wait for the agent. Requests return a
//!   [`PendingResponse`] to wait on; [`Client::prompt`] returns at once and
//!   the end of the turn arrives as [`Event::PromptFinished`].
//! * The reader thread never waits for the consumer: a permission request
//!   becomes [`Event::PermissionRequest`] and stays pending, while streaming
//!   continues, until [`Client::respond_permission`] or [`Client::cancel`]
//!   answers it.
//! * [`Event::Exited`] is sent exactly once when the agent is gone. All
//!   requests still pending at that point fail; nothing hangs.
//! * [`Client::shutdown`] (or dropping the last `Client`) closes the agent's
//!   stdin and, after a grace period, kills its whole process group.
//!
//! # Example
//!
//! ```ignore
//! use acp::{AgentCommand, Connection, ContentBlock, Event, Implementation,
//!     InitializeRequest, PermissionOutcome, SessionUpdate};
//!
//! let (client, events) = Connection::spawn(AgentCommand::new("claude-agent-acp"))?;
//! client
//!     .initialize(InitializeRequest::new(Implementation::new("my-editor", "1.0")))
//!     .wait()?;
//! let session = client.new_session("/abs/path/to/project").wait()?.session_id;
//! client.prompt(&session, vec![ContentBlock::text("Hello!")])?;
//!
//! for event in events {
//!     match event {
//!         Event::SessionUpdate { update: SessionUpdate::AgentMessageChunk(chunk), .. } => {
//!             print!("{}", chunk.content.as_text().unwrap_or_default());
//!         }
//!         Event::PermissionRequest { request_id, options, .. } => {
//!             // Ask the user; here: pick the first option.
//!             let choice = options[0].option_id.clone();
//!             client.respond_permission(request_id, PermissionOutcome::selected(choice))?;
//!         }
//!         Event::PromptFinished { result, .. } => {
//!             println!("\nturn ended: {result:?}");
//!             client.shutdown();
//!         }
//!         Event::Exited { .. } => break,
//!         _ => {}
//!     }
//! }
//! ```
//!
//! The process, its pipes and JSON-RPC itself are the crate `jsonrpc`'s.
//!
//! # Scope
//!
//! Implemented: `initialize`, `authenticate`, `session/new`,
//! `session/prompt`, `session/cancel`, `session/set_mode`,
//! `session/set_config_option`, `session/update` and
//! `session/request_permission`. Anything else can be sent with
//! [`Client::request`] and [`Client::notify`]. The client advertises neither
//! file system nor terminal capabilities; any other request from the agent
//! is answered with JSON-RPC "method not found".
//!
//! # Testing
//!
//! With the `test-support` cargo feature the crate contains a scriptable fake
//! agent, see [`fake_agent`].

mod client;
mod rpc;
mod types;

#[cfg(feature = "test-support")]
pub mod fake_agent;

pub use client::{Client, Connection, Event, PendingResponse};
pub use jsonrpc::{
    Command as AgentCommand, ConnectionOptions, ExitStatus, RpcError,
};
pub use rpc::Error;
pub use types::*;

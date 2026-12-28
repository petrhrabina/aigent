//! JSON-RPC 2.0 with a program over its standard streams, one message per line. It runs on
//! plain threads and never waits for the peer; there is no async runtime.
//!
//! * [`Client::spawn`] starts the program in a process group of its own. [`Client::connect`]
//!   takes a pair of byte streams instead.
//! * Requests return a [`PendingResponse`] or call a function with the answer
//!   ([`Client::request_with`]). Every request is answered: with an error when the connection
//!   ends first.
//! * What the peer sends goes to a [`Handler`], on the thread that reads. A request comes with
//!   a [`Responder`], which may answer from any thread at any later time.
//! * [`Client::shutdown`], or dropping the last [`Client`], closes the program's input and
//!   after a grace period kills its process group.
//!
//! The protocols on top are the crates `acp` and `bridge`.

mod client;
mod error;
mod process;
mod transport;

pub use client::{
    Client, ConnectionOptions, Handler, Peer, PendingResponse, Responder,
};
pub use error::{Error, RpcError};
pub use process::{Command, ExitStatus};

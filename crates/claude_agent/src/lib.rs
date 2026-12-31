//! Claude Code in a Rust application, over the Claude Agent SDK.
//!
//! The SDK exists only for TypeScript and Python. This crate carries it inside as a compiled
//! program, runs it on the first use and speaks to it, so an application needs neither Node.js nor
//! Bun. It does need Claude Code, which has to be installed and logged in.
//!
//! No async runtime is needed: threads read and write the pipes, and everything that waits is a
//! plain future. It works the same in GPUI, Floem, Tokio or under `futures::executor::block_on`.
//!
//! ```no_run
//! use claude_agent::{Claude, Event, Message, Options, Settings};
//! use futures::StreamExt;
//!
//! # async fn example() -> claude_agent::Result<()> {
//! let claude = Claude::start(Settings::default()).await?;
//! let (session, mut events, _about) = claude.open(Options::default()).await?;
//!
//! session.send("What does this project do?").await?;
//!
//! while let Some(event) = events.next().await {
//!     match event {
//!         Event::Message(Message::Assistant(answer)) => println!("{}", answer.text()),
//!         Event::Message(Message::Result(_)) => break,
//!         _ => {}
//!     }
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod claude;
mod conversations;
mod dropped;
mod event;
mod info;
mod message;
mod options;
mod outgoing;
mod program;
mod questions;
mod schema;
mod session;
mod sidecar;
mod task;
mod tool;

pub use claude::{Claude, Settings};
pub use conversations::{Conversation, Conversations, Fork, Page, Position};
pub use event::{Event, Events};
pub use info::{
    About, Account, Agent, Command, ContextUsage, Limits, McpServer, Model,
    ModelWindow, Rewind, TaskOutput, Window,
};
pub use message::{
    Assistant, AssistantMessage, Block, Content, Message, RateLimit, RateLimitInfo,
    StreamEvent, System, TurnResult, Usage, User, UserMessage,
};
pub use options::{Effort, Options, PermissionMode, SettingSource, SystemPrompt};
pub use questions::{Elicitation, Permission};
pub use session::{Priority, Session};
pub use task::Answer;
pub use tool::Tool;

/// What can go wrong.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Claude Code was not found on this computer.
    #[error("Claude Code is not installed, see https://claude.com/claude-code")]
    NotInstalled,
    /// The program with the SDK could not be unpacked or started.
    #[error("the Claude Agent SDK cannot be started: {0}")]
    Start(#[from] std::io::Error),
    /// The program with the SDK has ended. A new [`Claude`] has to be started.
    #[error("the Claude Agent SDK has ended")]
    Ended,
    /// The program with the SDK is of this version, and the crate was built with another one.
    #[error(
        "the Claude Agent SDK is of version {0} and Aigent needs {wanted}",
        wanted = program::VERSION
    )]
    Version(String),
    /// The SDK or Claude Code refused the request and said why.
    #[error("{0}")]
    Refused(String),
    /// The data have another shape than expected.
    #[error("unexpected data: {0}")]
    Data(#[from] serde_json::Error),
    /// The JSON Schema for the output of a task is broken or not one Claude can answer to.
    #[error("the schema of the output cannot be used: {0}")]
    Schema(String),
    /// Claude ended a task without the output that was asked for.
    #[error("{0}")]
    Failed(String),
}

/// A result with the error of this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

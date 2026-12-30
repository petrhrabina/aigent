//! Terminals: a shell or a task that runs in a folder, its screen, and all that are open.
//!
//! ```text
//! Terminals ── Start ──▶ Shells ──▶ Process ◀── keys ── Terminal ◀── the view draws it
//!                                      │                    ▲
//!                                      └────── Output ──────┘
//! ```
//!
//! [`Terminals`] has all that are open, whatever is in sight. [`Terminal`] is one of them, with its
//! screen. A program starts by [`Shells`], which is [`LocalShells`] in the application.

#![deny(missing_docs)]

#[cfg(feature = "test-support")]
mod fake;
mod local;
mod open;
mod output;
mod raw;
mod shells;
mod terminals;

#[cfg(feature = "test-support")]
pub use fake::FakeShell;
pub use local::{LocalShells, Programs};
pub use open::{Phase, Terminal, TerminalEvent};
pub use raw::{AskedColors, Listener, RawTerminal, Spot};
pub use shells::{Error, Opened, Output, Process, Program, Shells, Size, Start};
pub use terminals::{Event, Id, Layout, OpenTerminal, Place, Terminals};

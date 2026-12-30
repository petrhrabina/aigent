//! Terminals: a shell or a task that runs in a folder, its screen, and all that are open.
//!
//! ```text
//! Terminals ── Start ──▶ Shells ──▶ Process ◀── bytes of keys ── the emulator ◀── Command ── Terminal
//!                                      │                           ▲    │                       ▲
//!                                      └───────── Output ──────────┘    └──────── Frame ────────┘
//! ```
//!
//! [`Terminals`] has all that are open, whatever is in sight. [`Terminal`] is one of them, with its
//! last [`Frame`], which the view draws. The emulator is the library of Ghostty on a thread of its own.
//! A program starts by [`Shells`], which is [`LocalShells`] in the application.

#![deny(missing_docs)]

mod emulator;
#[cfg(feature = "test-support")]
mod fake;
mod frame;
mod integration;
mod links;
mod local;
mod open;
mod options;
mod shells;
mod terminals;

pub use emulator::{Command, KeyInput, MouseAction, MouseInput, Scroll};
#[cfg(feature = "test-support")]
pub use fake::FakeShell;
pub use frame::{
    Cursor, Fill, Frame, Image, Kind, Line, Link, Look, Marks, Picture, Run, Span,
};
pub use local::{LocalShells, Programs};
pub use open::{Phase, Terminal, TerminalEvent};
pub use options::Options;
pub use shells::{Error, Opened, Output, Process, Program, Shells, Size, Start};
pub use terminals::{Event, Id, Layout, OpenTerminal, Place, Terminals};

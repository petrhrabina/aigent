//! The "Agent" chat panel of the editor: its model and its floem views.
//!
//! The crate talks to a coding agent through the Agent Client Protocol
//! (crate `acp`), but it never owns the connection. It is built from four
//! replaceable parts:
//!
//! * **The backend seam** ([`AgentBackend`], [`AgentRequest`],
//!   [`AgentEvent`]). The panel sends requests and is fed events; both are
//!   plain serializable data. [`LocalBackend`] is a complete implementation
//!   that runs the agent as a child of the current process.
//! * **The model** ([`AgentPanelData`]): connection state, the current
//!   thread and its transcript, as reactive signals. It works without any
//!   view.
//! * **The views** ([`agent_panel`]): header, transcript, input.
//! * **What the host injects** ([`AgentPanelConfig`]): the theme
//!   ([`AgentTheme`]), the message input ([`InputHandle`]), the Markdown
//!   renderer ([`MarkdownRenderer`]) and the callbacks for opening files
//!   and diffs and for copying text.
//!
//! # Standalone use
//!
//! ```ignore
//! let scope = Scope::current();
//! let slot: Rc<RefCell<Option<LocalBackend>>> = Rc::default();
//! let backend = slot.clone();
//! let data = AgentPanelData::new(
//!     scope,
//!     Rc::new(move |request| {
//!         if let Some(backend) = backend.borrow().as_ref() {
//!             backend.send(request);
//!         }
//!     }),
//!     AgentPanelOptions::new(cwd),
//! );
//! let events = data.clone();
//! let sender = ui_event_sender(move |event| events.handle_event(event));
//! *slot.borrow_mut() =
//!     Some(LocalBackend::spawn(command, move |event| sender.send(event))?);
//! data.start();
//! agent_panel(data, AgentPanelConfig::default())
//! ```
//!
//! See `examples/panel.rs` for the complete program.

#![warn(missing_docs)]

mod input;
mod local_backend;
mod model;
mod protocol;
mod theme;
mod view;

pub use input::{InputHandle, default_input};
pub use local_backend::{
    LocalBackend, LocalBackendOptions, UiEventSender, ui_event_sender,
};
pub use model::{
    AgentPanelData, AgentPanelOptions, ConnectionState, DEFAULT_COALESCE,
    DEFAULT_STDERR_CAPACITY, Entry, EntryId, EntryKind, EntrySnapshot,
    PermissionRequest, PermissionState, StreamedText, ThoughtEntry, ToolCallEntry,
    TurnState,
};
pub use protocol::{
    AgentBackend, AgentEvent, AgentRequest, AgentStart, FailedRequest,
};
pub use theme::{AgentTheme, ThemeFn};
pub use view::{
    AgentPanelConfig, CopyText, MarkdownArgs, MarkdownRenderer, MessageKind,
    OpenDiff, OpenPath, agent_panel, plain_text_renderer, tool_call_name,
    turn_end_text, usage_text,
};

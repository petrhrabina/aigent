//! The "Agent" chat panel of the editor: its model and its floem views.
//!
//! The crate talks to coding agents through the service `agent` of the bridge
//! (`docs/bridge-protocol.md`, crate `bridge`), but it owns neither the
//! process nor the way to it. It is built from four replaceable parts:
//!
//! * **The backend seam** ([`ThreadBackend`]). The panel sends requests of
//!   the protocol and is fed [`bridge::Event`]s. [`AcpBackend`] makes an
//!   agent that speaks the Agent Client Protocol look the same.
//! * **The model** ([`AgentPanelData`], [`ThreadData`]): the threads, each
//!   with its transcript, as reactive signals. It works without any view.
//! * **The views** ([`agent_panel`]): header, transcript, input.
//! * **What the host injects** ([`AgentPanelConfig`]): the theme
//!   ([`AgentTheme`]), the message input ([`InputHandle`]), the Markdown
//!   renderer ([`MarkdownRenderer`]) and the callbacks for opening files
//!   and diffs and for copying text.
//!
//! See `examples/panel.rs` for a complete program.

#![warn(missing_docs)]

mod acp_backend;
mod backend;
mod changes;
mod compose;
mod input;
mod mention;
mod message;
mod panel;
mod question;
mod setup;
mod theme;
mod thread;
mod threads;
mod tool;
mod transcript;
mod turns;
mod ui_events;
mod view;

pub use acp_backend::AcpBackend;
pub use agent::{
    AgentBackend, AgentEvent, AgentRequest, AgentStart, FailedRequest, LocalBackend,
    LocalBackendOptions,
};
pub use backend::{Answered, ThreadBackend};
pub use changes::{EditState, FileEdit, Hunk};
pub use compose::{Draft, ListFiles};
pub use input::InputHandle;
pub use mention::mentioned;
pub use message::{PreparedImage, PromptImage, prepare_image, prepare_pixels};
pub use panel::{AgentPanelData, AgentPanelOptions};
pub use question::QuestionState;
pub use setup::{AgentStore, Picker, Setting};
pub use theme::{AgentTheme, ThemeFn};
pub use thread::{ThreadData, ThreadPhase, TurnState};
pub use threads::{ProjectThreads, ThreadInfo, ThreadState, Threads};
pub use transcript::{EntrySnapshot, PermissionRequest, PermissionState};
pub use ui_events::{UiEventSender, ui_event_sender};
pub use view::{
    AgentPanelConfig, CopyText, HighlightCode, MarkdownArgs, MarkdownRenderer,
    MessageKind, OpenDiff, OpenPath, agent_panel, thread_age,
};

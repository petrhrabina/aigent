//! The Workflows panel: the tasks of the board of Builders, the runs of its workflows and the
//! drafts they write. See `docs/workflows-panel.md`.
//!
//! * [`Workflows`] is the state and the requests, without any view. It reaches the bridge and
//!   the rest of the app through a [`Host`].
//! * [`WorkflowsPanel`] adds the two editors the panel has, for the filter and for the text of a
//!   draft, and takes the keys for them.
//! * [`workflows_panel`] is the view.

mod format;
mod host;
mod model;
mod panel;
mod rows;
mod view;

pub use host::{Answer, Host, Introduced};
pub use model::Workflows;
pub use panel::WorkflowsPanel;
pub use view::workflows_panel;

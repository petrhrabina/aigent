//! The parts that more pages use: numbers, states, errors, tools, forms and Markdown.

mod diagram;
mod error;
mod form;
mod format;
mod formula;
mod icon;
mod markdown;
mod pictures;
mod status;
mod theme;
mod tools;

pub use error::{failed, loading, message};
pub use form::{Field, confirm, open_form};
pub use format::{
    agent_color, ago, branch_name, dollars, seconds, short_number, tokens,
    tool_color, verdict,
};
pub use icon::icon_named;
pub use markdown::markdown;
pub use pictures::forget_old as forget_old_pictures;
pub use status::{line_counts, row, run_status, section, thread_icon};
pub use theme::apply_theme;
pub use tools::{code, tool_dot, tool_item};

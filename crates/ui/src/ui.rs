//! The parts that more pages use: numbers, states, errors, tools and forms.

mod error;
mod form;
mod format;
mod status;
mod theme;
mod tools;

pub use error::{failed, loading, message};
pub use form::{Field, confirm, open_form};
pub use format::{
    agent_color, ago, branch_name, dollars, seconds, short_number, tokens,
    tool_color, verdict,
};
pub use status::{line_counts, row, run_status, section, thread_icon};
pub use theme::apply_theme;
pub use tools::{code, tool_dot, tool_item};

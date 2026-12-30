//! The parts that more pages use: numbers, states, errors, tools, forms and Markdown, and the look of
//! the window by the settings.

mod diagram;
mod error;
mod file_icons;
mod form;
mod format;
mod formula;
mod icon;
mod markdown;
mod match_list;
mod pictures;
mod status;
mod theme;
mod tools;

pub use error::{failed, loading, message};
pub use file_icons::{Assets, file_icon};
pub use form::{Field, confirm, open_form};
pub use format::{
    agent_color, ago, dollars, seconds, short_number, tokens, tool_color,
};
pub use icon::icon_named;
pub use markdown::markdown;
pub use match_list::{Chosen, Matches};
pub use pictures::forget_old as forget_old_pictures;
pub use status::{line_counts, row, run_status, section, thread_icon};
pub use theme::{
    init, is_dark, system_changed, theme_mistakes, theme_names, themes_folder,
    watch_themes, wear,
};
pub use tools::{code, tool_dot, tool_item};

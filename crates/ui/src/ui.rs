//! What more views share and what knows no part of the application: numbers, errors, forms, code and
//! Markdown, and the look of the window by the settings.

mod built;
mod code;
mod diagram;
mod error;
mod file_icons;
mod form;
mod format;
mod formula;
mod icon;
#[cfg(feature = "test-support")]
mod kit_keys;
mod markdown;
mod match_list;
mod pictures;
mod row;
mod theme;

pub use built::built;
#[cfg(feature = "test-support")]
pub use built::take_built;
pub use code::code;
pub use error::{failed, loading, message};
pub use file_icons::{Assets, file_icon};
pub use form::{DIALOG_WIDTH, Field, confirm, open_form, tell};
pub use format::{ago, dollars, seconds, short_number};
pub use icon::icon_named;
#[cfg(feature = "test-support")]
pub use kit_keys::start_kit;
pub use markdown::markdown;
pub use match_list::{Chosen, Matches};
pub use pictures::forget_old as forget_old_pictures;
pub use row::{line_counts, row, section};
pub use theme::{
    init, is_dark, system_changed, theme_mistakes, theme_names, themes_folder,
    watch_themes, wear,
};

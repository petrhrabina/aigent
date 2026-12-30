//! A piece of code in a page.

use gpui_kit::SharedString;
use gpui_kit::component::text::TextView;

/// Code with highlighting. Markdown of the kit does it by itself.
pub fn code(id: String, language: &str, text: &str) -> TextView {
    // The fence has to be longer than the longest row of backticks in the text.
    let longest = text
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    TextView::markdown(
        SharedString::from(id),
        format!("{fence}{language}\n{text}\n{fence}"),
    )
    .selectable(true)
}

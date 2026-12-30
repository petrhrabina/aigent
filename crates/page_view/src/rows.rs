//! What tables and lists share: a value on one line, and the note about rows that are missing.

use domain::{Cell, Rows};
use gpui_kit::{AnyElement, App, SharedString};
use ui::message;

/// The rest of a longer text would not be seen, and the text of a frame is laid out whole.
const SEEN_LETTERS: usize = 300;

/// The value as it is seen in a row.
pub(crate) fn one_line(cell: &Cell) -> SharedString {
    let text = cell.to_string();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() > 4 * SEEN_LETTERS {
            break;
        }
    }
    match line.char_indices().nth(SEEN_LETTERS) {
        Some((end, _)) => format!("{}…", &line[..end]).into(),
        None => line.into(),
    }
}

/// Says that the rows above are not all.
pub(crate) fn rest(rows: &Rows, cx: &App) -> Option<AnyElement> {
    rows.has_more.then(|| {
        message(
            format!(
                "These are the first {} rows, there are more.",
                rows.rows.len()
            ),
            cx,
        )
    })
}

//! The formatting of the text by a language server, also before a save.
//!
//! The server sends edits, and some servers send one edit of the whole text. An edit moves a caret that
//! is inside of it, so each is taken apart to what really differs. That is mostly only white space.

use std::ops::Range;
use std::time::Duration;

use domain::{CopyError, EditOfFile, Indent};
use gpui_kit::component::Rope;
use gpui_kit::{App, AppContext as _, Context, Task};

use crate::edits::{self, LineEnding};
use crate::servers::LIMIT;
use crate::{Document, convert, languages};

/// How long a save waits for it. The text is then saved as it is.
const BEFORE_SAVE: Duration = Duration::from_millis(1500);

type Edits = Vec<(Range<usize>, String)>;

impl Document {
    /// Formats the text, or only what is selected. It is one step to undo and is not saved. The answer
    /// is why it was not done.
    pub fn format(
        &self,
        only_selected: bool,
        cx: &mut Context<Self>,
    ) -> Task<std::result::Result<(), String>> {
        self.format_within(LIMIT, only_selected, cx)
    }

    /// Whether each save formats the text first, when a server can do it.
    pub fn set_formats_on_save(&mut self, formats: bool) {
        self.formats_on_save = formats;
    }

    fn format_within(
        &self,
        limit: Duration,
        only_selected: bool,
        cx: &mut Context<Self>,
    ) -> Task<std::result::Result<(), String>> {
        let text = self.history.text().clone();
        let selected = self.editor.as_ref().and_then(|(editor, _)| {
            let selections = editor.read(cx).selections();
            let range = selections.into_iter().next()?.0;
            Some(convert::utf16_range(&text, &range))
        });
        let range = selected.filter(|_| only_selected);
        let indent = self.indent(cx);
        let (revision, ending) = (self.revision(), self.disk.ending());
        let asked =
            self.ask_within(limit, "format", |it| it.format(range, indent), cx);
        cx.spawn(async move |this, cx| {
            let closed = |_| "the file was closed".to_string();
            let changes = asked.await.map_err(|error| match error {
                CopyError::Failed(error) => error.message,
                CopyError::OutOfStep => "the text has changed meanwhile".to_string(),
                CopyError::Ended => {
                    "the language server is not there now".to_string()
                }
            })?;
            let edit = EditOfFile {
                path: String::new(),
                revision: Some(revision),
                changes,
            };
            let plan = this.update(cx, |this, cx| this.plan(&edit, None, cx));
            let plan = plan.map_err(closed)??;
            let small =
                cx.background_spawn(async move { taken_apart(&text, plan, ending) });
            let small = small.await;
            let made = this.update(cx, |this, cx| {
                // The parts of a formatted text would not fit into another one.
                if this.revision() != revision {
                    return Err("the text has changed meanwhile".to_string());
                }
                this.change(&small, cx);
                Ok(())
            });
            made.map_err(closed)?
        })
    }

    /// Formats the text when it is to be, and then saves it.
    pub(crate) fn format_and_save(&mut self, cx: &mut Context<Self>) {
        let is_wanted = self.formats_on_save && self.servers.abilities.formats;
        if !is_wanted || !self.disk.takes_save() {
            return self.send_save(cx);
        }
        let formatted = self.format_within(BEFORE_SAVE, false, cx);
        let task = cx.spawn(async move |this, cx| {
            let end = formatted.await;
            // The document has heard of the edits by now.
            let sent = this.update(cx, |this, cx| {
                if let Err(why) = end {
                    tracing::warn!(path = %this.path, why, "saved without formatting");
                }
                this.send_save(cx);
            });
            if let Err(error) = sent {
                tracing::debug!(%error, "a document was closed before its save");
            }
        });
        self.disk.save_waits_for(task);
    }

    fn indent(&self, cx: &App) -> Indent {
        let size = match &self.editor {
            Some((editor, _)) => editor.read(cx).indent_tab_size(),
            None => languages::tab_size(self.language.indent),
        };
        Indent {
            width: u32::try_from(size.tab_size).unwrap_or(4),
            is_by_tabs: size.hard_tabs,
        }
    }
}

/// The same edits as parts that are as small as they can be, with the line breaks of the file.
fn taken_apart(text: &Rope, edits: Edits, ending: LineEnding) -> Edits {
    let mut parts = Vec::new();
    for (range, new) in edits {
        let new = match ending {
            LineEnding::Lf => new.replace("\r\n", "\n"),
            LineEnding::Crlf => new.replace("\r\n", "\n").replace('\n', "\r\n"),
            LineEnding::Mixed => new,
        };
        let old = text.slice(range.clone()).to_string();
        for (part, new) in edits::changes(&old, &new) {
            let start = range.start + part.start;
            match by_spaces(&old[part.clone()], &new) {
                Some(spaces) => parts.extend(
                    spaces
                        .into_iter()
                        .map(|(it, new)| (start + it.start..start + it.end, new)),
                ),
                None => parts.push((start..range.start + part.end, new)),
            }
        }
    }
    parts
}

/// The edits of white space that make `new` of `old`, `None` when they differ in more than that.
fn by_spaces(old: &str, new: &str) -> Option<Edits> {
    let spaces = |text: &str| text.len() - text.trim_start().len();
    let (mut at, mut at_new) = (0, 0);
    let mut edits = Vec::new();
    loop {
        let end = at + spaces(&old[at..]);
        let end_new = at_new + spaces(&new[at_new..]);
        if old[at..end] != new[at_new..end_new] {
            edits.push((at..end, new[at_new..end_new].to_string()));
        }
        match (old[end..].chars().next(), new[end_new..].chars().next()) {
            (None, None) => return Some(edits),
            (Some(a), Some(b)) if a == b => {
                at = end + a.len_utf8();
                at_new = end_new + a.len_utf8();
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
// A list of one range is what is meant.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn made(text: &str, edits: &Edits) -> String {
        let mut made = text.to_string();
        for (range, new) in edits.iter().rev() {
            made.replace_range(range.clone(), new);
        }
        made
    }

    #[test]
    fn an_edit_of_the_whole_text_leaves_the_caret_at_its_letter() {
        let text = "fn  a( ) {\nlet b=1;\n}\n";
        let new = "fn a() {\n    let b = 1;\n}\n";
        let whole = vec![(0..text.len(), new.to_string())];
        let parts = taken_apart(&Rope::from(text), whole, LineEnding::Lf);
        assert_eq!(made(text, &parts), new);
        for letter in ["a", "b", "1", "}"] {
            let (at, there) =
                (text.find(letter).unwrap(), new.find(letter).unwrap());
            let kept = edits::follow([at..at + 1], &parts);
            assert_eq!(kept, [there..there + 1], "{letter}");
        }
    }

    #[test]
    fn more_than_white_space_is_changed_by_lines() {
        let text = "use b;\nuse a;\n\nfn x() { y(1,2) }\n";
        let new = "use a;\nuse b;\n\nfn x() {\n    y(\n        1, 2,\n    )\n}\n";
        let whole = vec![(0..text.len(), new.to_string())];
        let parts = taken_apart(&Rope::from(text), whole, LineEnding::Lf);
        assert_eq!(made(text, &parts), new);
        assert_eq!(by_spaces("a b", "a c"), None);
        assert_eq!(by_spaces("a ", "a"), Some(vec![(1..2, String::new())]));
    }

    #[test]
    fn a_file_keeps_its_line_breaks() {
        let text = "a  b\r\nc\r\n";
        for new in ["a b\nc\n", "a b\r\nc\r\n"] {
            let whole = vec![(0..text.len(), new.to_string())];
            let parts = taken_apart(&Rope::from(text), whole, LineEnding::Crlf);
            assert_eq!(parts, [(2..3, String::new())]);
        }
    }
}

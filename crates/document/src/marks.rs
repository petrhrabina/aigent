//! The diagnostics of a document and where they are in its text. The editor of the kit forgets them
//! at each edit, so they are kept here, moved with the text and given back. No window.

use std::collections::BTreeMap;
use std::ops::Range;

use gpui_kit::component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_kit::component::{Rope, RopeExt};
use lsp::{CodeDiagnostic, FileDiagnostics, Severity, Utf16Position};

use crate::convert::{utf16, utf16_range};
use crate::edits::Span;
use crate::history::{History, In, NotKnown};

/// Whether it comes from a tool that reads the file from the disk. `rust-analyzer` puts what
/// `cargo check` has said to its own diagnostics, with the places from then and the number of now.
fn reads_disk(diagnostic: &CodeDiagnostic) -> bool {
    matches!(diagnostic.source.as_deref(), Some("rustc" | "clippy"))
}

/// One diagnostic and its place, in bytes.
#[derive(PartialEq)]
struct Mark {
    range: Range<usize>,
    about: CodeDiagnostic,
}

/// Each server has a list of its own, a new one takes the place of its last one alone.
#[derive(Default)]
pub(crate) struct Marks {
    by_server: BTreeMap<u64, Vec<Mark>>,
}

impl Marks {
    /// Takes the whole list of a server, of the text with the number it says. One whose text is gone
    /// since is left out. Returns whether anything is another now.
    pub fn replace(
        &mut self,
        told: &FileDiagnostics,
        history: &History,
    ) -> Result<bool, NotKnown> {
        let of_text = history.places(In::Revision(told.revision))?;
        let of_disk = history.places(In::Disk)?;
        let marks = told.items.iter().filter_map(|about| {
            let places = if reads_disk(about) {
                &of_disk
            } else {
                &of_text
            };
            Some(Mark {
                range: places.now(&about.range)?,
                about: about.clone(),
            })
        });
        let marks: Vec<_> = marks.collect();
        let known = self.by_server.get(&told.server);
        let is_same = known.map_or(marks.is_empty(), |known| *known == marks);
        self.by_server.insert(told.server, marks);
        Ok(!is_same)
    }

    pub fn follow(&mut self, spans: &[Span]) {
        for marks in self.by_server.values_mut() {
            marks.retain_mut(|mark| {
                for span in spans {
                    match span.moves(&mark.range) {
                        Some(range) => mark.range = range,
                        None => return false,
                    }
                }
                true
            });
        }
    }

    /// Those that touch the range, with their places in `text`, which is the one of now.
    pub(crate) fn at(
        &self,
        range: &Range<usize>,
        text: &Rope,
    ) -> Vec<CodeDiagnostic> {
        let marks = self.by_server.values().flatten();
        let touched = marks
            .filter(|it| it.range.start <= range.end && range.start <= it.range.end);
        let known = touched.map(|it| CodeDiagnostic {
            range: utf16_range(text, &it.range),
            ..it.about.clone()
        });
        known.collect()
    }

    /// Where that one is now.
    pub(crate) fn place_of(
        &self,
        about: &CodeDiagnostic,
        text: &Rope,
    ) -> Option<Utf16Position> {
        let mut marks = self.by_server.values().flatten();
        let mark = marks.find(|it| it.about == *about)?;
        Some(utf16(text, mark.range.start))
    }

    pub fn is_empty(&self) -> bool {
        self.by_server.values().all(Vec::is_empty)
    }

    /// As the editor of the kit has them, in the text `shown`. That is another one than the places
    /// are for while a letter is being composed, `difference` is what they differ in.
    pub(crate) fn to_show<'a>(
        &'a self,
        shown: &'a Rope,
        difference: Option<&'a Span>,
    ) -> impl Iterator<Item = Diagnostic> + 'a {
        self.by_server.values().flatten().filter_map(move |mark| {
            let range = match difference {
                Some(difference) => difference.moves(&mark.range)?,
                None => mark.range.clone(),
            };
            // The kit counts characters.
            let position = |offset| shown.offset_to_position(offset);
            Some(Diagnostic {
                range: position(range.start)..position(range.end),
                severity: match mark.about.severity {
                    Severity::Error => DiagnosticSeverity::Error,
                    Severity::Warning => DiagnosticSeverity::Warning,
                    Severity::Info => DiagnosticSeverity::Info,
                    Severity::Hint => DiagnosticSeverity::Hint,
                },
                code: mark.about.code.clone().map(Into::into),
                source: mark.about.source.clone().map(Into::into),
                message: mark.about.message.clone().into(),
                ..Diagnostic::default()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diagnostic_is_shown_with_all_that_the_server_has_said() {
        let text = "é one";
        let at = |column| Utf16Position { line: 0, column };
        let all = [
            (Severity::Error, DiagnosticSeverity::Error),
            (Severity::Warning, DiagnosticSeverity::Warning),
            (Severity::Info, DiagnosticSeverity::Info),
            (Severity::Hint, DiagnosticSeverity::Hint),
        ];
        let items = all.map(|(severity, _)| CodeDiagnostic {
            range: at(2)..at(5),
            severity,
            code: Some("E0308".into()),
            source: Some("server".into()),
            message: "it is bad".into(),
            item: serde_json::Value::Null,
        });
        let told = FileDiagnostics {
            cwd: "/app".into(),
            path: "a.rs".into(),
            server: 1,
            revision: None,
            items: items.into(),
        };
        let history = History::new(text, 1);
        let mut marks = Marks::default();
        assert_eq!(marks.replace(&told, &history), Ok(true));
        let shown: Vec<_> = marks.to_show(history.text(), None).collect();
        assert_eq!(shown.len(), all.len());
        for (shown, (_, severity)) in shown.iter().zip(all) {
            assert_eq!(shown.severity, severity);
            assert_eq!(shown.code.as_deref(), Some("E0308"));
            assert_eq!(shown.source.as_deref(), Some("server"));
            assert_eq!(shown.message.as_ref(), "it is bad");
            let columns = shown.range.start.character..shown.range.end.character;
            assert_eq!(columns, 2..5);
        }
    }
}

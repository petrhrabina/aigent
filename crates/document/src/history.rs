//! The text of a document as the backend has been told of it, and its last changes. No window.

use std::collections::VecDeque;
use std::ops::Range;

use domain::DocumentEdit;
use gpui_kit::component::Rope;
use lsp::Utf16Position;

use crate::edits::{Span, is_same, offset_at};

/// How many changes are kept. A language server that is further behind has a newer answer on its
/// way. Two versions of a text share all but the part that differs.
const KEPT: usize = 500;

/// One change: the edits, each in the text after the one before it.
struct Change {
    /// The number of the text after it.
    revision: u64,
    before: Rope,
    spans: Vec<Span>,
}

/// The file as it is on the disk and what has changed since. For tools that read the disk, such as
/// `cargo check`, whose words a server passes on. A save and a reload begin it anew.
struct SinceDisk {
    text: Rope,
    /// Joined where they touch, or a day of typing would be slow to go through.
    spans: Vec<Span>,
}

pub(crate) struct History {
    text: Rope,
    revision: u64,
    changes: VecDeque<Change>,
    since_disk: SinceDisk,
}

/// Which text a place is in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum In {
    /// The one with this number, or the last one that the server has got.
    Revision(Option<u64>),
    Disk,
}

impl History {
    pub fn new(text: &str, revision: u64) -> Self {
        let text = Rope::from(text);
        Self {
            text: text.clone(),
            revision,
            changes: VecDeque::new(),
            since_disk: SinceDisk {
                text,
                spans: Vec::new(),
            },
        }
    }

    /// Takes the same text in the memory of another rope.
    pub(crate) fn share(&mut self, text: &Rope) {
        if !is_same(&self.text, text) {
            return;
        }
        self.text = text.clone();
        if self.since_disk.spans.is_empty() {
            self.since_disk.text = text.clone();
        }
    }

    pub fn text(&self) -> &Rope {
        &self.text
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Takes one change of the editor: where its edits were, each with the text after it. Returns
    /// what of the text has moved and what the copy has to do, or `None` when the text is the same.
    ///
    /// What counts are the texts. The ranges of the editor are checked against them, so what goes to
    /// the copy always makes the text that the editor has.
    pub fn follow<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (Span, &'a Rope)>,
    ) -> Option<(Vec<Span>, Vec<DocumentEdit>)> {
        let before = self.text.clone();
        let (mut spans, mut told) = (Vec::new(), Vec::new());
        for (claimed, after) in edits {
            let Some(span) = Span::between(&self.text, after, Some(claimed)) else {
                continue;
            };
            told.push(DocumentEdit {
                range: span.start..span.old_end,
                text: after.slice(span.start..span.new_end).to_string(),
                length_before: self.text.len(),
            });
            let on_disk = &mut self.since_disk.spans;
            if !on_disk.last_mut().is_some_and(|last| last.absorbs(&span)) {
                on_disk.push(span.clone());
            }
            spans.push(span);
            self.text = after.clone();
        }
        if spans.is_empty() {
            return None;
        }
        self.next(before, spans.clone());
        Some((spans, told))
    }

    /// The text with this number is on the disk now, `text` is that text.
    pub(crate) fn is_on_disk(&mut self, text: &Rope, revision: u64) {
        let since = self.since(revision).map(|first| {
            let changes = self.changes.range(first..);
            changes.flat_map(|it| it.spans.clone()).collect()
        });
        let spans = since.unwrap_or_else(|NotKnown| {
            Span::between(text, &self.text, None).into_iter().collect()
        });
        self.since_disk = SinceDisk {
            text: text.clone(),
            spans,
        };
    }

    /// Another program has put `text` on the disk, and the text here is another one.
    pub(crate) fn is_against(&mut self, text: &Rope) {
        let spans = Span::between(text, &self.text, None).into_iter().collect();
        self.since_disk = SinceDisk {
            text: text.clone(),
            spans,
        };
    }

    /// The index of the first change after the text with this number.
    fn since(&self, revision: u64) -> Result<usize, NotKnown> {
        let since = self.changes.iter().position(|it| it.revision > revision);
        match since {
            Some(first) if self.changes[first].revision == revision + 1 => Ok(first),
            None if revision == self.revision => Ok(self.changes.len()),
            _ => Err(NotKnown),
        }
    }

    /// Gives the text another number, which is greater than `known` too. For a copy that gets it
    /// whole.
    pub(crate) fn renumber(&mut self, known: u64) -> u64 {
        self.revision = self.revision.max(known);
        self.next(self.text.clone(), Vec::new());
        self.revision
    }

    fn next(&mut self, before: Rope, spans: Vec<Span>) {
        self.revision += 1;
        self.changes.push_back(Change {
            revision: self.revision,
            before,
            spans,
        });
        if self.changes.len() > KEPT {
            self.changes.pop_front();
        }
    }

    /// The places of a server in one of the texts, moved to the text of now. `None` for a place whose
    /// text is gone.
    pub fn places(&self, of: In) -> Result<Places<'_>, NotKnown> {
        let revision = match of {
            In::Revision(revision) => revision.unwrap_or(self.revision),
            In::Disk => {
                return Ok(Places {
                    text: &self.since_disk.text,
                    since: self.since_disk.spans.iter().collect(),
                });
            }
        };
        let first = self.since(revision)?;
        let text = self.changes.get(first).map_or(&self.text, |it| &it.before);
        let since = self.changes.range(first..).flat_map(|it| &it.spans);
        Ok(Places {
            text,
            since: since.collect(),
        })
    }
}

/// An earlier text, and what has changed since.
pub(crate) struct Places<'a> {
    text: &'a Rope,
    since: Vec<&'a Span>,
}

impl Places<'_> {
    pub fn now(&self, range: &Range<Utf16Position>) -> Option<Range<usize>> {
        let at = |position| offset_at(self.text, position);
        let (a, b) = (at(range.start), at(range.end));
        // A server can name them the wrong way round.
        let place = a.min(b)..a.max(b);
        let mut spans = self.since.iter();
        spans.try_fold(place, |place, span| span.moves(&place))
    }
}

/// The text with that number is forgotten, or it was never here.
#[derive(Debug, PartialEq)]
pub(crate) struct NotKnown;

#[cfg(test)]
mod tests {
    use gpui_kit::component::RopeExt as _;

    use super::*;

    /// The editor writes `text` over the bytes `range`.
    fn write(history: &mut History, range: Range<usize>, text: &str) {
        let mut after = history.text().clone();
        after.replace(range.clone(), text);
        let span = Span {
            start: range.start,
            old_end: range.end,
            new_end: range.start + text.len(),
        };
        history.follow([(span, &after)]);
    }

    fn on_line(line: u32, columns: Range<u32>) -> Range<Utf16Position> {
        Utf16Position {
            line,
            column: columns.start,
        }..Utf16Position {
            line,
            column: columns.end,
        }
    }

    #[test]
    fn a_place_of_an_older_text_is_found_in_the_text_of_now() {
        let mut history = History::new("let a = b;\n", 1);
        write(&mut history, 0..0, "// 😀\n");
        write(&mut history, 12..13, "xyz");
        assert_eq!(history.revision(), 3);
        let shown = |revision, range: Range<Utf16Position>| {
            let place = history.places(In::Revision(revision))?.now(&range);
            Ok(place.map(|place| history.text().slice(place).to_string()))
        };
        let text = |text: &str| Ok(Some(text.to_string()));
        // The same `b` by its place in each of the texts.
        assert_eq!(shown(Some(1), on_line(0, 8..9)), text("b"));
        assert_eq!(shown(Some(2), on_line(1, 8..9)), text("b"));
        assert_eq!(shown(Some(3), on_line(1, 10..11)), text("b"));
        assert_eq!(shown(None, on_line(1, 10..11)), text("b"));
        assert_eq!(shown(Some(3), on_line(0, 3..5)), text("😀"));
        assert_eq!(
            history.places(In::Disk).unwrap().now(&on_line(0, 8..9)),
            Some(18..19)
        );
        // The `a` was written over.
        assert_eq!(shown(Some(2), on_line(1, 4..5)), Ok(None));
        for unknown in [0, 4] {
            assert_eq!(shown(Some(unknown), on_line(0, 0..1)), Err(NotKnown));
        }
    }

    #[test]
    fn after_a_save_the_places_on_the_disk_count_from_what_was_written() {
        let mut history = History::new("one\ntwo\n", 1);
        write(&mut history, 0..0, "// first\n");
        let (written, revision) = (history.text().clone(), history.revision());
        // It went on while it was being written.
        write(&mut history, 0..0, "// more\n");
        history.is_on_disk(&written, revision);
        let shown = |history: &History, line| {
            let place = history.places(In::Disk).unwrap().now(&on_line(line, 0..3));
            history.text().slice(place.unwrap()).to_string()
        };
        assert_eq!(shown(&history, 1), "one");
        // A text of another program, which was not taken.
        history.is_against(&Rope::from("one\ntwo\n"));
        assert_eq!(
            (shown(&history, 0), shown(&history, 1)),
            ("one".into(), "two".into())
        );
    }

    #[test]
    fn only_so_many_texts_are_kept() {
        let mut history = History::new("", 0);
        for _ in 0..KEPT + 10 {
            write(&mut history, 0..0, "a");
        }
        let knows = |revision| history.places(In::Revision(Some(revision))).is_ok();
        assert_eq!((knows(9), knows(10), knows(510)), (false, true, true));
    }

    #[test]
    fn the_whole_text_gets_a_number_above_both() {
        let mut history = History::new("a", 1);
        assert_eq!(history.renumber(0), 2);
        assert_eq!(history.renumber(7), 8);
        let place = history.places(In::Revision(Some(8))).unwrap();
        let place = place.now(&on_line(0, 0..1));
        assert_eq!(place, Some(0..1));
        assert_eq!(history.places(In::Revision(Some(5))).err(), Some(NotKnown));
        write(&mut history, 1..1, "b");
        assert_eq!(history.revision(), 9);
    }
}

//! The list of completions between the server and the menu of the kit, which neither filters nor
//! sorts, and says nothing about the item that the user has chosen. No window.

use std::ops::Range;

use gpui_kit::component::Rope;
use lsp::{Completion, Completions, ServerItem, TextChange};

use crate::convert::{bytes, kit_range, markdown};
use crate::edits::Span;

/// How many the menu has. The user writes on, in place of reading more.
const MOST: usize = 100;

/// The last answer of the server and what the menu shows of it.
pub(crate) struct Offered {
    /// The text it was asked about, and the caret there.
    text: Rope,
    caret: usize,
    /// Where the word at the caret begins.
    word: usize,
    items: Vec<Item>,
    pub is_incomplete: bool,
    /// Whether the server can say more of an item.
    can_resolve: bool,
    /// The indexes of the items in the menu, by their order there.
    shown: Vec<usize>,
}

struct Item {
    about: Completion,
    /// The places in the bytes of the text it was asked about.
    range: Range<usize>,
    additional: Option<Vec<(Range<usize>, String)>>,
}

/// Where the word before the caret begins.
pub(crate) fn word_before(text: &Rope, caret: usize) -> usize {
    let before = text.chars_at(caret).reversed();
    let word = before.take_while(|it| it.is_alphanumeric() || *it == '_');
    caret - word.map(char::len_utf8).sum::<usize>()
}

impl Offered {
    pub fn new(
        text: &Rope,
        caret: usize,
        answer: Completions,
        can_resolve: bool,
    ) -> Self {
        let word = word_before(text, caret);
        let edits = |changes: Vec<TextChange>| {
            let edits = changes.into_iter();
            edits.map(|it| (bytes(text, &it.range), it.text)).collect()
        };
        let mut items: Vec<_> = answer
            .items
            .into_iter()
            .map(|mut about| Item {
                range: match &about.range {
                    Some(range) => bytes(text, range),
                    None => word..caret,
                },
                additional: about.additional.take().map(edits),
                about,
            })
            .collect();
        // Those that fit the word as well stay in the order of the server.
        items.sort_by(|a, b| {
            let key = |it: &Item| {
                let about = &it.about;
                about.sort.clone().unwrap_or_else(|| about.label.clone())
            };
            key(a).cmp(&key(b))
        });
        Self {
            text: text.clone(),
            caret,
            word,
            items,
            is_incomplete: answer.is_incomplete,
            can_resolve,
            shown: Vec::new(),
        }
    }

    /// Whether the user has only written on the same word since.
    pub fn is_for(&self, text: &Rope, caret: usize) -> bool {
        let is_word = word_before(text, caret) == self.word && caret >= self.caret;
        // After a dot there is no word yet, and what the server has said is about the dot.
        let since = Span::between(&self.text, text, None);
        is_word
            && since.is_none_or(|it| {
                it.start >= self.word
                    && it.old_end <= self.caret
                    && it.new_end <= caret
            })
            && self.text.len() - self.caret == text.len() - caret
    }

    /// The items for the menu, the best for the written word first. `text` is one that
    /// [`Self::is_for`] is true for.
    pub fn show(
        &mut self,
        text: &Rope,
        caret: usize,
    ) -> Vec<lsp_types::CompletionItem> {
        let word = text.slice(self.word..caret).to_string();
        let names = self.items.iter().map(|it| {
            let filter = it.about.filter.as_deref();
            filter.unwrap_or(&it.about.label)
        });
        self.shown = fuzzy::best(&word, names, MOST);
        let written = caret - self.caret;
        let shown = self.shown.iter().enumerate();
        let items = shown.map(|(place, index)| {
            self.kit_item(&self.items[*index], place, text, written)
        });
        items.collect()
    }

    fn kit_item(
        &self,
        item: &Item,
        place: usize,
        text: &Rope,
        written: usize,
    ) -> lsp_types::CompletionItem {
        use lsp_types::{InsertTextFormat, InsertTextMode, TextEdit};
        // What is after the caret has moved with the letters that were written since.
        let moved = |at: usize| if at >= self.caret { at + written } else { at };
        let edit = |range: &Range<usize>, new: &str| {
            let range = moved(range.start)..moved(range.end);
            TextEdit::new(kit_range(text, &range), new.to_string())
        };
        // An insertion at the caret has not moved: the letters since belong to the word.
        let start = if item.range.start > self.caret {
            moved(item.range.start)
        } else {
            item.range.start
        };
        let range = kit_range(text, &(start..moved(item.range.end)));
        let main = TextEdit::new(range, item.about.text.clone());
        let additional = match &item.additional {
            Some(edits) => {
                Some(edits.iter().map(|(range, new)| edit(range, new)).collect())
            }
            None if self.can_resolve || item.about.has_more => Some(mark(place)),
            None => None,
        };
        let about = &item.about;
        lsp_types::CompletionItem {
            label: about.label.clone(),
            detail: about.detail.clone(),
            documentation: about
                .documentation
                .clone()
                .map(|it| lsp_types::Documentation::MarkupContent(markdown(it))),
            deprecated: Some(about.is_deprecated),
            insert_text_format: Some(if about.is_snippet {
                InsertTextFormat::SNIPPET
            } else {
                InsertTextFormat::PLAIN_TEXT
            }),
            insert_text_mode: about.is_indented.then_some(InsertTextMode::AS_IS),
            text_edit: Some(lsp_types::CompletionTextEdit::Edit(main)),
            additional_text_edits: additional,
            ..lsp_types::CompletionItem::default()
        }
    }

    /// The item that was at this place in the menu.
    pub fn chosen(&self, place: usize) -> Option<&ServerItem> {
        let index = self.shown.get(place)?;
        Some(&self.items[*index].about.item)
    }
}

/// Edits that change nothing, as many as say the place in the menu. The kit does not tell which item
/// was chosen, only which edits it has made, and two items can write the same: `HashMap` of two
/// crates. By the marks the right one can be asked for its import.
fn mark(place: usize) -> Vec<lsp_types::TextEdit> {
    vec![lsp_types::TextEdit::default(); place + 1]
}

/// The place in the menu that the edits of one change were marked by.
pub(crate) fn marked(
    edits: impl IntoIterator<Item = Range<usize>>,
    is_same: impl Fn(&Range<usize>) -> bool,
) -> Option<usize> {
    let marks = edits.into_iter().filter(|it| *it == (0..0) && is_same(it));
    marks.count().checked_sub(1)
}

#[cfg(test)]
mod tests {
    use lsp::Utf16Position;

    use super::*;

    fn completion(name: &str, sort: &str) -> Completion {
        Completion {
            label: name.to_string(),
            text: name.to_string(),
            sort: Some(sort.to_string()),
            ..Completion::default()
        }
    }

    fn labels(items: &[lsp_types::CompletionItem]) -> Vec<&str> {
        items.iter().map(|it| it.label.as_str()).collect()
    }

    fn place(it: &lsp_types::CompletionItem) -> (u32, u32) {
        match it.text_edit.as_ref().unwrap() {
            lsp_types::CompletionTextEdit::Edit(edit) => {
                (edit.range.start.character, edit.range.end.character)
            }
            lsp_types::CompletionTextEdit::InsertAndReplace(_) => unreachable!(),
        }
    }

    #[test]
    fn the_menu_follows_the_word_without_the_server() {
        let text = Rope::from("é.p(x)");
        let answer = Completions {
            items: vec![
                completion("pop", "2"),
                completion("push", "1"),
                completion("len", "0"),
            ],
            is_incomplete: false,
        };
        let mut offered = Offered::new(&text, 4, answer, true);
        assert_eq!(labels(&offered.show(&text, 4)), ["pop", "push"]);

        let longer = Rope::from("é.pu(x)");
        assert!(offered.is_for(&longer, 5));
        let items = offered.show(&longer, 5);
        assert_eq!(labels(&items), ["push"]);
        // The written word goes, and the kit counts characters.
        assert_eq!(place(&items[0]), (2, 4));

        for (other, caret) in [
            ("é.pu(xy)", 5),
            ("é.p.(x)", 5),
            ("ée.pu(x)", 6),
            // As long as it was, and about another thing.
            ("è.pu(x)", 5),
        ] {
            assert!(!offered.is_for(&Rope::from(other), caret), "{other}");
        }
        assert!(
            !offered.is_for(&Rope::from("é.(x)"), 3),
            "a letter was deleted"
        );
    }

    #[test]
    fn after_a_dot_the_whole_word_that_is_written_goes() {
        let text = Rope::from("a.");
        let at = Utf16Position { line: 0, column: 2 };
        let answer = Completions {
            items: vec![Completion {
                range: Some(at..at),
                ..completion("push", "1")
            }],
            is_incomplete: true,
        };
        let mut offered = Offered::new(&text, 2, answer, false);
        assert_eq!(place(&offered.show(&text, 2)[0]), (2, 2));
        let longer = Rope::from("a.pu");
        assert!(offered.is_for(&longer, 4));
        assert_eq!(place(&offered.show(&longer, 4)[0]), (2, 4));
    }

    #[test]
    fn the_chosen_item_is_known_by_its_marks() {
        let text = Rope::from("Ha");
        let item = |server| Completion {
            item: ServerItem {
                server,
                item: serde_json::Value::Null,
            },
            ..completion("HashMap", &server.to_string())
        };
        let answer = Completions {
            items: vec![item(1), item(2)],
            is_incomplete: false,
        };
        let mut offered = Offered::new(&text, 2, answer, true);
        let shown = offered.show(&text, 2);
        let marks = shown[1].additional_text_edits.as_ref().unwrap();
        let ranges = marks.iter().map(|_| 0..0).chain([0..2]);
        let chosen = marked(ranges, |_| true).unwrap();
        assert_eq!(offered.chosen(chosen).unwrap().server, 2);
        assert_eq!(marked([0..2, 3..3], |_| true), None);
    }

    #[test]
    fn the_menu_says_what_the_server_said_of_an_item() {
        let text = Rope::from("p");
        let answer = Completions {
            items: vec![
                Completion {
                    documentation: Some("Adds *one*.".to_string()),
                    is_deprecated: true,
                    is_snippet: true,
                    is_indented: true,
                    ..completion("push", "1")
                },
                completion("pop", "2"),
            ],
            is_incomplete: false,
        };
        let mut offered = Offered::new(&text, 1, answer, false);
        let shown = offered.show(&text, 1);
        assert_eq!(labels(&shown), ["pop", "push"]);
        let (plain, push) = (&shown[0], &shown[1]);
        assert_eq!(
            push.documentation,
            Some(lsp_types::Documentation::MarkupContent(markdown(
                "Adds *one*.".to_string()
            )))
        );
        assert_eq!(push.deprecated, Some(true));
        assert_eq!(
            push.insert_text_format,
            Some(lsp_types::InsertTextFormat::SNIPPET)
        );
        assert_eq!(
            push.insert_text_mode,
            Some(lsp_types::InsertTextMode::AS_IS)
        );
        assert_eq!(plain.documentation, None);
        assert_eq!(plain.deprecated, Some(false));
        assert_eq!(
            plain.insert_text_format,
            Some(lsp_types::InsertTextFormat::PLAIN_TEXT)
        );
        assert_eq!(plain.insert_text_mode, None);
        // A server that cannot say more of an item gets no marks to ask it by.
        assert_eq!(push.additional_text_edits, None);
    }
}

//! Comments of the languages that the kit does not know them of. It has a table of its own inside,
//! and leaves the key to us for a language that is not there. What happens is the same: the comments
//! line up, and blank lines among others stay blank. No window.

use std::ops::Range;

use gpui_kit::component::{Rope, RopeExt};
use language::Comment;

/// The edits that make comments of the blocks of rows, or take the comments away where all of a
/// block is one. In order and apart.
pub(crate) fn toggle(
    text: &Rope,
    blocks: &[Range<usize>],
    comment: Comment,
) -> Vec<(Range<usize>, String)> {
    let blocks = blocks.iter().flat_map(|rows| {
        let lines: Vec<_> = rows.clone().map(|row| Line::new(text, row)).collect();
        match comment {
            Comment::Line(start) => toggle_lines(&lines, start),
            Comment::Block(open, close) => toggle_block(text, &lines, open, close),
        }
    });
    blocks.collect()
}

/// The rows that the selections touch, joined where they share one. A selection that ends at the
/// start of a row does not reach it.
pub(crate) fn rows_of(
    text: &Rope,
    selections: impl IntoIterator<Item = Range<usize>>,
) -> Vec<Range<usize>> {
    let row = |offset| text.offset_to_point(offset).row;
    let rows = selections.into_iter().map(|it| {
        let (first, last) = (row(it.start), row(it.end));
        let is_before = last > first && text.line_start_offset(last) == it.end;
        first..last + usize::from(!is_before)
    });
    let mut rows: Vec<_> = rows.collect();
    rows.sort_by_key(|it| it.start);
    let mut joined: Vec<Range<usize>> = Vec::new();
    for rows in rows {
        match joined.last_mut() {
            Some(last) if rows.start < last.end => last.end = last.end.max(rows.end),
            _ => joined.push(rows),
        }
    }
    joined
}

struct Line {
    /// Where the text begins behind the indentation.
    start: usize,
    indent: String,
    /// Without the line break.
    text: String,
}

impl Line {
    fn new(text: &Rope, row: usize) -> Self {
        let line = text.slice_line(row).to_string();
        let line = line.trim_end_matches(['\n', '\r']);
        let content = line.trim_start();
        let indent = &line[..line.len() - content.len()];
        Self {
            start: text.line_start_offset(row) + indent.len(),
            indent: indent.to_string(),
            text: content.to_string(),
        }
    }
}

fn toggle_lines(lines: &[Line], token: &str) -> Vec<(Range<usize>, String)> {
    let is_blank = lines.iter().all(|it| it.text.is_empty());
    let lines = || lines.iter().filter(|it| is_blank || !it.text.is_empty());
    if lines().all(|it| it.text.starts_with(token)) {
        let removed = lines().map(|it| {
            let space = it.text[token.len()..].starts_with(' ');
            let end = it.start + token.len() + usize::from(space);
            (it.start..end, String::new())
        });
        return removed.collect();
    }
    let shared = |a: &str, b: &str| {
        let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b);
        same.count()
    };
    let first = lines().next().map_or("", |it| &it.indent);
    let indent = lines().map(|it| shared(first, &it.indent)).min();
    let added = lines().map(|it| {
        let at = it.start - it.indent.len() + indent.unwrap_or(0);
        (at..at, format!("{token} "))
    });
    added.collect()
}

fn toggle_block(
    text: &Rope,
    lines: &[Line],
    open: &str,
    close: &str,
) -> Vec<(Range<usize>, String)> {
    let has_text = |it: &&Line| !it.text.is_empty();
    let (Some(first), Some(last)) =
        (lines.iter().find(has_text), lines.iter().rfind(has_text))
    else {
        return Vec::new();
    };
    let (start, end) = (first.start, last.start + last.text.trim_end().len());
    let whole = text.slice(start..end).to_string();
    let inside = whole.strip_prefix(open);
    let inside = inside.and_then(|it| it.strip_suffix(close));
    // Two comments next to each other are not one.
    let Some(inside) = inside.filter(|it| !it.contains(close)) else {
        return vec![
            (start..start, format!("{open} ")),
            (end..end, format!(" {close}")),
        ];
    };
    let before = usize::from(inside.starts_with(' '));
    let after = usize::from(inside.len() > before && inside.ends_with(' '));
    vec![
        (start..start + open.len() + before, String::new()),
        (end - close.len() - after..end, String::new()),
    ]
}

#[cfg(test)]
// A list of one range is what is meant.
mod tests {
    use super::*;

    /// The text after the comments of all its rows were toggled.
    fn toggled(text: &str, comment: Comment) -> String {
        let rope = Rope::from(text);
        let rows = 0..rope.lines_len();
        let mut text = text.to_string();
        for (range, new) in toggle(&rope, &[rows], comment).into_iter().rev() {
            text.replace_range(range, &new);
        }
        text
    }

    #[test]
    fn a_comment_that_is_toggled_twice_is_what_it_was() {
        let (line, block) = (Comment::Line(";"), Comment::Block("(*", "*)"));
        for (comment, text, commented) in [
            (line, "a", "; a"),
            (line, "  a\n\n    b\r\n", "  ; a\n\n  ;   b\r\n"),
            (line, "", "; "),
            (line, "\ta\n  b", "; \ta\n;   b"),
            // One line that is no comment makes comments of all.
            (line, "; a\nb", "; ; a\n; b"),
            (block, "a", "(* a *)"),
            (block, "\n  a\n  b  \n", "\n  (* a\n  b *)  \n"),
            (block, "(* a *) + (* b *)", "(* (* a *) + (* b *) *)"),
        ] {
            assert_eq!(toggled(text, comment), commented, "{text:?}");
            if !commented.ends_with("*) *)") {
                assert_eq!(toggled(commented, comment), text, "{commented:?}");
            }
        }
        assert_eq!(toggled(";a", line), "a");
        assert_eq!(toggled("(*a*)", block), "a");
        assert_eq!(toggled("(* *)", block), "");
        assert_eq!(toggled("  \n", block), "  \n");
    }

    #[test]
    fn selections_on_one_row_are_one_block() {
        let text = Rope::from("a\nbb\nc\nd");
        assert_eq!(rows_of(&text, [2..2, 3..4]), [1..2]);
        // To the start of the row `d`, which is not selected.
        assert_eq!(rows_of(&text, [2..7, 0..1]), [0..1, 1..3]);
        assert_eq!(rows_of(&text, [8..8]), [3..4]);
        assert_eq!(rows_of(&Rope::from(""), [0..0]), [0..1]);
    }
}

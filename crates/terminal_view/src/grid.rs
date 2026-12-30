//! The screen of a terminal taken apart to what is drawn. It is walked once: neighbours with the same
//! background are one rectangle, and neighbours of the same look one text.

use std::ops::Range;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui_kit::Hsla;
use terminal::RawTerminal;

use crate::colors::{Palette, dimmed};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Underline {
    Straight,
    Wavy,
}

/// How a text looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub color: Hsla,
    pub is_bold: bool,
    pub is_italic: bool,
    pub underline: Option<(Underline, Hsla)>,
    pub is_struck: bool,
}

/// Neighbouring cells of one line and one look.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub line: usize,
    pub column: usize,
    pub text: String,
    pub look: Look,
    /// Each character is in a cell of its own. Otherwise it is one cell, whose character can be wide, or
    /// have marks, or come from another font.
    pub is_plain: bool,
}

/// A rectangle of cells.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fill {
    pub lines: Range<usize>,
    pub columns: Range<usize>,
    pub color: Hsla,
}

/// A cursor that is drawn over the text. The full block is a part of the backgrounds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cursor {
    pub line: usize,
    pub columns: Range<usize>,
    pub shape: CursorShape,
}

#[derive(Default)]
pub(crate) struct Grid {
    pub fills: Vec<Fill>,
    pub runs: Vec<Run>,
    pub cursor: Option<Cursor>,
}

impl Grid {
    pub fn of(raw: &RawTerminal, palette: &Palette, is_focused: bool) -> Self {
        let content = raw.term().renderable_content();
        let offset = i32::try_from(content.display_offset).unwrap_or(i32::MAX);
        let lines = raw.term().grid().screen_lines();
        // The line on the screen, `None` when it is moved out of it.
        let seen = |line: i32| {
            let line = usize::try_from(line.saturating_add(offset)).ok();
            line.filter(|line| *line < lines)
        };

        let mut grid = Self::default();
        let at = content.cursor.point;
        let is_wide = raw.term().grid()[at].flags.contains(Flags::WIDE_CHAR);
        let cursor = seen(at.line.0).map(|line| Cursor {
            line,
            columns: at.column.0..at.column.0 + if is_wide { 2 } else { 1 },
            shape: match content.cursor.shape {
                CursorShape::Block if !is_focused => CursorShape::HollowBlock,
                shape => shape,
            },
        });
        let cursor = cursor.filter(|it| it.shape != CursorShape::Hidden);
        let block = cursor
            .as_ref()
            .filter(|it| it.shape == CursorShape::Block)
            .cloned();

        for cell in content.display_iter {
            let Some(line) = seen(cell.point.line.0) else {
                continue;
            };
            let column = cell.point.column.0;
            let (mut color, mut fill) = colors(cell.cell, palette, content.colors);
            if content.selection.is_some_and(|it| it.contains(cell.point)) {
                fill = Some(palette.selection);
            }
            let is_under_cursor = block
                .as_ref()
                .is_some_and(|it| it.line == line && it.columns.contains(&column));
            if is_under_cursor {
                (color, fill) = (palette.background, Some(palette.cursor));
            }
            if let Some(fill) = fill {
                grid.fill(line, column, fill);
            }
            grid.write(line, column, cell.cell, color, palette, content.colors);
        }
        grid.join_lines();
        grid.cursor = cursor.filter(|_| block.is_none());
        grid
    }

    fn fill(&mut self, line: usize, column: usize, color: Hsla) {
        if let Some(last) = self.fills.last_mut()
            && last.lines.start == line
            && last.columns.end == column
            && last.color == color
        {
            last.columns.end += 1;
            return;
        }
        self.fills.push(Fill {
            lines: line..line + 1,
            columns: column..column + 1,
            color,
        });
    }

    /// The same rectangle in the next line makes the one above it higher.
    fn join_lines(&mut self) {
        let mut joined: Vec<Fill> = Vec::with_capacity(self.fills.len());
        // Where those begin that end at the line before the current one.
        let mut open = 0;
        for fill in self.fills.drain(..) {
            while joined
                .get(open)
                .is_some_and(|it| it.lines.end < fill.lines.start)
            {
                open += 1;
            }
            let above = joined[open..].iter_mut().find(|it| {
                it.lines.end == fill.lines.start
                    && it.columns == fill.columns
                    && it.color == fill.color
            });
            match above {
                Some(above) => above.lines.end = fill.lines.end,
                None => joined.push(fill),
            }
        }
        self.fills = joined;
    }

    fn write(
        &mut self,
        line: usize,
        column: usize,
        cell: &Cell,
        color: Hsla,
        palette: &Palette,
        changed: &Colors,
    ) {
        // The second half of a wide character, or a place where one did not fit.
        let empty = Flags::WIDE_CHAR_SPACER
            | Flags::LEADING_WIDE_CHAR_SPACER
            | Flags::HIDDEN;
        if cell.flags.intersects(empty) {
            return;
        }
        let underline = cell.flags.intersects(Flags::ALL_UNDERLINES).then(|| {
            let kind = if cell.flags.contains(Flags::UNDERCURL) {
                Underline::Wavy
            } else {
                Underline::Straight
            };
            let own = cell.underline_color();
            (kind, own.map_or(color, |own| palette.color(own, changed)))
        });
        let look = Look {
            color,
            is_bold: cell.flags.contains(Flags::BOLD),
            is_italic: cell.flags.contains(Flags::ITALIC),
            underline,
            is_struck: cell.flags.contains(Flags::STRIKEOUT),
        };
        let marks = cell.zerowidth().unwrap_or_default();
        // A tab is in its first cell, the others are empty.
        let character = if cell.c == '\t' { ' ' } else { cell.c };
        let is_blank = character == ' ' && marks.is_empty();
        if is_blank && underline.is_none() && !look.is_struck {
            return;
        }

        let is_plain =
            marks.is_empty() && (character.is_ascii_graphic() || is_blank);
        if is_plain
            && let Some(last) = self.runs.last_mut()
            && last.is_plain
            && last.line == line
            && last.look == look
        {
            // Between them there were only blank cells. An underline would be drawn under them.
            let blank = column - (last.column + last.text.len());
            if blank == 0 || (underline.is_none() && !look.is_struck) {
                last.text.extend(std::iter::repeat_n(' ', blank));
                last.text.push(character);
                return;
            }
        }
        let mut text = String::from(character);
        text.extend(marks);
        self.runs.push(Run {
            line,
            column,
            text,
            look,
            is_plain,
        });
    }
}

/// The colour of the text and that of the background, `None` is the one of the terminal.
fn colors(cell: &Cell, palette: &Palette, changed: &Colors) -> (Hsla, Option<Hsla>) {
    let mut color = palette.color(cell.fg, changed);
    if cell.flags.contains(Flags::DIM) {
        color = dimmed(color);
    }
    let is_plain = cell.bg == Color::Named(NamedColor::Background);
    let background = palette.color(cell.bg, changed);
    if cell.flags.contains(Flags::INVERSE) {
        (background, Some(color))
    } else {
        (
            color,
            (!is_plain || background != palette.background).then_some(background),
        )
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::grid::Scroll;
    use alacritty_terminal::index::Side;
    use alacritty_terminal::selection::SelectionType;
    use gpui_kit::{hsla, rgb};
    use terminal::Size as TerminalSize;
    use terminal::Spot;

    use super::*;

    const LINES: usize = 4;

    fn palette() -> Palette {
        let grey = |light: f32| hsla(0., 0., light, 1.);
        Palette {
            // Each has its own, so that they can be told apart.
            ansi: std::array::from_fn(|index| {
                let index = u8::try_from(index).expect("there are sixteen");
                hsla(f32::from(index) / 16., 1., 0.5, 1.)
            }),
            foreground: grey(0.9),
            background: grey(0.1),
            cursor: grey(1.),
            selection: grey(0.4),
        }
    }

    fn screen(text: &str) -> RawTerminal {
        let mut raw = RawTerminal::new(TerminalSize {
            columns: 12,
            lines: LINES,
        });
        // The cursor would be a run of its own in each test.
        raw.advance(b"\x1b[?25l");
        raw.advance(text.as_bytes());
        raw
    }

    /// The left half of a cell at the start, the right one would leave the cell out.
    fn spot((line, column): (i32, usize)) -> Spot {
        Spot {
            line,
            column,
            side: if line == 0 { Side::Left } else { Side::Right },
        }
    }

    fn grid(text: &str) -> Grid {
        Grid::of(&screen(text), &palette(), true)
    }

    /// The texts with their places.
    fn texts(grid: &Grid) -> Vec<(usize, usize, &str)> {
        let runs = grid.runs.iter();
        runs.map(|it| (it.line, it.column, it.text.as_str()))
            .collect()
    }

    fn fill(lines: Range<usize>, columns: Range<usize>, color: Hsla) -> Fill {
        Fill {
            lines,
            columns,
            color,
        }
    }

    #[test]
    fn neighbours_of_one_look_are_one_text() {
        let grid = grid("one two\r\n\x1b[31mred\x1b[0m \x1b[1mbold\x1b[0m\r\n  end");
        assert_eq!(
            texts(&grid),
            [
                (0, 0, "one two"),
                (1, 0, "red"),
                (1, 4, "bold"),
                (2, 2, "end")
            ]
        );
        let looks: Vec<_> = grid.runs.iter().map(|it| it.look).collect();
        assert_eq!(looks[0].color, palette().foreground);
        assert_eq!(looks[1].color, palette().ansi[1]);
        assert!(looks[2].is_bold && !looks[0].is_bold);
        assert!(grid.fills.is_empty() && grid.cursor.is_none());
    }

    #[test]
    fn wide_characters_and_marks_stay_in_their_cells() {
        // 漢 takes two cells, the acute is written after its letter, and the arrow is not in ASCII.
        let grid = grid("a漢b e\u{301}x →c");
        assert_eq!(
            texts(&grid),
            [
                (0, 0, "a"),
                (0, 1, "漢"),
                (0, 3, "b"),
                (0, 5, "e\u{301}"),
                (0, 6, "x"),
                (0, 8, "→"),
                (0, 9, "c")
            ]
        );
        let plain: Vec<_> = grid.runs.iter().map(|it| it.is_plain).collect();
        assert_eq!(plain, [true, false, true, false, true, false, true]);
    }

    #[test]
    #[expect(clippy::unreadable_literal, reason = "a colour is read as RRGGBB")]
    fn colours_of_all_kinds() {
        let grid = grid(
            "\x1b[92mg\x1b[38;5;196mc\x1b[38;5;244my\x1b[38;2;1;2;3mt\x1b[0;2md\x1b[0;8mhidden",
        );
        let colors: Vec<_> = grid.runs.iter().map(|it| it.look.color).collect();
        assert_eq!(
            colors,
            [
                palette().ansi[10],
                rgb(0xff0000).into(),
                rgb(0x808080).into(),
                rgb(0x010203).into(),
                dimmed(palette().foreground),
            ]
        );
    }

    #[test]
    #[expect(clippy::unreadable_literal, reason = "a colour is read as RRGGBB")]
    fn a_program_can_change_a_colour() {
        let grid = grid("\x1b]4;1;rgb:12/34/56\x07\x1b[31mred");
        assert_eq!(grid.runs[0].look.color, rgb(0x123456).into());
    }

    #[test]
    fn neighbouring_backgrounds_are_one_rectangle() {
        let blue = palette().ansi[4];
        let bar = "\x1b[44m ab \x1b[0m";
        let grid = grid(&format!("{bar}x\r\n{bar}\r\n\r\n{bar}"));
        assert_eq!(grid.fills, [fill(0..2, 0..4, blue), fill(3..4, 0..4, blue)]);

        // An inverted text has the colours the other way round.
        let inverted = super::tests::grid("\x1b[7mno\x1b[0m");
        let Palette {
            foreground,
            background,
            ..
        } = palette();
        assert_eq!(inverted.fills, [fill(0..1, 0..2, foreground)]);
        assert_eq!(inverted.runs[0].look.color, background);
    }

    #[test]
    #[expect(clippy::unreadable_literal, reason = "a colour is read as RRGGBB")]
    fn an_underline_is_only_where_it_was_printed() {
        let grid =
            grid("\x1b[4mu v\x1b[0m \x1b[4mw\x1b[0m \x1b[4:3;58;5;196mz\x1b[0;9ms");
        assert_eq!(
            texts(&grid),
            [(0, 0, "u v"), (0, 4, "w"), (0, 6, "z"), (0, 7, "s")]
        );
        let foreground = palette().foreground;
        assert_eq!(
            grid.runs[0].look.underline,
            Some((Underline::Straight, foreground))
        );
        assert_eq!(
            grid.runs[2].look.underline,
            Some((Underline::Wavy, rgb(0xff0000).into()))
        );
        assert!(grid.runs[3].look.is_struck);
    }

    #[test]
    fn the_cursor_is_a_block_with_focus_and_a_frame_without() {
        let raw = screen("\x1b[?25hab漢\x1b[1;2H");
        let focused = Grid::of(&raw, &palette(), true);
        assert_eq!(focused.fills, [fill(0..1, 1..2, palette().cursor)]);
        assert_eq!(texts(&focused), [(0, 0, "a"), (0, 1, "b"), (0, 2, "漢")]);
        assert_eq!(focused.runs[1].look.color, palette().background);
        assert_eq!(focused.cursor, None);

        let cursor = Grid::of(&raw, &palette(), false).cursor.unwrap();
        assert_eq!((cursor.line, cursor.columns), (0, 1..2));
        assert_eq!(cursor.shape, CursorShape::HollowBlock);

        // Over a wide character it is wide, and a program can choose a bar.
        let grid = grid("\x1b[?25h\x1b[6 q漢\x1b[1;1H");
        let cursor = grid.cursor.unwrap();
        assert_eq!((cursor.columns, cursor.shape), (0..2, CursorShape::Beam));
    }

    #[test]
    fn a_selection_is_a_background_and_its_text_can_be_copied() {
        let mut raw = screen("one two\r\nthree");
        let selected = |raw: &RawTerminal| {
            (Grid::of(raw, &palette(), true).fills, raw.selected())
        };
        let select = |raw: &mut RawTerminal, from, kind, to| {
            raw.select(spot(from), kind);
            raw.extend_selection(spot(to));
        };
        select(&mut raw, (0, 5), SelectionType::Semantic, (0, 5));
        let color = palette().selection;
        assert_eq!(
            selected(&raw),
            (vec![fill(0..1, 4..7, color)], Some("two".into()))
        );
        select(&mut raw, (0, 1), SelectionType::Simple, (1, 1));
        assert_eq!(raw.selected().as_deref(), Some("ne two\nth"));
        select(&mut raw, (1, 0), SelectionType::Lines, (1, 0));
        assert_eq!(raw.selected().as_deref(), Some("three\n"));
    }

    #[test]
    fn a_moved_history_is_drawn_from_its_place() {
        let mut raw = screen("1\r\n2\r\n3\r\n4\r\n5\r\n6");
        let first = |raw: &RawTerminal| {
            let grid = Grid::of(raw, &palette(), true);
            (grid.runs[0].line, grid.runs[0].text.clone())
        };
        assert_eq!(first(&raw), (0, "3".into()));
        raw.scroll(Scroll::Delta(1));
        assert_eq!(first(&raw), (0, "2".into()));
    }
}

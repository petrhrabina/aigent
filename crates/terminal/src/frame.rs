//! What is drawn of a terminal: a [`Frame`] is a copy of its screen, so the window can draw it while the
//! terminal goes on. [`Screen`] makes it, and of the lines only those that have changed.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use libghostty_vt::color::Rgb;
use libghostty_vt::kitty::graphics::ImageFormat;
use libghostty_vt::render::{
    CellIteration, CellIterator, Colors, Dirty, ImageIterator, ImageLayer,
    ImageProtocol, RenderState, RowIteration, RowIterator, Snapshot,
};
use libghostty_vt::screen::{CellWide, Screen as Which};
use libghostty_vt::style::{Style, StyleColor, Underline};
use libghostty_vt::terminal::{CursorStyle, Scrollbar};
use libghostty_vt::{Error, Terminal, mouse};

use crate::options::Options;

/// How a text looks. The colours are of sRGB.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a program turns each of them on and off alone"
)]
pub struct Look {
    /// The colour of the letters.
    pub color: Rgb,
    /// The letters are paler than their colour.
    pub is_faint: bool,
    /// The letters are thick.
    pub is_bold: bool,
    /// The letters are slanted.
    pub is_italic: bool,
    /// The line under them, without a colour it has that of the letters.
    pub underline: Option<(Underline, Option<Rgb>)>,
    /// There is a line through them.
    pub is_struck: bool,
    /// There is a line above them.
    pub is_overlined: bool,
}

/// How the text of a run is in its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Each character is in a cell of its own.
    Plain,
    /// One character with its marks, which can be wide or come from another font.
    Cluster,
}

/// Neighbouring cells of one look.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Which cells they are.
    pub columns: Range<u16>,
    /// What is in them.
    pub text: String,
    /// How it looks.
    pub look: Look,
    /// How the text is in the cells.
    pub kind: Kind,
}

/// Neighbouring cells of one background.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// Which cells they are.
    pub columns: Range<u16>,
    /// What is behind them.
    pub color: Rgb,
}

/// One line of the screen. Cells without a text and of the usual background are not in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// The backgrounds, from the left.
    pub fills: Vec<Fill>,
    /// The texts, from the left.
    pub runs: Vec<Run>,
}

/// Where the program writes.
#[derive(Clone, Debug, PartialEq)]
pub struct Cursor {
    /// From the top of the screen.
    pub row: u16,
    /// Two cells for a wide character.
    pub columns: Range<u16>,
    /// The shape that the program wants.
    pub style: CursorStyle,
    /// Whether it is to blink.
    pub does_blink: bool,
    /// Its colour.
    pub color: Rgb,
    /// That of the character under a full block.
    pub text: Rgb,
}

/// The pixels of a picture. One that is animated has others each time.
#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    /// The number that the program has given to it, the same for all its pixels.
    pub id: u32,
    /// The width and the height.
    pub size: (u32, u32),
    /// Red, green, blue and alpha of each pixel.
    pub pixels: Vec<u8>,
}

/// A picture that a program has put on the screen.
#[derive(Clone, Debug)]
pub struct Picture {
    /// What is on it.
    pub image: Arc<Image>,
    /// Whether it is under the text or over it.
    pub layer: ImageLayer,
    /// Its first cell. It can be out of the screen.
    pub column: i32,
    /// The line of its first cell.
    pub row: i32,
    /// From the corner of the first cell, in the pixels of the display as the size is.
    pub offset: (u32, u32),
    /// How large it is drawn.
    pub size: (u32, u32),
    /// The part of the image that is seen, in its own pixels: the corner and the size.
    pub source: [u32; 4],
    z: i32,
}

/// The cells of one line that belong to a link or a found text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// From the top of the screen.
    pub row: u16,
    /// Which cells they are.
    pub columns: Range<u16>,
}

/// An address in a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Where it leads.
    pub address: String,
    /// The cells of its text.
    pub spans: Vec<Span>,
}

/// What the terminal does not know of its screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// All texts that were found, but for the one that is selected.
    pub(crate) found: Vec<Span>,
    /// The selection is a found text, not one that the user has made.
    pub(crate) is_selection_found: bool,
    /// The link under the mouse.
    pub link: Option<Link>,
    /// Which text of how many the user is at, from one. Zero is none of them.
    pub search: Option<(usize, usize)>,
}

/// The screen as it was at one moment.
#[derive(Clone, Debug)]
pub struct Frame {
    /// From the top. A line that has not changed is the same one as in the last frame.
    pub lines: Vec<Arc<Line>>,
    /// What is behind all.
    pub background: Rgb,
    /// `None` when it is hidden or out of the screen.
    pub cursor: Option<Cursor>,
    /// In the order they are drawn in.
    pub pictures: Vec<Picture>,
    /// Which part of the history it is.
    pub scrollbar: Scrollbar,
    /// Whether the user has something selected.
    pub has_selection: bool,
    /// The program has the whole screen, on which there is no history.
    pub is_whole_screen: bool,
    /// The program gets what the mouse does.
    pub is_mouse_tracked: bool,
    /// How the mouse is to look over it.
    pub mouse_shape: mouse::Shape,
    /// What is found and where the mouse is.
    pub marks: Marks,
}

impl Frame {
    /// The text on the screen, without the spaces at the ends of lines and without empty lines at the end.
    #[must_use]
    pub fn text(&self) -> String {
        let lines = self.lines.iter().map(|line| {
            let mut text = String::new();
            let mut column = 0;
            for run in &line.runs {
                let blank = usize::from(run.columns.start.saturating_sub(column));
                text.extend(std::iter::repeat_n(' ', blank));
                text.push_str(&run.text);
                column = run.columns.end;
            }
            text.truncate(text.trim_end().len());
            text
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        text.trim_end().to_string()
    }
}

/// The colours of a text over those that it has.
#[derive(Clone, Copy)]
struct Highlight {
    background: Rgb,
    foreground: Rgb,
}

const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };

/// Of the found texts, and of the one that the user is at. They are those of Ghostty.
const FOUND: Highlight = Highlight {
    background: Rgb {
        r: 0xff,
        g: 0xe0,
        b: 0x82,
    },
    foreground: BLACK,
};
const FOUND_SELECTED: Highlight = Highlight {
    background: Rgb {
        r: 0xf2,
        g: 0xa5,
        b: 0x7e,
    },
    foreground: BLACK,
};

/// The colours that the user has chosen over those of the terminal.
#[derive(Clone, Copy)]
struct Paint {
    selection: Highlight,
    cursor_text: Rgb,
    bold: Rgb,
}

impl Paint {
    fn of(options: &Options) -> Self {
        Self {
            selection: Highlight {
                background: options.selection_background,
                foreground: options.selection_foreground,
            },
            cursor_text: options.cursor_text,
            bold: options.bold,
        }
    }
}

/// Remembers what was drawn the last time.
pub(crate) struct Screen {
    state: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
    images: ImageIterator<'static>,
    paint: Paint,
    lines: Vec<Arc<Line>>,
    marks: Marks,
    /// The pixels by the id of the image, with the generation of them.
    images_read: HashMap<u32, (u64, Arc<Image>)>,
}

impl Screen {
    pub fn new(options: &Options) -> Result<Self, Error> {
        Ok(Self {
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            images: ImageIterator::new()?,
            paint: Paint::of(options),
            lines: Vec::new(),
            marks: Marks::default(),
            images_read: HashMap::new(),
        })
    }

    /// Draws all lines anew the next time.
    pub fn configure(&mut self, options: &Options) {
        self.paint = Paint::of(options);
        self.lines.clear();
    }

    pub fn capture(
        &mut self,
        terminal: &Terminal<'_>,
        marks: &Marks,
    ) -> Result<Frame, Error> {
        let snapshot = self.state.update(terminal)?;
        let colors = snapshot.colors()?;
        let row_count = usize::from(snapshot.rows()?);
        // The found texts are not a part of the terminal, which so does not know that a line looks other.
        let is_whole = snapshot.dirty()? == Dirty::Full
            || self.lines.len() != row_count
            || self.marks != *marks
            || !marks.found.is_empty();
        self.lines.resize_with(row_count, Arc::default);
        self.marks.clone_from(marks);

        let mut rows = self.rows.update(&snapshot)?;
        let mut at = 0;
        while let Some(row) = rows.next() {
            if (is_whole || row.dirty()?)
                && let Some(line) = self.lines.get_mut(at)
            {
                let mut writer = Writer {
                    paint: &self.paint,
                    colors: &colors,
                    line: Line::default(),
                };
                writer.row(row, &mut self.cells, marks, at)?;
                *line = Arc::new(writer.line);
            }
            at += 1;
        }

        let cursor = cursor(&snapshot, &colors, &self.paint, &self.lines)?;
        let pictures =
            pictures(terminal, &snapshot, &mut self.images, &mut self.images_read)?;
        snapshot.clean()?;
        Ok(Frame {
            lines: self.lines.clone(),
            background: colors.background,
            cursor,
            pictures,
            scrollbar: terminal.scrollbar()?,
            has_selection: terminal.selection()?.is_some(),
            is_whole_screen: terminal.active_screen()? == Which::Alternate,
            is_mouse_tracked: terminal.is_mouse_tracking()?,
            // It can be one that these bindings do not know yet.
            mouse_shape: terminal.mouse_shape().unwrap_or(mouse::Shape::Text),
            marks: marks.clone(),
        })
    }
}

fn cursor(
    snapshot: &Snapshot<'_, '_>,
    colors: &Colors,
    paint: &Paint,
    lines: &[Arc<Line>],
) -> Result<Option<Cursor>, Error> {
    let cursor = snapshot.cursor()?;
    let Some(at) = cursor.viewport.filter(|_| cursor.visible) else {
        return Ok(None);
    };
    let column = at.x.saturating_sub(at.at_wide_tail.into());
    let runs = lines
        .get(usize::from(at.y))
        .map_or(&[][..], |it| &it.runs[..]);
    let wide = runs
        .iter()
        .find(|it| it.kind == Kind::Cluster && it.columns.start == column);
    Ok(Some(Cursor {
        row: at.y,
        columns: wide.map_or(column..column + 1, |it| it.columns.clone()),
        style: cursor.visual_style,
        does_blink: cursor.blinking,
        color: colors.cursor.unwrap_or(colors.foreground),
        text: paint.cursor_text,
    }))
}

/// Writes one line.
struct Writer<'a> {
    paint: &'a Paint,
    colors: &'a Colors,
    line: Line,
}

impl Writer<'_> {
    fn row(
        &mut self,
        row: &RowIteration<'static, '_>,
        cells: &mut CellIterator<'static>,
        marks: &Marks,
        at: usize,
    ) -> Result<(), Error> {
        let selection = row.selection()?;
        let found: Vec<_> = marks
            .found
            .iter()
            .filter(|it| usize::from(it.row) == at)
            .collect();
        let mut text = String::new();
        let mut cells = cells.update(row)?;
        let mut column = 0;
        while let Some(cell) = cells.next() {
            let is_selected = selection
                .is_some_and(|it| (it.start_x..=it.end_x).contains(&column));
            let highlight = if is_selected {
                Some(if marks.is_selection_found {
                    FOUND_SELECTED
                } else {
                    self.paint.selection
                })
            } else {
                let is_found = found.iter().any(|it| it.columns.contains(&column));
                is_found.then_some(FOUND)
            };
            self.cell(cell, column, highlight, &mut text)?;
            column += 1;
        }
        Ok(())
    }

    fn cell(
        &mut self,
        cell: &CellIteration<'static, '_>,
        column: u16,
        highlight: Option<Highlight>,
        text: &mut String,
    ) -> Result<(), Error> {
        let raw = cell.raw_cell()?;
        let style = if cell.has_styling()? {
            Some(cell.style()?)
        } else {
            None
        };
        let own_background = cell.bg_color()?;
        let mut foreground = self.foreground(cell, style.as_ref())?;
        let mut background = own_background;
        if style.is_some_and(|it| it.inverse) {
            background = Some(foreground);
            foreground = own_background.unwrap_or(self.colors.background);
        }
        if let Some(highlight) = highlight {
            background = Some(highlight.background);
            foreground = highlight.foreground;
        }
        if let Some(background) = background {
            self.fill(column, background);
        }

        let width = match raw.wide()? {
            CellWide::Narrow => 1,
            CellWide::Wide => 2,
            // The second half of a wide one, or a place where one did not fit.
            CellWide::SpacerTail | CellWide::SpacerHead => return Ok(()),
        };
        if style.is_some_and(|it| it.invisible) {
            return Ok(());
        }
        if raw.has_text()? {
            cell.graphemes_utf8(text)?;
        } else {
            text.clear();
        }
        // The place of a picture is written by this character.
        if text.starts_with('\u{10eeee}') {
            return Ok(());
        }
        let look = look(foreground, style.as_ref(), &self.colors.palette);
        self.write(column..column + width, text, look);
        Ok(())
    }

    fn foreground(
        &self,
        cell: &CellIteration<'static, '_>,
        style: Option<&Style>,
    ) -> Result<Rgb, Error> {
        let color = cell.fg_color()?.unwrap_or(self.colors.foreground);
        let is_own =
            style.is_none_or(|it| !it.bold || it.fg_color != StyleColor::None);
        Ok(if is_own { color } else { self.paint.bold })
    }

    fn fill(&mut self, column: u16, color: Rgb) {
        if let Some(last) = self.line.fills.last_mut()
            && last.columns.end == column
            && last.color == color
        {
            last.columns.end += 1;
            return;
        }
        self.line.fills.push(Fill {
            columns: column..column + 1,
            color,
        });
    }

    fn write(&mut self, columns: Range<u16>, text: &str, look: Look) {
        let is_decorated =
            look.underline.is_some() || look.is_struck || look.is_overlined;
        let mut letters = text.chars();
        let first = letters.next().unwrap_or(' ');
        let is_alone = letters.next().is_none();
        let is_blank = is_alone && matches!(first, ' ' | '\t' | '\0');
        if is_blank && !is_decorated {
            return;
        }
        let first = if is_blank { ' ' } else { first };
        if is_alone && (first.is_ascii_graphic() || is_blank) {
            if let Some(last) = self.line.runs.last_mut()
                && last.kind == Kind::Plain
                && last.look == look
            {
                // Between them there were only blank cells. A line would be drawn under them.
                let blank = usize::from(columns.start - last.columns.end);
                if blank == 0 || !is_decorated {
                    last.text.extend(std::iter::repeat_n(' ', blank));
                    last.text.push(first);
                    last.columns.end = columns.end;
                    return;
                }
            }
            self.line.runs.push(Run {
                columns,
                text: first.to_string(),
                look,
                kind: Kind::Plain,
            });
            return;
        }
        self.line.runs.push(Run {
            columns,
            text: text.to_string(),
            look,
            kind: Kind::Cluster,
        });
    }
}

fn look(color: Rgb, style: Option<&Style>, palette: &[Rgb; 256]) -> Look {
    let Some(style) = style else {
        return Look {
            color,
            is_faint: false,
            is_bold: false,
            is_italic: false,
            underline: None,
            is_struck: false,
            is_overlined: false,
        };
    };
    let underline = match style.underline_color {
        StyleColor::None => None,
        StyleColor::Palette(index) => Some(palette[usize::from(index.0)]),
        StyleColor::Rgb(color) => Some(color),
    };
    Look {
        color,
        is_faint: style.faint,
        is_bold: style.bold,
        is_italic: style.italic,
        underline: (style.underline != Underline::None)
            .then_some((style.underline, underline)),
        is_struck: style.strikethrough,
        is_overlined: style.overline,
    }
}

/// The pictures in the order they are drawn in. The pixels of one are read again only when they change.
fn pictures(
    terminal: &Terminal<'_>,
    snapshot: &Snapshot<'static, '_>,
    images: &mut ImageIterator<'static>,
    images_read: &mut HashMap<u32, (u64, Arc<Image>)>,
) -> Result<Vec<Picture>, Error> {
    let mut pictures = Vec::new();
    let mut seen = HashSet::new();
    let graphics = terminal.kitty_graphics()?;
    let mut placements = images.update(snapshot)?;
    while let Some(placement) = placements.next() {
        let Ok(ImageProtocol::Kitty) = placement.protocol() else {
            continue;
        };
        let id = placement.image_id()?;
        let generation = placement.image_generation()?;
        let Some(image) = graphics.image(id) else {
            continue;
        };
        let image_size = (image.width()?, image.height()?);
        let known = images_read.get(&id).filter(|(it, _)| *it == generation);
        let pixels = if let Some((_, pixels)) = known {
            pixels.clone()
        } else {
            let Some(data) = image.data()? else {
                continue;
            };
            let Some(pixels) = rgba(data, image.format()?, image_size) else {
                tracing::warn!("a picture of a program cannot be drawn");
                continue;
            };
            let pixels = Arc::new(Image {
                id,
                size: image_size,
                pixels,
            });
            images_read.insert(id, (generation, pixels.clone()));
            pixels
        };
        seen.insert(id);
        pictures.push(Picture {
            image: pixels,
            layer: placement.layer()?,
            column: placement.viewport_col()?,
            row: placement.viewport_row()?,
            offset: (placement.cell_offset_x()?, placement.cell_offset_y()?),
            size: (placement.pixel_width()?, placement.pixel_height()?),
            source: [
                placement.source_x()?,
                placement.source_y()?,
                placement.source_width()?,
                placement.source_height()?,
            ],
            z: placement.z()?,
        });
    }
    images_read.retain(|id, _| seen.contains(id));
    pictures.sort_by_key(|it| it.z);
    Ok(pictures)
}

/// `None` for data that are not what the image says of itself.
fn rgba(
    data: &[u8],
    format: ImageFormat,
    (width, height): (u32, u32),
) -> Option<Vec<u8>> {
    let pixel = |pixel: &[u8]| match *pixel {
        [grey] => [grey, grey, grey, u8::MAX],
        [grey, alpha] => [grey, grey, grey, alpha],
        [red, green, blue] => [red, green, blue, u8::MAX],
        [red, green, blue, alpha] => [red, green, blue, alpha],
        _ => [0; 4],
    };
    let bytes = match format {
        ImageFormat::Gray => 1,
        ImageFormat::GrayAlpha => 2,
        ImageFormat::Rgb => 3,
        ImageFormat::Rgba => 4,
        // It is decoded by the library.
        _ => return None,
    };
    let count = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
    let is_whole = data.len() == count.checked_mul(bytes)?;
    is_whole.then(|| data.chunks_exact(bytes).flat_map(pixel).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(text: &str) -> Frame {
        frame_with(text, &Options::default(), &Marks::default())
    }

    fn frame_with(text: &str, options: &Options, marks: &Marks) -> Frame {
        let mut terminal = Terminal::new(12, 3).unwrap();
        terminal
            .set_default_bg_color(options.background)
            .unwrap()
            .set_default_fg_color(options.foreground)
            .unwrap();
        terminal.vt_write(text.as_bytes());
        let mut screen = Screen::new(options).unwrap();
        screen.capture(&terminal, marks).unwrap()
    }

    #[test]
    fn the_text_has_a_wide_character_once_and_no_spaces_at_the_ends() {
        let frame = frame("漢  x  \r\n\r\n  y\x1b[7m \x1b[0m");
        assert_eq!(frame.text(), "漢  x\n\n  y");
    }

    fn texts(frame: &Frame, row: usize) -> Vec<(Range<u16>, &str, Kind)> {
        let runs = frame.lines[row].runs.iter();
        runs.map(|it| (it.columns.clone(), it.text.as_str(), it.kind))
            .collect()
    }

    #[test]
    fn neighbours_of_one_look_are_one_text() {
        let frame = frame("one two\r\n\x1b[31mred\x1b[0m \x1b[1mbold\x1b[0m");
        assert_eq!(texts(&frame, 0), [(0..7, "one two", Kind::Plain)]);
        assert_eq!(
            texts(&frame, 1),
            [(0..3, "red", Kind::Plain), (4..8, "bold", Kind::Plain)]
        );
        assert!(frame.lines[1].runs[1].look.is_bold);
        assert_ne!(
            frame.lines[1].runs[0].look.color,
            frame.lines[1].runs[1].look.color
        );
        assert_eq!(frame.lines[0].fills, [] as [Fill; 0]);
    }

    #[test]
    fn a_bold_text_has_the_colour_of_the_options_unless_it_has_its_own() {
        let bold = Rgb { r: 9, g: 8, b: 7 };
        let options = Options {
            bold,
            ..Options::default()
        };
        let frame = frame_with("\x1b[1ma\x1b[32mb", &options, &Marks::default());
        let runs = frame.lines[0].runs.iter();
        let colors: Vec<_> = runs.map(|it| it.look.color).collect();
        assert_eq!(colors[0], bold);
        assert_ne!(colors[1], bold);
    }

    #[test]
    fn wide_characters_marks_and_lines_have_their_own_cells() {
        let frame = frame("a漢b\r\ne\u{301}x\r\n→─█");
        assert_eq!(
            texts(&frame, 0),
            [
                (0..1, "a", Kind::Plain),
                (1..3, "漢", Kind::Cluster),
                (3..4, "b", Kind::Plain)
            ]
        );
        assert_eq!(texts(&frame, 1)[0], (0..1, "e\u{301}", Kind::Cluster));
        assert_eq!(
            texts(&frame, 2),
            [
                (0..1, "→", Kind::Cluster),
                (1..2, "─", Kind::Cluster),
                (2..3, "█", Kind::Cluster)
            ]
        );
    }

    #[test]
    fn an_inverted_text_and_a_background_are_fills() {
        let options = Options::default();
        let frame = frame("\x1b[7mno\x1b[0m\x1b[48;2;1;2;3m  \x1b[0m");
        assert_eq!(
            frame.lines[0].fills,
            [
                Fill {
                    columns: 0..2,
                    color: options.foreground
                },
                Fill {
                    columns: 2..4,
                    color: Rgb { r: 1, g: 2, b: 3 }
                }
            ]
        );
        assert_eq!(frame.lines[0].runs[0].look.color, options.background);
    }

    #[test]
    fn a_bold_text_has_the_colour_of_the_user_unless_it_has_its_own() {
        let bold = Rgb { r: 9, g: 8, b: 7 };
        let options = Options {
            bold,
            ..Options::default()
        };
        let frame = frame_with("\x1b[1ma\x1b[32mb", &options, &Marks::default());
        let colors: Vec<_> =
            frame.lines[0].runs.iter().map(|it| it.look.color).collect();
        assert_eq!(colors[0], bold);
        assert_ne!(colors[1], bold);
    }

    #[test]
    fn a_found_text_is_highlighted() {
        let marks = Marks {
            found: vec![Span {
                row: 0,
                columns: 4..7,
            }],
            ..Marks::default()
        };
        let frame = frame_with("one two", &Options::default(), &marks);
        assert_eq!(
            frame.lines[0].fills,
            [Fill {
                columns: 4..7,
                color: FOUND.background
            }]
        );
    }

    #[test]
    fn the_cursor_is_as_wide_as_its_character() {
        let cursor = frame("漢\x1b[1;1H\x1b[4 q").cursor.unwrap();
        assert_eq!((cursor.row, cursor.columns), (0, 0..2));
        assert_eq!(cursor.style, CursorStyle::Underline);
        assert_eq!(frame("\x1b[?25l").cursor, None);
    }

    #[test]
    fn only_a_changed_line_is_made_again() {
        let mut terminal = Terminal::new(12, 3).unwrap();
        terminal.vt_write(b"one\r\ntwo");
        let mut screen = Screen::new(&Options::default()).unwrap();
        let marks = Marks::default();
        let before = screen.capture(&terminal, &marks).unwrap();
        terminal.vt_write(b"!");
        let after = screen.capture(&terminal, &marks).unwrap();
        assert!(Arc::ptr_eq(&before.lines[0], &after.lines[0]));
        assert_eq!(texts(&after, 1), [(0..4, "two!", Kind::Plain)]);
    }

    #[test]
    fn a_picture_is_put_where_the_program_wants_it() {
        let mut terminal = Terminal::new(12, 3).unwrap();
        terminal.resize(12, 3, 10, 20).unwrap();
        terminal.set_kitty_image_storage_limit(1 << 20).unwrap();
        // One red pixel over two columns and one row.
        terminal.vt_write(b"ab\x1b_Ga=T,f=24,s=1,v=1,c=2,r=1;/wAA\x1b\\");
        let mut screen = Screen::new(&Options::default()).unwrap();
        let frame = screen.capture(&terminal, &Marks::default()).unwrap();
        let [picture] = &frame.pictures[..] else {
            panic!("there is one picture: {:?}", frame.pictures);
        };
        assert_eq!((picture.column, picture.row), (2, 0));
        assert_eq!((picture.size, picture.image.size), ((20, 20), (1, 1)));
        assert_eq!(picture.image.pixels, [255, 0, 0, 255]);
    }

    #[test]
    fn a_picture_in_any_format_has_its_colours() {
        let white = u8::MAX;
        for (format, pixel, expected) in [
            (ImageFormat::Gray, &[7][..], [7, 7, 7, white]),
            (ImageFormat::GrayAlpha, &[7, 8], [7, 7, 7, 8]),
            (ImageFormat::Rgb, &[7, 8, 9], [7, 8, 9, white]),
            (ImageFormat::Rgba, &[7, 8, 9, 10], [7, 8, 9, 10]),
        ] {
            // Two columns and three rows.
            let data = pixel.repeat(6);
            let drawn = rgba(&data, format, (2, 3));
            assert_eq!(drawn, Some(expected.repeat(6)), "{format:?}");
            let cut = rgba(&data[1..], format, (2, 3));
            assert_eq!(cut, None, "{format:?}, not whole");
        }
    }

    #[test]
    fn a_picture_that_a_program_replaces_has_its_new_pixels() {
        let mut terminal = Terminal::new(12, 3).unwrap();
        terminal.resize(12, 3, 10, 20).unwrap();
        terminal.set_kitty_image_storage_limit(1 << 20).unwrap();
        let mut screen = Screen::new(&Options::default()).unwrap();
        let mut show = |text: &str| {
            terminal.vt_write(text.as_bytes());
            let frame = screen.capture(&terminal, &Marks::default()).unwrap();
            frame.pictures[0].image.clone()
        };
        let red = show("\x1b_Ga=T,i=1,f=24,s=1,v=1;/wAA\x1b\\");
        assert_eq!(red.pixels, [255, 0, 0, 255]);
        assert!(Arc::ptr_eq(&red, &show("text")), "it is not read again");
        let green = show("\x1b[H\x1b_Ga=T,i=1,f=24,s=1,v=1;AP8A\x1b\\");
        assert_eq!(green.pixels, [0, 255, 0, 255]);
    }

    #[test]
    fn only_an_underlined_text_has_a_line_below_it() {
        let frame = frame("\x1b[4ma\x1b[0;1mb\x1b[0mc");
        let runs = frame.lines[0].runs.iter();
        let lines: Vec<_> = runs.map(|it| it.look.underline).collect();
        assert_eq!(lines, [Some((Underline::Single, None)), None, None]);
    }
}

//! What is drawn of a terminal: a [`Frame`] is a copy of its screen, so the window can draw it while the
//! terminal goes on. [`Screen`] makes it, and of the lines only those that have changed.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{Hsla, RenderImage};
use image::RgbaImage;
use libghostty_vt::color::Rgb;
use libghostty_vt::kitty::graphics::ImageFormat;
use libghostty_vt::render::{
    CellIteration, CellIterator, Colors, Dirty, ImageIterator, ImageLayer,
    ImageProtocol, RenderState, RowIteration, RowIterator, Snapshot,
};
use libghostty_vt::screen::CellWide;
use libghostty_vt::style::{Style, StyleColor, Underline};
use libghostty_vt::terminal::{CursorStyle, Scrollbar};
use libghostty_vt::{Error, Terminal, mouse};

use crate::config::{BoldColor, Config, Highlight};
use crate::gamut::{self, hsla};
use crate::sprites;

/// How a text looks.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a program turns each of them on and off alone"
)]
pub(crate) struct Look {
    pub color: Hsla,
    pub is_bold: bool,
    pub is_italic: bool,
    pub underline: Option<(Underline, Hsla)>,
    pub is_struck: bool,
    pub is_overlined: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Each character is in a cell of its own.
    Plain,
    /// One character with its marks, which can be wide or come from another font.
    Cluster,
    /// Lines and blocks that have to join those in the next cells, so no font draws them.
    Sprite(char),
}

/// Neighbouring cells of one look.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub columns: Range<u16>,
    pub text: String,
    pub look: Look,
    pub kind: Kind,
}

/// Neighbouring cells of one background.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fill {
    pub columns: Range<u16>,
    pub color: Hsla,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Line {
    pub fills: Vec<Fill>,
    pub runs: Vec<Run>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cursor {
    pub row: u16,
    pub columns: Range<u16>,
    pub style: CursorStyle,
    pub does_blink: bool,
    pub color: Hsla,
    /// Of the character under a full block.
    pub text: Hsla,
}

/// A picture that a program has put on the screen.
#[derive(Clone, Debug)]
pub(crate) struct Picture {
    pub image: Arc<RenderImage>,
    pub layer: ImageLayer,
    /// Its first cell. It can be out of the screen.
    pub column: i32,
    pub row: i32,
    /// From the corner of the first cell, in the pixels of the display as the size is.
    pub offset: (u32, u32),
    pub size: (u32, u32),
    /// The part of the image that is seen, in its own pixels: the corner and the size.
    pub source: [u32; 4],
    pub image_size: (u32, u32),
    z: i32,
}

/// The cells of one line that belong to a link or a found text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub row: u16,
    pub columns: Range<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub address: String,
    pub spans: Vec<Span>,
}

/// What the terminal does not know of its screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    /// All texts that were found, but for the one that is selected.
    pub found: Vec<Span>,
    /// The selection is a found text, not one that the user has made.
    pub is_selection_found: bool,
    /// The link under the mouse.
    pub link: Option<Link>,
    /// Which text of how many the user is at, from one. Zero is none of them.
    pub search: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub lines: Vec<Arc<Line>>,
    pub background: Hsla,
    pub cursor: Option<Cursor>,
    pub pictures: Vec<Picture>,
    pub scrollbar: Scrollbar,
    pub has_selection: bool,
    /// The program gets what the mouse does.
    pub is_mouse_tracked: bool,
    pub mouse_shape: mouse::Shape,
    pub marks: Marks,
}

/// The colours that the configuration gives over those of the terminal.
#[derive(Clone, Copy)]
struct Paint {
    selection_background: Option<Rgb>,
    selection_foreground: Option<Rgb>,
    cursor_text: Option<Rgb>,
    bold: Option<BoldColor>,
    faint: f32,
    found: Highlight,
    found_selected: Highlight,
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
    /// By the id of the image, each with the generation of its pixels.
    uploaded: HashMap<u32, (u64, Arc<RenderImage>)>,
}

impl Screen {
    pub fn new(config: &Config) -> Result<Self, Error> {
        Ok(Self {
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            images: ImageIterator::new()?,
            paint: Self::paint(config),
            lines: Vec::new(),
            marks: Marks::default(),
            uploaded: HashMap::new(),
        })
    }

    fn paint(config: &Config) -> Paint {
        Paint {
            selection_background: config.selection_background,
            selection_foreground: config.selection_foreground,
            cursor_text: config.cursor_text,
            bold: config.bold_color,
            faint: config.faint_opacity,
            found: config.search,
            found_selected: config.search_selected,
        }
    }

    /// Draws all lines anew the next time.
    pub fn configure(&mut self, config: &Config) {
        self.paint = Self::paint(config);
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
            pictures(terminal, &snapshot, &mut self.images, &mut self.uploaded)?;
        snapshot.clean()?;
        Ok(Frame {
            lines: self.lines.clone(),
            background: hsla(colors.background),
            cursor,
            pictures,
            scrollbar: terminal.scrollbar()?,
            has_selection: terminal.selection()?.is_some(),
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
        color: hsla(colors.cursor.unwrap_or(colors.foreground)),
        text: hsla(paint.cursor_text.unwrap_or(colors.background)),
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
                    self.paint.found_selected
                } else {
                    Highlight {
                        background: self
                            .paint
                            .selection_background
                            .unwrap_or(self.colors.foreground),
                        foreground: self
                            .paint
                            .selection_foreground
                            .unwrap_or(self.colors.background),
                    }
                })
            } else {
                let is_found = found.iter().any(|it| it.columns.contains(&column));
                is_found.then_some(self.paint.found)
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
            self.fill(column, hsla(background));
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
        let look = self.look(foreground, style.as_ref());
        self.write(column..column + width, text, look);
        Ok(())
    }

    fn foreground(
        &self,
        cell: &CellIteration<'static, '_>,
        style: Option<&Style>,
    ) -> Result<Rgb, Error> {
        let color = cell.fg_color()?.unwrap_or(self.colors.foreground);
        let Some(style) = style.filter(|it| it.bold) else {
            return Ok(color);
        };
        Ok(match (self.paint.bold, style.fg_color) {
            (Some(BoldColor::Color(bold)), StyleColor::None) => bold,
            (Some(BoldColor::Bright), StyleColor::Palette(index)) if index.0 < 8 => {
                self.colors.palette[usize::from(index.0) + 8]
            }
            _ => color,
        })
    }

    fn look(&self, foreground: Rgb, style: Option<&Style>) -> Look {
        let mut color = hsla(foreground);
        let Some(style) = style else {
            return Look {
                color,
                is_bold: false,
                is_italic: false,
                underline: None,
                is_struck: false,
                is_overlined: false,
            };
        };
        if style.faint {
            color = color.opacity(self.paint.faint);
        }
        let underline = match style.underline_color {
            StyleColor::None => color,
            StyleColor::Palette(index) => {
                hsla(self.colors.palette[usize::from(index.0)])
            }
            StyleColor::Rgb(color) => hsla(color),
        };
        Look {
            color,
            is_bold: style.bold,
            is_italic: style.italic,
            underline: (style.underline != Underline::None)
                .then_some((style.underline, underline)),
            is_struck: style.strikethrough,
            is_overlined: style.overline,
        }
    }

    fn fill(&mut self, column: u16, color: Hsla) {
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
        let kind = if is_alone && sprites::has(first) {
            Kind::Sprite(first)
        } else {
            Kind::Cluster
        };
        self.line.runs.push(Run {
            columns,
            text: text.to_string(),
            look,
            kind,
        });
    }
}

/// The pictures in the order they are drawn in. The pixels of one are read again only when they change.
fn pictures(
    terminal: &Terminal<'_>,
    snapshot: &Snapshot<'static, '_>,
    images: &mut ImageIterator<'static>,
    uploaded: &mut HashMap<u32, (u64, Arc<RenderImage>)>,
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
        let known = uploaded.get(&id).filter(|(it, _)| *it == generation);
        let pixels = if let Some((_, pixels)) = known {
            pixels.clone()
        } else {
            let Some(data) = image.data()? else {
                continue;
            };
            let Some(pixels) = render_image(data, image.format()?, image_size)
            else {
                tracing::warn!("a picture of a program cannot be drawn");
                continue;
            };
            let pixels = Arc::new(pixels);
            uploaded.insert(id, (generation, pixels.clone()));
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
            image_size,
            z: placement.z()?,
        });
    }
    uploaded.retain(|id, _| seen.contains(id));
    pictures.sort_by_key(|it| it.z);
    Ok(pictures)
}

/// The pixels as GPUI has them: blue, green, red and alpha.
fn render_image(
    data: &[u8],
    format: ImageFormat,
    (width, height): (u32, u32),
) -> Option<RenderImage> {
    let bgra = |pixel: &[u8]| match *pixel {
        [grey] => [grey, grey, grey, u8::MAX],
        [grey, alpha] => [grey, grey, grey, alpha],
        [red, green, blue] => {
            let [red, green, blue] = gamut::pixel([red, green, blue]);
            [blue, green, red, u8::MAX]
        }
        [red, green, blue, alpha] => {
            let [red, green, blue] = gamut::pixel([red, green, blue]);
            [blue, green, red, alpha]
        }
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
    let pixels = data.chunks_exact(bytes).flat_map(bgra).collect();
    let image = RgbaImage::from_raw(width, height, pixels)?;
    Some(RenderImage::new(vec![image::Frame::new(image)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(text: &str) -> Frame {
        frame_with(text, &Config::default(), &Marks::default())
    }

    fn frame_with(text: &str, config: &Config, marks: &Marks) -> Frame {
        let mut terminal = Terminal::new(12, 3).unwrap();
        terminal
            .set_default_bg_color(config.background)
            .unwrap()
            .set_default_fg_color(config.foreground)
            .unwrap();
        terminal.vt_write(text.as_bytes());
        let mut screen = Screen::new(config).unwrap();
        screen.capture(&terminal, marks).unwrap()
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
                (1..2, "─", Kind::Sprite('─')),
                (2..3, "█", Kind::Sprite('█'))
            ]
        );
    }

    #[test]
    fn an_inverted_text_and_a_background_are_fills() {
        let config = Config::default();
        let frame = frame("\x1b[7mno\x1b[0m\x1b[48;2;1;2;3m  \x1b[0m");
        assert_eq!(
            frame.lines[0].fills,
            [
                Fill {
                    columns: 0..2,
                    color: hsla(config.foreground)
                },
                Fill {
                    columns: 2..4,
                    color: hsla(Rgb { r: 1, g: 2, b: 3 })
                }
            ]
        );
        assert_eq!(frame.lines[0].runs[0].look.color, hsla(config.background));
    }

    #[test]
    fn a_bold_text_has_the_colour_of_the_configuration_unless_it_has_its_own() {
        let bold = Rgb { r: 9, g: 8, b: 7 };
        let config = Config {
            bold_color: Some(BoldColor::Color(bold)),
            ..Config::default()
        };
        let frame = frame_with("\x1b[1ma\x1b[32mb", &config, &Marks::default());
        let colors: Vec<_> =
            frame.lines[0].runs.iter().map(|it| it.look.color).collect();
        assert_eq!(colors[0], hsla(bold));
        assert_ne!(colors[1], hsla(bold));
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
        let config = Config::default();
        let frame = frame_with("one two", &config, &marks);
        assert_eq!(
            frame.lines[0].fills,
            [Fill {
                columns: 4..7,
                color: hsla(config.search.background)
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
        let mut screen = Screen::new(&Config::default()).unwrap();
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
        let mut screen = Screen::new(&Config::default()).unwrap();
        let frame = screen.capture(&terminal, &Marks::default()).unwrap();
        let [picture] = &frame.pictures[..] else {
            panic!("there is one picture: {:?}", frame.pictures);
        };
        assert_eq!((picture.column, picture.row), (2, 0));
        assert_eq!((picture.size, picture.image_size), ((20, 20), (1, 1)));
        assert_eq!(picture.image.as_bytes(0), Some(&[35, 51, 234, 255][..]));
    }
}

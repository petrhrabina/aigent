//! Draws a [`Frame`]: `prepaint` shapes its texts, `paint` puts all to its cells.

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{
    BorderStyle, Bounds, ContentMask, Corners, Font, FontStyle, FontWeight, Hsla,
    Pixels, Point, RenderImage, ShapedLine, SharedString, Size, TextRun,
    UnderlineStyle, Window, fill, font, outline, point, px, size,
};
use libghostty_vt::render::ImageLayer;
use libghostty_vt::style::Underline;
use libghostty_vt::terminal::CursorStyle;

use terminal::{Cursor, Frame, Kind, Line, Look, Picture, Run, Size as Cells};

use crate::gamut::hsla;
use crate::sprites;

/// What is used when the chosen font is not installed. Each Mac has it, and its letters are of one width.
const FALLBACK: &str = "Menlo";

/// How much of a faint text is left.
const FAINT: f32 = 0.5;

/// The font of a terminal and how big its cells are.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Metrics {
    font: Font,
    font_size: Pixels,
    pub cell: Size<Pixels>,
    /// How far each letter of the font moves the next one.
    advance: Pixels,
    /// One pixel of the display.
    pub pixel: Pixels,
}

impl Metrics {
    /// `line_height` is in the heights of the font. The display has another pixel in each window.
    pub fn new(
        (family, font_size): (&str, f32),
        line_height: f32,
        window: &Window,
    ) -> Self {
        let text_system = window.text_system();
        let mut font = font(SharedString::from(family.to_string()));
        // One that is not there is replaced by a font of the system, whose letters are not of one width.
        let found = text_system.get_font_for_id(text_system.resolve_font(&font));
        if !found.is_some_and(|it| it.family.eq_ignore_ascii_case(family)) {
            tracing::warn!(family, "the font of terminals is not installed");
            font.family = FALLBACK.into();
        }
        let font_size = px(font_size);
        let id = text_system.resolve_font(&font);
        let advance = text_system.ch_advance(id, font_size);
        let advance = advance.unwrap_or_else(|error| {
            tracing::warn!("the font has no digits: {error:#}");
            font_size * 0.6
        });
        let height = text_system.ascent(id, font_size)
            + text_system.descent(id, font_size).abs();
        // A cell is of whole pixels of the display, or its neighbours would not join.
        let scale = window.scale_factor();
        let pixel = px(1. / scale);
        let whole = |length: f32| pixel * length.round().max(1.);
        Self {
            font,
            font_size,
            cell: size(
                whole(f32::from(advance) * scale),
                whole(f32::from(height) * line_height * scale),
            ),
            advance,
            pixel,
        }
    }

    /// How many cells there are in a place, at least one.
    pub fn fit(&self, place: Size<Pixels>) -> Cells {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "only whole cells fit, and a display has no more than thousands of them"
        )]
        let whole = |count: f32| count.max(1.) as u16;
        Cells {
            columns: whole(place.width / self.cell.width).max(2),
            lines: whole(place.height / self.cell.height),
            cell_width: whole((self.cell.width / self.pixel).round()),
            cell_height: whole((self.cell.height / self.pixel).round()),
        }
    }

    fn font(&self, look: &Look) -> Font {
        let mut font = self.font.clone();
        if look.is_bold {
            font.weight = FontWeight::BOLD;
        }
        if look.is_italic {
            font.style = FontStyle::Italic;
        }
        font
    }

    pub fn cells(
        &self,
        origin: Point<Pixels>,
        row: u16,
        columns: Range<u16>,
    ) -> Bounds<Pixels> {
        let left = self.cell.width * f32::from(columns.start);
        let count = f32::from(columns.end.saturating_sub(columns.start));
        Bounds::new(
            origin + point(left, self.cell.height * f32::from(row)),
            size(self.cell.width * count, self.cell.height),
        )
    }

    fn shape(&self, text: &str, look: &Look, window: &Window) -> ShapedLine {
        let run = TextRun {
            len: text.len(),
            font: self.font(look),
            color: color_of(look),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = SharedString::from(text.to_string());
        window
            .text_system()
            .shape_line(text, self.font_size, &[run], None)
    }
}

fn color_of(look: &Look) -> Hsla {
    let color = hsla(look.color);
    if look.is_faint {
        color.opacity(FAINT)
    } else {
        color
    }
}

/// The character that no font draws: lines and blocks that have to join those in the next cells.
fn sprite_of(run: &Run) -> Option<char> {
    let mut letters = run.text.chars();
    let letter = letters.next().filter(|_| letters.next().is_none())?;
    (run.kind == Kind::Cluster && sprites::has(letter)).then_some(letter)
}

/// The texts of a frame, ready to be painted.
pub(crate) struct Shaped(Vec<Vec<Option<ShapedLine>>>);

pub(crate) fn shape(frame: &Frame, metrics: &Metrics, window: &Window) -> Shaped {
    let run = |run: &Run| {
        let is_text = sprite_of(run).is_none();
        is_text.then(|| metrics.shape(&run.text, &run.look, window))
    };
    let line = |line: &Arc<Line>| line.runs.iter().map(run).collect();
    Shaped(frame.lines.iter().map(line).collect())
}

/// How the cursor is seen now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CursorLook {
    Hidden,
    /// As the program wants it.
    Whole,
    /// Of a terminal that the user is not in.
    Hollow,
}

/// The pixels of a picture by its number, as the display has them.
pub(crate) type Images<'a> = &'a dyn Fn(u32) -> Option<Arc<RenderImage>>;

/// Paints the whole frame with its first cell at `origin`.
pub(crate) fn paint(
    frame: &Frame,
    shaped: &Shaped,
    painter: &Painter<'_>,
    cursor_look: CursorLook,
    window: &mut Window,
) {
    let (metrics, origin) = (painter.metrics, painter.origin);
    painter.pictures(frame, ImageLayer::BelowBackground, window);
    for (row, line) in (0..).zip(&frame.lines) {
        for it in &line.fills {
            let mut bounds = metrics.cells(origin, row, it.columns.clone());
            // Two in neighbouring lines are to join also where the display rounds.
            bounds.size.height += metrics.pixel / 4.;
            window.paint_quad(fill(bounds, hsla(it.color)));
        }
    }
    painter.pictures(frame, ImageLayer::BelowText, window);
    for (row, (line, texts)) in (0..).zip(frame.lines.iter().zip(&shaped.0)) {
        for (run, text) in line.runs.iter().zip(texts) {
            painter.run(row, run, text.as_ref(), color_of(&run.look), window);
        }
    }
    if let Some(cursor) = &frame.cursor {
        painter.cursor(cursor, cursor_look, frame, shaped, window);
    }
    painter.link(frame, window);
    painter.pictures(frame, ImageLayer::AboveText, window);
}

/// Where a frame is painted and by what.
pub(crate) struct Painter<'a> {
    pub metrics: &'a Metrics,
    pub origin: Point<Pixels>,
    pub images: Images<'a>,
}

impl Painter<'_> {
    fn run(
        &self,
        row: u16,
        run: &Run,
        text: Option<&ShapedLine>,
        color: Hsla,
        window: &mut Window,
    ) {
        let metrics = self.metrics;
        let place = metrics.cells(self.origin, row, run.columns.clone());
        if let Some(text) = text {
            self.text(run.kind, text, place, color, window);
        } else if let Some(sprite) = sprite_of(run) {
            let line = sprites::thickness(metrics.cell, metrics.pixel);
            sprites::paint(sprite, place, line, metrics.pixel, color, window);
        }
        self.decorate(place, &run.look, window);
    }

    /// Each letter goes to its own cell, so a font whose letters are not as wide as the cell is still in
    /// columns. A ligature is shaped as one letter with empty ones before it, so it stays whole.
    fn text(
        &self,
        kind: Kind,
        text: &ShapedLine,
        place: Bounds<Pixels>,
        color: Hsla,
        window: &mut Window,
    ) {
        let metrics = self.metrics;
        let above = (metrics.cell.height - text.ascent - text.descent) / 2.;
        let baseline = place.origin.y + above + text.ascent;
        let baseline = metrics.pixel * (baseline / metrics.pixel).round();
        let more = metrics.cell.width - metrics.advance;
        // A letter of another font can be narrower than its cells.
        let aside = if kind == Kind::Cluster {
            ((place.size.width - text.width) / 2.).max(px(0.))
        } else {
            px(0.)
        };
        for run in &text.runs {
            for glyph in &run.glyphs {
                let index = u16::try_from(glyph.index).unwrap_or(u16::MAX);
                let moved = if kind == Kind::Plain {
                    more * f32::from(index)
                } else {
                    aside
                };
                let at = point(
                    place.origin.x + glyph.position.x + moved,
                    baseline + glyph.position.y,
                );
                let size = metrics.font_size;
                let painted = if glyph.is_emoji {
                    window.paint_emoji(at, run.font_id, glyph.id, size)
                } else {
                    window.paint_glyph(at, run.font_id, glyph.id, size, color)
                };
                if let Err(error) = painted {
                    tracing::error!("a letter is not drawn: {error:#}");
                }
            }
        }
    }

    fn decorate(&self, place: Bounds<Pixels>, look: &Look, window: &mut Window) {
        let thick = sprites::thickness(self.metrics.cell, self.metrics.pixel);
        let mut line = |y: Pixels, color: Hsla| {
            let origin = point(place.origin.x, y);
            let bounds = Bounds::new(origin, size(place.size.width, thick));
            window.paint_quad(fill(bounds, color));
        };
        if look.is_struck {
            line(place.origin.y + place.size.height * 0.55, color_of(look));
        }
        if look.is_overlined {
            line(place.origin.y, color_of(look));
        }
        let Some((kind, color)) = look.underline else {
            return;
        };
        let color = color.map_or_else(|| color_of(look), hsla);
        let bottom = place.bottom() - thick * 2.;
        match kind {
            Underline::Double => {
                line(bottom - thick, color);
                line(bottom + thick, color);
            }
            Underline::Curly => {
                let style = UnderlineStyle {
                    thickness: thick,
                    color: Some(color),
                    wavy: true,
                };
                let origin = point(place.origin.x, bottom - thick);
                window.paint_underline(origin, place.size.width, &style);
            }
            Underline::Dotted | Underline::Dashed => {
                let step = if kind == Underline::Dotted {
                    thick * 2.
                } else {
                    self.metrics.cell.width / 1.5
                };
                let mut x = place.left();
                while x < place.right() {
                    let dash = Bounds::new(point(x, bottom), size(step / 2., thick));
                    window.paint_quad(fill(dash, color));
                    x += step;
                }
            }
            _ => line(bottom, color),
        }
    }

    fn cursor(
        &self,
        cursor: &Cursor,
        look: CursorLook,
        frame: &Frame,
        shaped: &Shaped,
        window: &mut Window,
    ) {
        let metrics = self.metrics;
        let cell = metrics.cells(self.origin, cursor.row, cursor.columns.clone());
        let thick = sprites::thickness(metrics.cell, metrics.pixel);
        let mut bounds = cell;
        let style = match look {
            CursorLook::Hidden => return,
            CursorLook::Hollow => CursorStyle::BlockHollow,
            CursorLook::Whole => cursor.style,
        };
        match style {
            CursorStyle::Bar => bounds.size.width = thick,
            CursorStyle::Underline => {
                bounds.origin.y = cell.bottom() - thick;
                bounds.size.height = thick;
            }
            CursorStyle::BlockHollow => {
                let frame = outline(cell, hsla(cursor.color), BorderStyle::Solid);
                window.paint_quad(frame);
                return;
            }
            _ => {}
        }
        window.paint_quad(fill(bounds, hsla(cursor.color)));
        if bounds != cell {
            return;
        }
        // The character under a full block is drawn over it in another colour.
        let row = usize::from(cursor.row);
        let (Some(line), Some(texts)) = (frame.lines.get(row), shaped.0.get(row))
        else {
            return;
        };
        let under = line
            .runs
            .iter()
            .zip(texts)
            .find(|(run, _)| run.columns.contains(&cursor.columns.start));
        if let Some((run, text)) = under {
            let mask = ContentMask { bounds: cell };
            window.with_content_mask(Some(mask), |window| {
                let color = hsla(cursor.text);
                self.run(cursor.row, run, text.as_ref(), color, window);
            });
        }
    }

    fn link(&self, frame: &Frame, window: &mut Window) {
        let Some(link) = &frame.marks.link else {
            return;
        };
        let thick = sprites::thickness(self.metrics.cell, self.metrics.pixel);
        for span in &link.spans {
            let under = frame.lines.get(usize::from(span.row));
            let color = under
                .and_then(|under| {
                    let runs = &mut under.runs.iter();
                    runs.find(|it| it.columns.contains(&span.columns.start))
                })
                .map(|run| color_of(&run.look));
            let place =
                self.metrics
                    .cells(self.origin, span.row, span.columns.clone());
            let origin = point(place.origin.x, place.bottom() - thick * 2.);
            let bounds = Bounds::new(origin, size(place.size.width, thick));
            if let Some(color) = color {
                window.paint_quad(fill(bounds, color));
            }
        }
    }

    fn pictures(&self, frame: &Frame, layer: ImageLayer, window: &mut Window) {
        for picture in frame.pictures.iter().filter(|it| it.layer == layer) {
            // The pixels of a new one are on their way.
            let Some(pixels) = (self.images)(picture.image.id) else {
                continue;
            };
            let (place, image) = self.places(picture);
            let painted = window.paint_image(
                place,
                image,
                Corners::default(),
                pixels,
                0,
                false,
            );
            if let Err(error) = painted {
                tracing::error!("a picture is not drawn: {error:#}");
            }
        }
    }

    /// The part that is seen, and where the whole image would be around it.
    fn places(&self, picture: &Picture) -> (Bounds<Pixels>, Bounds<Pixels>) {
        let metrics = self.metrics;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a display has no more than thousands of pixels"
        )]
        let (length, cells) = (
            |pixels: u32| metrics.pixel * pixels as f32,
            |count: i32, cell: Pixels| cell * count as f32,
        );
        let origin = self.origin
            + point(
                cells(picture.column, metrics.cell.width) + length(picture.offset.0),
                cells(picture.row, metrics.cell.height) + length(picture.offset.1),
            );
        let place = Bounds::new(
            origin,
            size(length(picture.size.0), length(picture.size.1)),
        );
        let [x, y, width, height] = picture.source;
        let scale_x = length(picture.size.0) / length(width.max(1));
        let scale_y = length(picture.size.1) / length(height.max(1));
        let image = Bounds::new(
            origin - point(length(x) * scale_x, length(y) * scale_y),
            size(
                length(picture.image.size.0) * scale_x,
                length(picture.image.size.1) * scale_y,
            ),
        );
        (place, image)
    }
}

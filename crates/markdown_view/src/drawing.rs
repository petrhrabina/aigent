//! Formulas inside a line of text.
//!
//! A text layout has no place for a picture. No-break spaces as wide as the
//! formula keep one free, and [`crate::text::MdText`] draws the formula there.

use std::hash::{DefaultHasher, Hash, Hasher};

use floem::{
    peniko::Color,
    text::{Attrs, AttrsList, FamilyOwned, LineHeightValue, TextLayout},
};
use math::Setting;
use usvg::Tree;

/// Size of a formula relative to the text around it. The letters of the
/// formula fonts are small for their size; KaTeX uses this ratio too.
pub(crate) const MATH_SCALE: f32 = 1.21;

/// What a place in a text is kept free with.
pub(crate) const BLANK: char = '\u{A0}';

/// How far the middle of the space a font needs for its letters is above the
/// baseline, times two, in ems. It hardly differs among fonts.
const FONT_LIFT: f32 = 0.7;

/// A formula ready to be drawn in a line of text.
pub(crate) struct Drawing {
    pub tree: Tree,
    /// Identifies the picture in the renderer's cache.
    pub hash: Vec<u8>,
    /// Sizes in pixels.
    pub width: f32,
    /// Above the baseline.
    pub height: f32,
    /// Below the baseline.
    pub depth: f32,
}

impl std::fmt::Debug for Drawing {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Drawing")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("depth", &self.depth)
            .finish()
    }
}

/// The 8-bit parts of a colour.
pub(crate) fn rgba(color: Color) -> [u8; 4] {
    let color = color.to_rgba8();
    [color.r, color.g, color.b, color.a]
}

impl Drawing {
    /// Typesets a formula for text of the given size. `None` when it cannot
    /// be: its source is shown then.
    pub(crate) fn new(
        source: &str,
        display: bool,
        font_size: f32,
        color: Color,
    ) -> Option<Self> {
        let setting = Setting {
            display,
            font_size: font_size * MATH_SCALE,
            color: rgba(color),
        };
        let formula = match math::render(source, setting) {
            Ok(formula) => formula,
            Err(error) => {
                tracing::debug!(source, "formula is shown as its source: {error}");
                return None;
            }
        };
        let tree = match Tree::from_str(&formula.svg, &usvg::Options::default()) {
            Ok(tree) => tree,
            Err(error) => {
                tracing::warn!(source, "formula is not valid SVG: {error}");
                return None;
            }
        };
        let mut hasher = DefaultHasher::new();
        formula.svg.hash(&mut hasher);
        Some(Self {
            tree,
            hash: hasher.finish().to_le_bytes().to_vec(),
            width: formula.width,
            height: formula.height,
            depth: formula.depth,
        })
    }

    /// The blanks that keep the place of the formula in text of the given
    /// font: how many, their font size, and the height of their line, which is
    /// at least `line_height`.
    pub(crate) fn blanks(
        &self,
        family: &[FamilyOwned],
        font_size: f32,
        line_height: f32,
    ) -> (usize, f32, LineHeightValue) {
        let blank = blank_width(family, font_size);
        let count = (self.width / blank).ceil().max(1.0);
        let size = font_size * self.width / (count * blank);
        // Half of what a line has over its letters is above them.
        let lift = FONT_LIFT * size;
        let needed = (2.0 * self.height - lift).max(2.0 * self.depth + lift);
        let line_height = LineHeightValue::Pt(needed.max(line_height));
        (count as usize, size, line_height)
    }
}

/// Width of a blank in a font.
fn blank_width(family: &[FamilyOwned], font_size: f32) -> f32 {
    const COUNT: usize = 32;
    let mut attrs = Attrs::new().font_size(font_size);
    if !family.is_empty() {
        attrs = attrs.family(family);
    }
    let text = BLANK.to_string().repeat(COUNT);
    let layout = TextLayout::new_with_text(&text, AttrsList::new(attrs), None);
    let width = layout.size().width as f32 / COUNT as f32;
    if width.is_finite() && width > 0.0 {
        width
    } else {
        // No font has it: a width that keeps the numbers sound.
        font_size * 0.25
    }
}

//! Colours, fonts and metrics of rendered Markdown.

use floem::peniko::Color;
use markdown::AlertKind;
use mermaid::RenderOptions;

/// The accent colour of each kind of GFM alert (`> [!NOTE]`, ...).
#[derive(Debug, Clone, PartialEq)]
pub struct AlertColors {
    /// Colour of `[!NOTE]`.
    pub note: Color,
    /// Colour of `[!TIP]`.
    pub tip: Color,
    /// Colour of `[!IMPORTANT]`.
    pub important: Color,
    /// Colour of `[!WARNING]`.
    pub warning: Color,
    /// Colour of `[!CAUTION]`.
    pub caution: Color,
}

impl AlertColors {
    /// The colour of the given alert kind.
    pub fn color(&self, kind: AlertKind) -> Color {
        match kind {
            AlertKind::Note => self.note,
            AlertKind::Tip => self.tip,
            AlertKind::Important => self.important,
            AlertKind::Warning => self.warning,
            AlertKind::Caution => self.caution,
        }
    }
}

/// Everything about the look of rendered Markdown that the host decides.
///
/// The views never read colours or fonts from anywhere else, so the crate
/// does not depend on the application's configuration. Start from
/// [`MarkdownTheme::dark`] or [`MarkdownTheme::light`] and override fields
/// with the values of the editor theme.
#[derive(Debug, Clone, PartialEq)]
pub struct MarkdownTheme {
    /// Whether the surface the Markdown is shown on is dark. Only used to
    /// pick the dark variant of derived diagram colours.
    pub dark: bool,
    /// Colour of the surface the Markdown is shown on. It is not painted by
    /// the views (the host paints its own background); diagram colours that
    /// depend on contrast are derived from it.
    pub background: Color,
    /// Colour of body text.
    pub text: Color,
    /// Colour of de-emphasised text: metadata, placeholders,
    /// language labels, list markers.
    pub dim_text: Color,
    /// Colour of headings.
    pub heading: Color,
    /// Colour of links and footnote references, and behind highlighted lines
    /// of code.
    pub link: Color,
    /// Colour of text in code blocks and inline code.
    pub code_text: Color,
    /// Background of code blocks, math blocks and metadata blocks.
    pub code_block_background: Color,
    /// Background of inline code spans.
    pub inline_code_background: Color,
    /// Colour of the bar on the left of block quotes.
    pub blockquote_bar: Color,
    /// Colour of text inside block quotes.
    pub blockquote_text: Color,
    /// Colour of table cell borders.
    pub table_border: Color,
    /// Background of the table header row.
    pub table_header_background: Color,
    /// Colour of thematic breaks and of the line under level 1 and 2
    /// headings.
    pub rule: Color,
    /// Accent colours of GFM alerts.
    pub alerts: AlertColors,
    /// Colours of the series of a chart, given in this order. They have to
    /// be told apart, also by the colour blind, from the one before and after.
    pub series: [Color; 8],
    /// Background of selected text.
    pub selection: Color,
    /// Colour of error messages (failed diagrams).
    pub error: Color,
    /// Font families of prose, as a comma separated list in order of
    /// preference (CSS `font-family` syntax). Empty means the system default.
    pub prose_font_family: String,
    /// Font families of code, as a comma separated list.
    pub monospace_font_family: String,
    /// Font size of body text in pixels.
    pub font_size: f32,
    /// Line height of text as a multiple of its font size.
    pub line_height: f32,
    /// Size of code relative to the surrounding text.
    pub code_font_scale: f32,
    /// Font size of headings of level 1 to 6 relative to [`Self::font_size`].
    pub heading_scale: [f32; 6],
    /// Vertical space between blocks in pixels.
    pub block_spacing: f32,
    /// Indentation of list items and width of the marker column in pixels.
    pub list_indent: f32,
    /// Padding inside code blocks, table cells' horizontal padding and
    /// similar boxes, in pixels.
    pub box_padding: f32,
    /// Padding around the whole document in [`crate::markdown_view`].
    pub document_padding: f32,
    /// Width at which text columns stop growing in
    /// [`crate::markdown_view`], in pixels. `None` uses the full width.
    pub max_content_width: Option<f32>,
}

impl MarkdownTheme {
    /// Largest heading level.
    pub(crate) const MAX_HEADING_LEVEL: u8 = 6;

    /// A theme for dark surfaces.
    pub fn dark() -> Self {
        Self {
            dark: true,
            background: Color::from_rgb8(0x28, 0x2C, 0x34),
            text: Color::from_rgb8(0xAB, 0xB2, 0xBF),
            dim_text: Color::from_rgb8(0x7F, 0x84, 0x8E),
            heading: Color::from_rgb8(0xE6, 0xE9, 0xEF),
            link: Color::from_rgb8(0x61, 0xAF, 0xEF),
            code_text: Color::from_rgb8(0xC8, 0xCC, 0xD4),
            code_block_background: Color::from_rgb8(0x21, 0x25, 0x2B),
            inline_code_background: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0x1C),
            blockquote_bar: Color::from_rgb8(0x4B, 0x52, 0x63),
            blockquote_text: Color::from_rgb8(0x9A, 0xA1, 0xAE),
            table_border: Color::from_rgb8(0x3E, 0x44, 0x51),
            table_header_background: Color::from_rgb8(0x2F, 0x34, 0x3D),
            rule: Color::from_rgb8(0x3E, 0x44, 0x51),
            alerts: AlertColors {
                note: Color::from_rgb8(0x4C, 0x9A, 0xFF),
                tip: Color::from_rgb8(0x3F, 0xB9, 0x50),
                important: Color::from_rgb8(0xA3, 0x71, 0xF7),
                warning: Color::from_rgb8(0xD2, 0x99, 0x22),
                caution: Color::from_rgb8(0xF8, 0x51, 0x49),
            },
            series: [
                Color::from_rgb8(0x33, 0x8C, 0xED),
                Color::from_rgb8(0xE7, 0x66, 0x24),
                Color::from_rgb8(0x00, 0xA8, 0x88),
                Color::from_rgb8(0xD2, 0x8E, 0x05),
                Color::from_rgb8(0xE2, 0x4D, 0x8B),
                Color::from_rgb8(0x0A, 0xAC, 0x23),
                Color::from_rgb8(0x98, 0x87, 0xEF),
                Color::from_rgb8(0xEB, 0x62, 0x63),
            ],
            selection: Color::from_rgba8(0x61, 0xAF, 0xEF, 0x59),
            error: Color::from_rgb8(0xF8, 0x51, 0x49),
            ..Self::metrics()
        }
    }

    /// A theme for light surfaces.
    pub fn light() -> Self {
        Self {
            dark: false,
            background: Color::from_rgb8(0xFF, 0xFF, 0xFF),
            text: Color::from_rgb8(0x1F, 0x23, 0x28),
            dim_text: Color::from_rgb8(0x65, 0x6D, 0x76),
            heading: Color::from_rgb8(0x11, 0x14, 0x18),
            link: Color::from_rgb8(0x09, 0x69, 0xDA),
            code_text: Color::from_rgb8(0x24, 0x29, 0x2F),
            code_block_background: Color::from_rgb8(0xF6, 0xF8, 0xFA),
            inline_code_background: Color::from_rgba8(0x1F, 0x23, 0x28, 0x14),
            blockquote_bar: Color::from_rgb8(0xD0, 0xD7, 0xDE),
            blockquote_text: Color::from_rgb8(0x59, 0x63, 0x6E),
            table_border: Color::from_rgb8(0xD0, 0xD7, 0xDE),
            table_header_background: Color::from_rgb8(0xF6, 0xF8, 0xFA),
            rule: Color::from_rgb8(0xD0, 0xD7, 0xDE),
            alerts: AlertColors {
                note: Color::from_rgb8(0x09, 0x69, 0xDA),
                tip: Color::from_rgb8(0x1A, 0x7F, 0x37),
                important: Color::from_rgb8(0x82, 0x50, 0xDF),
                warning: Color::from_rgb8(0x9A, 0x67, 0x00),
                caution: Color::from_rgb8(0xCF, 0x22, 0x2E),
            },
            series: [
                Color::from_rgb8(0x25, 0x7D, 0xE0),
                Color::from_rgb8(0xF4, 0x72, 0x30),
                Color::from_rgb8(0x00, 0xB8, 0x94),
                Color::from_rgb8(0xF2, 0xA6, 0x00),
                Color::from_rgb8(0xEE, 0x7F, 0xAC),
                Color::from_rgb8(0x00, 0x8A, 0x17),
                Color::from_rgb8(0x6A, 0x4C, 0xE2),
                Color::from_rgb8(0xEC, 0x46, 0x47),
            ],
            selection: Color::from_rgba8(0x09, 0x69, 0xDA, 0x40),
            error: Color::from_rgb8(0xCF, 0x22, 0x2E),
            ..Self::metrics()
        }
    }

    /// Fonts and sizes shared by the built-in themes. The colours are
    /// placeholders that [`Self::dark`] and [`Self::light`] overwrite.
    fn metrics() -> Self {
        let none = Color::TRANSPARENT;
        Self {
            dark: false,
            background: none,
            text: none,
            dim_text: none,
            heading: none,
            link: none,
            code_text: none,
            code_block_background: none,
            inline_code_background: none,
            blockquote_bar: none,
            blockquote_text: none,
            table_border: none,
            table_header_background: none,
            rule: none,
            alerts: AlertColors {
                note: none,
                tip: none,
                important: none,
                warning: none,
                caution: none,
            },
            series: [none; 8],
            selection: none,
            error: none,
            prose_font_family: String::new(),
            monospace_font_family: "monospace".to_string(),
            font_size: 14.0,
            line_height: 1.5,
            code_font_scale: 0.9,
            heading_scale: [2.0, 1.5, 1.25, 1.0, 0.875, 0.85],
            block_spacing: 14.0,
            list_indent: 26.0,
            box_padding: 12.0,
            document_padding: 24.0,
            max_content_width: Some(920.0),
        }
    }

    /// Font size in pixels of a heading of the given level. Levels outside
    /// 1 to 6 are clamped.
    pub(crate) fn heading_font_size(&self, level: u8) -> f32 {
        let index = usize::from(level.clamp(1, Self::MAX_HEADING_LEVEL)) - 1;
        let scale = self.heading_scale[index];
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self.font_size * scale
    }

    /// The colour of a series of a chart. Those past the last colour share a
    /// grey: a colour for a second time would say that they are the same.
    pub(crate) fn series_color(&self, index: usize) -> Color {
        self.series.get(index).copied().unwrap_or(self.dim_text)
    }

    /// Font size in pixels of code shown next to text of size `base`.
    pub fn code_font_size(&self, base: f32) -> f32 {
        base * self.code_font_scale
    }

    /// The options Mermaid diagrams are rendered with under this theme.
    ///
    /// Only the fields used here take part in diagram caching, so changing
    /// any other field of the theme does not re-render diagrams.
    pub(crate) fn mermaid_options(&self) -> RenderOptions {
        let base = if self.dark {
            RenderOptions::dark()
        } else {
            RenderOptions::light()
        };
        RenderOptions {
            dark: self.dark,
            background: mermaid_color(self.background),
            paint_background: false,
            foreground: mermaid_color(self.text),
            line: mermaid_color(self.dim_text),
            node_fill: mermaid_color(self.code_block_background),
            accent: mermaid_color(self.link),
            font_size: mermaid_font_size(self.font_size),
            ..base
        }
    }
}

impl Default for MarkdownTheme {
    /// The same as [`MarkdownTheme::dark`].
    fn default() -> Self {
        Self::dark()
    }
}

/// The diagram font size for a body font size: the diagram renderer only
/// accepts sizes in a limited range.
fn mermaid_font_size(font_size: f32) -> f32 {
    if font_size.is_finite() {
        font_size.clamp(MERMAID_MIN_FONT_SIZE, MERMAID_MAX_FONT_SIZE)
    } else {
        RenderOptions::DEFAULT_FONT_SIZE
    }
}

/// Smallest base font size the diagram renderer accepts.
const MERMAID_MIN_FONT_SIZE: f32 = 10.0;
/// Largest base font size the diagram renderer accepts.
const MERMAID_MAX_FONT_SIZE: f32 = 24.0;

/// Converts a floem colour to the 8-bit colour type of the diagram renderer.
pub(crate) fn mermaid_color(color: Color) -> mermaid::Color {
    let rgba = color.to_rgba8();
    mermaid::Color::rgba(rgba.r, rgba.g, rgba.b, rgba.a)
}

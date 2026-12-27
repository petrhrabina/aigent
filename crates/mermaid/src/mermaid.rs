//! Renders Mermaid diagrams to self-contained SVG.
//!
//! [`render`] lays a diagram out with the pure-Rust `merman` renderer and
//! then converts all text to outline paths using fonts embedded in the
//! crate (DejaVu Sans and DejaVu Sans Mono). The resulting SVG contains no
//! `<text>` elements, so it draws correctly in SVG consumers that have no
//! fonts loaded.
//!
//! Labels are measured during layout with the same embedded font and the
//! same shaping engine that later draw them, so text fits its boxes and the
//! output is identical on every machine.
//!
//! Supported diagram families: flowchart/graph, sequence, class, state, ER,
//! gantt, pie, journey, gitGraph, mindmap, timeline, quadrant chart, XY
//! chart, sankey, requirement, C4, block, packet, kanban, architecture,
//! radar, treemap, cynefin, event modeling, ishikawa, railroad, tree view,
//! venn, wardley, ZenUML and JSON.
//!
//! Limits worth knowing:
//! - Only regular weights of the two fonts are embedded: bold and italic
//!   text is drawn upright in the regular weight.
//! - Characters the fonts do not cover (CJK, emoji, ...) are left out; a
//!   warning is logged when a diagram contains any.
//! - Math labels (`$$...$$`) are not rendered.
//!
//! Rendering is CPU-bound and can take a while for large diagrams: call it
//! off the UI thread, ideally through a [`DiagramCache`].

mod cache;
mod fonts;
mod outline;
mod theme;

#[cfg(test)]
mod tests;

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use merman::svg::{
    DeterministicTextMeasurer, MeasurementProfileId, SvgPipeline,
    TextMeasurementPolicy, TextMeasurementProfile, TextMeasurementProfileIdentity,
};
use merman::{
    MermaidEngine, OperationControl, RenderError, RenderOutput, RenderRequest,
    Renderer, SourcePresentationConfig, SvgEnvironment, SvgRequest,
};

pub use cache::{CachedRender, DiagramCache};

/// Width, in multiples of the font size, at which flowchart labels wrap.
const LABEL_WRAP_EMS: f32 = 14.0;

/// An sRGB colour with alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red, 0-255.
    pub r: u8,
    /// Green, 0-255.
    pub g: u8,
    /// Blue, 0-255.
    pub b: u8,
    /// Alpha, 0 (transparent) to 255 (opaque).
    pub a: u8,
}

impl Color {
    /// An opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// A colour with alpha.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parses `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA` (the `#` is
    /// optional). Returns `None` for anything else.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim();
        let digits = hex.strip_prefix('#').unwrap_or(hex);
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let nibble = |index: usize| {
            u8::from_str_radix(digits.get(index..index + 1)?, 16)
                .ok()
                .map(|value| value * 17)
        };
        let byte = |index: usize| {
            u8::from_str_radix(digits.get(index..index + 2)?, 16).ok()
        };
        match digits.len() {
            3 => Some(Self::rgb(nibble(0)?, nibble(1)?, nibble(2)?)),
            4 => Some(Self::rgba(nibble(0)?, nibble(1)?, nibble(2)?, nibble(3)?)),
            6 => Some(Self::rgb(byte(0)?, byte(2)?, byte(4)?)),
            8 => Some(Self::rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }

    /// Formats the colour as `#RRGGBB`, or `#RRGGBBAA` when not opaque.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }
}

/// How to render a diagram: colours, font size and output limits.
///
/// Start from [`RenderOptions::light`] or [`RenderOptions::dark`] and
/// override the colours with those of the editor theme.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderOptions {
    /// Whether the diagram is shown on a dark surface. Selects the dark
    /// variant of derived colours (categorical palettes, notes, ...).
    pub dark: bool,
    /// Colour of the surface the diagram is shown on (the editor
    /// background). Colours that depend on contrast with the surface are
    /// derived from it. It is only painted when [`Self::paint_background`]
    /// is set.
    pub background: Color,
    /// Whether to fill the diagram with [`Self::background`]. Off by
    /// default: the diagram is transparent and the editor shows through.
    pub paint_background: bool,
    /// Colour of text.
    pub foreground: Color,
    /// Colour of connectors and outlines.
    pub line: Color,
    /// Fill of nodes, actors and other boxes.
    pub node_fill: Color,
    /// Accent colour for emphasis (highlighted nodes, activations, ...).
    pub accent: Color,
    /// Base font size in pixels.
    pub font_size: f32,
    /// Maximum output width in pixels. Larger diagrams are scaled down
    /// uniformly. A non-positive or non-finite value disables the cap.
    pub max_width: f32,
    /// Maximum output height in pixels, treated like [`Self::max_width`].
    pub max_height: f32,
    /// Time allowed for parsing and layout before the render is abandoned
    /// with [`MermaidError::Timeout`]. `None` disables the limit.
    pub time_limit: Option<Duration>,
}

impl RenderOptions {
    /// Default cap on either output dimension, chosen to stay well inside
    /// GPU texture limits.
    pub const DEFAULT_MAX_SIZE: f32 = 4096.0;
    /// Default base font size in pixels.
    pub const DEFAULT_FONT_SIZE: f32 = 14.0;
    /// Default time limit for one render.
    pub const DEFAULT_TIME_LIMIT: Duration = Duration::from_secs(10);

    /// Options for a light editor theme.
    pub fn light() -> Self {
        Self {
            dark: false,
            background: Color::rgb(0xFF, 0xFF, 0xFF),
            paint_background: false,
            foreground: Color::rgb(0x1F, 0x23, 0x28),
            line: Color::rgb(0x57, 0x60, 0x6A),
            node_fill: Color::rgb(0xF6, 0xF8, 0xFA),
            accent: Color::rgb(0x09, 0x69, 0xDA),
            font_size: Self::DEFAULT_FONT_SIZE,
            max_width: Self::DEFAULT_MAX_SIZE,
            max_height: Self::DEFAULT_MAX_SIZE,
            time_limit: Some(Self::DEFAULT_TIME_LIMIT),
        }
    }

    /// Options for a dark editor theme.
    pub fn dark() -> Self {
        Self {
            dark: true,
            background: Color::rgb(0x28, 0x2C, 0x34),
            paint_background: false,
            foreground: Color::rgb(0xAB, 0xB2, 0xBF),
            line: Color::rgb(0x7F, 0x84, 0x8E),
            node_fill: Color::rgb(0x2C, 0x31, 0x3A),
            accent: Color::rgb(0x61, 0xAF, 0xEF),
            font_size: Self::DEFAULT_FONT_SIZE,
            max_width: Self::DEFAULT_MAX_SIZE,
            max_height: Self::DEFAULT_MAX_SIZE,
            time_limit: Some(Self::DEFAULT_TIME_LIMIT),
        }
    }
}

impl Default for RenderOptions {
    /// The same as [`RenderOptions::light`].
    fn default() -> Self {
        Self::light()
    }
}

// Options are cache keys. The float fields are compared and hashed by bit
// pattern (via `to_bits`), which keeps `Eq` and `Hash` consistent.
impl Eq for RenderOptions {}

impl std::hash::Hash for RenderOptions {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.dark.hash(state);
        self.background.hash(state);
        self.paint_background.hash(state);
        self.foreground.hash(state);
        self.line.hash(state);
        self.node_fill.hash(state);
        self.accent.hash(state);
        self.font_size.to_bits().hash(state);
        self.max_width.to_bits().hash(state);
        self.max_height.to_bits().hash(state);
        self.time_limit.hash(state);
    }
}

/// A diagram rendered to SVG.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedDiagram {
    /// A complete SVG document without `<text>` elements: all text is
    /// outline paths.
    pub svg: String,
    /// Width of the diagram in pixels.
    pub width: f32,
    /// Height of the diagram in pixels.
    pub height: f32,
}

/// Why a diagram could not be rendered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MermaidError {
    /// The source is empty or only whitespace.
    #[error("the diagram source is empty")]
    Empty,
    /// The source does not start with a known diagram type.
    #[error("no Mermaid diagram type detected")]
    NoDiagram,
    /// The diagram has a syntax error.
    #[error("{message}")]
    Parse {
        /// Description of the problem, safe to show to the user.
        message: String,
        /// Byte range of the problem in the diagram source, when known.
        span: Option<Range<usize>>,
    },
    /// The diagram is too large or complex for the renderer's limits.
    #[error("the diagram exceeds a rendering limit: {0}")]
    LimitExceeded(String),
    /// Rendering took longer than [`RenderOptions::time_limit`].
    #[error("rendering the diagram timed out")]
    Timeout,
    /// The colours in [`RenderOptions`] could not be turned into a theme.
    #[error("invalid diagram theme: {0}")]
    Theme(String),
    /// The renderer failed for another reason.
    #[error("the diagram could not be rendered: {0}")]
    Render(String),
    /// The rendered SVG could not be post-processed into outlines.
    #[error("the rendered diagram could not be processed: {0}")]
    Svg(String),
    /// The renderer panicked; the panic was contained.
    #[error("the diagram renderer failed unexpectedly: {0}")]
    Panic(String),
}

/// Renders Mermaid `source` to an SVG whose text is converted to paths.
///
/// Never panics: invalid input yields a descriptive [`MermaidError`], and a
/// panic inside the renderer is caught, logged and returned as
/// [`MermaidError::Panic`].
pub fn render(
    source: &str,
    options: &RenderOptions,
) -> Result<RenderedDiagram, MermaidError> {
    if source.trim().is_empty() {
        return Err(MermaidError::Empty);
    }
    match catch_unwind(AssertUnwindSafe(|| render_unguarded(source, options))) {
        Ok(result) => {
            if let Err(error) = &result {
                // An invalid diagram is the normal state while typing; the
                // caller shows the error, so this is not worth a warning.
                tracing::debug!(%error, "mermaid diagram did not render");
            }
            result
        }
        Err(panic) => {
            let message = panic
                .downcast_ref::<&str>()
                .map(|message| message.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            tracing::error!(
                source_len = source.len(),
                "mermaid renderer panicked: {message}"
            );
            Err(MermaidError::Panic(message))
        }
    }
}

fn render_unguarded(
    source: &str,
    options: &RenderOptions,
) -> Result<RenderedDiagram, MermaidError> {
    let raw_svg = render_with_text(source, options)?;
    let uncovered = fonts::uncovered_characters(source);
    if !uncovered.is_empty() {
        let characters: String = uncovered.into_iter().collect();
        tracing::warn!(
            %characters,
            "diagram uses characters the embedded fonts cannot draw; they are left out"
        );
    }
    outline::outline(&raw_svg, options)
}

/// Lays the diagram out and returns the renderer's SVG, in which labels are
/// still `<text>` elements.
fn render_with_text(
    source: &str,
    options: &RenderOptions,
) -> Result<String, MermaidError> {
    if !(options.font_size.is_finite() && options.font_size > 0.0) {
        return Err(MermaidError::Theme(format!(
            "font size must be a positive number, got {}",
            options.font_size
        )));
    }
    let theme = theme::selection(options)?;

    // Measure labels with the embedded font, so the boxes the layout
    // reserves fit the outlines drawn later.
    let measurer =
        DeterministicTextMeasurer::default().with_width_callback(|text, style| {
            fonts::text_width(
                text,
                style.font_family.as_deref(),
                style.font_size.max(1.0),
            )
        });
    let identity = MeasurementProfileId::new("aigent.embedded-dejavu")
        .map_err(|error| MermaidError::Render(error.to_string()))
        .and_then(|id| {
            TextMeasurementProfileIdentity::new(id, "1:DejaVuSans")
                .map_err(|error| MermaidError::Render(error.to_string()))
        })?;
    let policy = TextMeasurementPolicy::uniform(TextMeasurementProfile::new(
        identity, measurer,
    ));

    let request = SvgRequest {
        environment: SvgEnvironment::deterministic()
            .with_text_measurement_policy(policy),
        // Turns HTML labels into SVG text and removes constructs that
        // resvg-based consumers cannot draw.
        pipeline: Some(SvgPipeline::resvg_safe()),
        ..SvgRequest::default()
    }
    .with_native_theme(theme);
    let control = match options.time_limit {
        Some(limit) => OperationControl::new().with_deadline(limit),
        None => OperationControl::new(),
    };

    // Host defaults in Mermaid's own configuration format; a diagram can
    // still override them with an `%%{init: ...}%%` directive.
    let site_config = SourcePresentationConfig::from_value(serde_json::json!({
        "flowchart": {
            // Width at which node labels wrap, kept proportional to the
            // font so larger text does not wrap after two words.
            "wrappingWidth": (options.font_size * LABEL_WRAP_EMS).round(),
        },
    }));
    let output = Renderer::new()
        .with_presentation_engine(MermaidEngine::new().with_site_config(site_config))
        .render(RenderRequest::svg(source, control, request))
        .map_err(convert_error)?;
    match output {
        RenderOutput::Svg(Some(svg)) => Ok(svg.svg().to_string()),
        _ => Err(MermaidError::NoDiagram),
    }
}

fn convert_error(error: RenderError) -> MermaidError {
    match error {
        RenderError::NoDiagram => MermaidError::NoDiagram,
        RenderError::Cancelled(_) => MermaidError::Timeout,
        RenderError::ResourceLimitExceeded(limit) => {
            MermaidError::LimitExceeded(limit.to_string())
        }
        RenderError::Theme(error) => MermaidError::Theme(error.to_string()),
        RenderError::Parse(diagnostic) => {
            let details = diagnostic.terminal_diagnostic_details();
            if diagnostic.is_resource_limit() {
                MermaidError::LimitExceeded(diagnostic.terminal_safe_message())
            } else if details.code == "merman.parse.no_diagram_detected" {
                MermaidError::NoDiagram
            } else {
                MermaidError::Parse {
                    message: diagnostic.terminal_safe_message(),
                    span: details.span.map(|span| span.start..span.end),
                }
            }
        }
        other => MermaidError::Render(other.to_string()),
    }
}

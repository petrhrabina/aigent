//! Translates [`RenderOptions`] into a theme for the Mermaid renderer.

use merman::theme::{Appearance, ThemeCompiler, ThemeSelection};

use crate::fonts::{MONO_FAMILY, SANS_FAMILY};
use crate::{Color, MermaidError, RenderOptions};

/// Builds the renderer theme for `options`.
///
/// The theme extends the renderer's neutral "studio" design (which supplies
/// the categorical palette for pies, charts and the like) and replaces its
/// base colours with the caller's, and its fonts with the embedded ones.
pub(crate) fn selection(
    options: &RenderOptions,
) -> Result<ThemeSelection, MermaidError> {
    let (appearance, appearance_key) = if options.dark {
        (Appearance::Dark, "dark")
    } else {
        (Appearance::Light, "light")
    };
    // The seed canvas drives derived colours (guides, label backings, ...)
    // and therefore must be the real surface colour even when it is not
    // painted; the canvas role decides what is actually drawn.
    let painted_canvas = if options.paint_background {
        options.background.to_hex()
    } else {
        "#00000000".to_string()
    };
    let container = options.node_fill.mix(options.foreground, 0.06);
    let muted = options.foreground.mix(options.node_fill, 0.3);
    let document = serde_json::json!({
        "schema_version": 2,
        "extends": "studio",
        "typography": {
            // The schema wants a fallback list; every entry resolves to an
            // embedded font when the text is outlined.
            "sans": [SANS_FAMILY, "sans-serif"],
            "mono": [MONO_FAMILY, "monospace"],
            "serif": [SANS_FAMILY, "serif"],
            "base_size_px": options.font_size,
            // Only regular weights are embedded; asking for heavier ones
            // would make the layout measure a font that is never drawn.
            "title_weight": 400,
            "label_weight": 400,
        },
        // Flat: drop shadows would need SVG filters, which are slow to
        // rasterise and add nothing in an editor preview.
        "form": { "elevation": "flat" },
        "appearances": {
            appearance_key: {
                "seed": {
                    "canvas": options.background.to_hex(),
                    "surface": options.node_fill.to_hex(),
                    "ink": options.foreground.to_hex(),
                    "accent": options.accent.to_hex(),
                },
                "roles": {
                    "canvas": painted_canvas,
                    "surface.container": container.to_hex(),
                    "stroke.border": options.line.to_hex(),
                    "stroke.connector": options.line.to_hex(),
                    "text.muted": muted.to_hex(),
                },
            },
        },
    });
    let theme = ThemeCompiler::new()
        .compile_json(document.to_string().as_bytes(), Some(appearance))
        .map_err(|error| MermaidError::Theme(error.to_string()))?;
    Ok(ThemeSelection::compiled(theme))
}

impl Color {
    /// Linear blend towards `other`: `amount` 0 gives `self`, 1 gives `other`.
    /// The result is opaque.
    pub(crate) fn mix(self, other: Color, amount: f32) -> Color {
        let amount = amount.clamp(0.0, 1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a blend of two bytes is between them"
        )]
        let channel = |from: u8, to: u8| {
            (f32::from(from) + (f32::from(to) - f32::from(from)) * amount).round()
                as u8
        };
        Color::rgb(
            channel(self.r, other.r),
            channel(self.g, other.g),
            channel(self.b, other.b),
        )
    }
}

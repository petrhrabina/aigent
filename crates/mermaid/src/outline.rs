//! Converts the text of a rendered SVG to outline paths and applies the
//! output size cap.

use usvg::{ImageHrefResolver, Options, Tree, WriteOptions};

use crate::fonts::{self, SANS_FAMILY};
use crate::{MermaidError, RenderOptions, RenderedDiagram};

/// Re-writes `raw_svg` so that it contains no `<text>` elements: every glyph
/// becomes a path, using the embedded fonts. The result is scaled down
/// uniformly if it exceeds the size cap in `options`.
pub(crate) fn outline(
    raw_svg: &str,
    options: &RenderOptions,
) -> Result<RenderedDiagram, MermaidError> {
    let mut usvg_options = Options {
        fontdb: fonts::database(),
        // Any family the database does not know resolves to the embedded
        // proportional font instead of dropping the text.
        font_family: SANS_FAMILY.to_string(),
        font_size: options.font_size.max(1.0),
        ..Options::default()
    };
    // Diagram sources are untrusted: never let an `<image href>` read a file
    // from disk. Embedded `data:` images still work.
    usvg_options.image_href_resolver = ImageHrefResolver {
        resolve_data: ImageHrefResolver::default_data_resolver(),
        resolve_string: Box::new(|href, _| {
            tracing::warn!(href, "ignoring external image referenced by a diagram");
            None
        }),
    };

    let raw_svg = strip_filter_references(raw_svg);
    let raw_svg = strip_default_declarations(&raw_svg);
    let tree = Tree::from_str(&raw_svg, &usvg_options).map_err(|error| {
        MermaidError::Svg(format!(
            "renderer produced SVG that does not parse: {error}"
        ))
    })?;
    let width = tree.size().width();
    let height = tree.size().height();
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return Err(MermaidError::Svg(format!(
            "renderer produced a diagram of invalid size {width}x{height}"
        )));
    }

    let write_options = WriteOptions {
        preserve_text: false,
        coordinates_precision: 3,
        ..WriteOptions::default()
    };
    let written = tree.to_string(&write_options);
    if written.contains("<text") || written.contains("<tspan") {
        return Err(MermaidError::Svg(
            "text could not be converted to outlines".to_string(),
        ));
    }

    let scale = scale_for_cap(width, height, options);
    if scale >= 1.0 {
        return Ok(RenderedDiagram {
            svg: written,
            width,
            height,
        });
    }
    let (scaled_width, scaled_height) = (width * scale, height * scale);
    let svg = resize_root(&written, width, height, scaled_width, scaled_height)?;
    Ok(RenderedDiagram {
        svg,
        width: scaled_width,
        height: scaled_height,
    })
}

/// Removes `filter="url(#...)"` attributes.
///
/// The renderer attaches faint drop shadows to some shapes. They are
/// decoration only, but every filtered element costs an off-screen
/// rasterisation pass in the consumer, so they are dropped. The pattern
/// contains an unescaped quote and therefore cannot occur inside label text
/// or attribute values, only as a real attribute.
fn strip_filter_references(svg: &str) -> std::borrow::Cow<'_, str> {
    const NEEDLE: &str = " filter=\"url(#";
    if !svg.contains(NEEDLE) {
        return std::borrow::Cow::Borrowed(svg);
    }
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(start) = rest.find(NEEDLE) {
        out.push_str(&rest[..start]);
        let after = &rest[start + NEEDLE.len()..];
        match after.find('"') {
            Some(end) => rest = &after[end + 1..],
            None => {
                // Unterminated attribute: keep the remainder untouched and
                // let the SVG parser report the malformed document.
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// Removes style declarations that only state the default of their property.
///
/// The SVG parser does not know these keywords and logs a warning for each,
/// dozens per diagram. As above, the unescaped quote keeps label text out.
pub(crate) fn strip_default_declarations(svg: &str) -> String {
    const NEEDLE: &str = " style=\"";
    const DEFAULTS: [&str; 3] = [
        "transform:none",
        "letter-spacing:normal",
        "word-spacing:normal",
    ];
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(start) = rest.find(NEEDLE) {
        let (before, value) = rest.split_at(start + NEEDLE.len());
        out.push_str(before);
        let end = value.find('"').unwrap_or(value.len());
        let kept: Vec<&str> = value[..end]
            .split(';')
            .filter(|declaration| !DEFAULTS.contains(&declaration.trim()))
            .collect();
        out.push_str(&kept.join(";"));
        rest = &value[end..];
    }
    out.push_str(rest);
    out
}

/// The uniform scale (at most 1) that makes the diagram fit the size cap.
fn scale_for_cap(width: f32, height: f32, options: &RenderOptions) -> f32 {
    let mut scale = 1.0_f32;
    for (size, cap) in [(width, options.max_width), (height, options.max_height)] {
        // A cap that is not a positive number means "no cap".
        if cap.is_finite() && cap > 0.0 && size > cap {
            scale = scale.min(cap / size);
        }
    }
    scale
}

/// Replaces the root element's size with `new_width` x `new_height` and adds
/// a `viewBox` covering the original coordinate system, which scales the
/// content without touching any path data.
fn resize_root(
    svg: &str,
    width: f32,
    height: f32,
    new_width: f32,
    new_height: f32,
) -> Result<String, MermaidError> {
    let malformed = || {
        MermaidError::Svg("outlined SVG has no root element to resize".to_string())
    };
    let start = svg.find("<svg").ok_or_else(malformed)?;
    let end = start + svg[start..].find('>').ok_or_else(malformed)?;
    let root = &svg[start..end];
    let xlink = if root.contains("xmlns:xlink") {
        " xmlns:xlink=\"http://www.w3.org/1999/xlink\""
    } else {
        ""
    };
    Ok(format!(
        "{}<svg width=\"{new_width}\" height=\"{new_height}\" viewBox=\"0 0 {width} {height}\" xmlns=\"http://www.w3.org/2000/svg\"{xlink}{}",
        &svg[..start],
        &svg[end..],
    ))
}

/// Parses an SVG with the same settings the crate uses, for tests.
#[cfg(test)]
pub(crate) fn parse_for_test(svg: &str) -> Result<Tree, usvg::Error> {
    let options = Options {
        // An empty database, as the UI toolkit uses: text would be invisible.
        fontdb: std::sync::Arc::new(usvg::fontdb::Database::new()),
        ..Options::default()
    };
    Tree::from_str(svg, &options)
}

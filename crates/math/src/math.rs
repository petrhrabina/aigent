//! TeX formulas as SVG.
//!
//! A formula is typeset by [RaTeX](https://github.com/erweixin/RaTeX), a port of `KaTeX` with its
//! fonts built in. The SVG has outlines in place of text, so it needs no fonts to be shown.

use std::panic::{AssertUnwindSafe, catch_unwind};

use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_svg::{SvgColorSyntax, SvgOptions, render_to_svg_with_color_syntax};
use ratex_types::{color::Color, math_style::MathStyle};

/// Space around the formula in ems, for the parts of letters that reach over their box.
const PADDING: f64 = 0.05;

/// A typeset formula. Its sizes are in pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    /// A complete SVG document of the size of the formula. The size is in whole pixels, as
    /// renderers draw a picture blurred, or a little beside its place, when it is not.
    pub svg: String,
    pub width: f32,
    /// How far the formula reaches above the baseline.
    pub height: f32,
    /// How far the formula reaches below the baseline.
    pub depth: f32,
}

/// Why a formula cannot be shown.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MathError {
    /// The source is not TeX that `KaTeX` knows.
    #[error("{0}")]
    Invalid(String),
    /// There is nothing to show.
    #[error("the formula is empty")]
    Empty,
}

/// How a formula is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    /// Whether it is on a line of its own, where fractions and sums are larger.
    pub display: bool,
    /// Pixels in an em.
    pub font_size: f32,
    /// Red, green, blue and alpha.
    pub color: [u8; 4],
}

/// Typesets the TeX `source`, given without its `$`.
///
/// # Errors
///
/// [`MathError::Invalid`] when the source is not known TeX, [`MathError::Empty`] when there is
/// nothing to show.
pub fn render(source: &str, setting: Setting) -> Result<Formula, MathError> {
    // The library is for input of any kind, but a panic in it must not end the application.
    catch_unwind(AssertUnwindSafe(|| typeset(source, setting))).unwrap_or_else(
        |_| {
            tracing::error!(source, "typesetting a formula panicked");
            Err(MathError::Invalid("the formula cannot be typeset".into()))
        },
    )
}

fn typeset(source: &str, setting: Setting) -> Result<Formula, MathError> {
    let invalid =
        |error: &dyn std::fmt::Display| MathError::Invalid(error.to_string());
    let nodes =
        ratex_parser::parser::parse(source).map_err(|error| invalid(&error))?;
    let style = if setting.display {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let [red, green, blue, alpha] =
        setting.color.map(|part| f32::from(part) / 255.0);
    let options = LayoutOptions::default()
        .with_style(style)
        .with_color(Color::new(red, green, blue, alpha));
    let root = layout(&nodes, &options);
    validate_layout(&root).map_err(|error| invalid(&error))?;
    let list = to_display_list(&root);
    if list.items.is_empty() {
        return Err(MathError::Empty);
    }
    let em = f64::from(setting.font_size);
    let pixels = |ems: f64| ems * em;
    let width = pixels(list.width + 2.0 * PADDING).ceil();
    let height = pixels(list.height + PADDING);
    let total = (height + pixels(list.depth + PADDING)).ceil();
    let is_size = |size: f64| size.is_finite() && size > 0.0;
    if !(is_size(width) && is_size(height) && is_size(total)) {
        return Err(MathError::Invalid("the formula has no size".into()));
    }
    let svg = render_to_svg_with_color_syntax(
        &list,
        &SvgOptions {
            font_size: em,
            padding: pixels(PADDING),
            // Of lines that are not filled: as thick as the bar of a fraction.
            stroke_width: pixels(0.04),
            embed_glyphs: true,
            font_dir: String::new(),
        },
        SvgColorSyntax::Rgb,
    );
    // The library gives the size in points and not rounded.
    let (_, content) = svg
        .split_once('>')
        .ok_or_else(|| MathError::Invalid("the formula has no picture".into()))?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a picture of a formula has no more than thousands of pixels"
    )]
    let pixels = |length: f64| length as f32;
    Ok(Formula {
        svg: format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{total}" viewBox="0 0 {width} {total}">{content}"#
        ),
        width: pixels(width),
        height: pixels(height),
        depth: pixels(total - height),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(source: &str, display: bool) -> Result<Formula, MathError> {
        render(
            source,
            Setting {
                display,
                font_size: 20.0,
                color: [255, 0, 0, 255],
            },
        )
    }

    #[test]
    fn a_formula_is_outlines_in_the_colour() {
        let formula = set(r"\int_0^1 x^2 \, dx = \frac{1}{3}", true).unwrap();
        assert!(formula.svg.starts_with("<svg"), "{}", formula.svg);
        assert!(formula.svg.contains("rgb(255,0,0)"), "{}", formula.svg);
        assert!(!formula.svg.contains("<text"), "{}", formula.svg);
        assert!(formula.width > 60.0 && formula.width < 200.0, "{formula:?}");
        assert!(formula.height > 20.0 && formula.depth > 10.0, "{formula:?}");
        let total = formula.height + formula.depth;
        assert_eq!((formula.width.fract(), total.fract()), (0.0, 0.0));
        assert!(
            formula.svg.contains(&format!(
                "width=\"{}\" height=\"{total}\"",
                formula.width
            )),
            "{}",
            formula.svg
        );
    }

    #[test]
    fn a_formula_in_a_line_is_lower_than_one_on_its_own() {
        let line = set(r"\sum_{i=1}^n \frac{1}{i}", false).unwrap();
        let own = set(r"\sum_{i=1}^n \frac{1}{i}", true).unwrap();
        assert!(line.height + line.depth < own.height + own.depth);
    }

    #[test]
    fn the_common_syntax_is_known() {
        for source in [
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{aligned} a &= b + c \\ &= d \end{aligned}",
            r"f(x) = \begin{cases} 1 & x > 0 \\ 0 & \text{jinak} \end{cases}",
            r"\sqrt[3]{x} \cdot \vec{v} \in \mathbb{R}^n \implies \lim_{n \to \infty} a_n",
            r"\left( \frac{a}{b} \right)^2 \color{blue} x",
        ] {
            set(source, true).unwrap_or_else(|error| panic!("{source}: {error}"));
        }
    }

    #[test]
    fn what_is_not_a_formula_is_an_error() {
        for source in [r"\frac{1}", r"\nosuchcommand", "{", r"\left("] {
            assert!(
                matches!(set(source, false), Err(MathError::Invalid(_))),
                "{source}"
            );
        }
        assert_eq!(set("  ", false), Err(MathError::Empty));
        let deep = "{".repeat(10_000) + "x" + &"}".repeat(10_000);
        assert!(set(&deep, false).is_err());
    }
}

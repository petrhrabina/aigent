//! The fonts embedded in the crate, used both to measure labels during
//! layout and to convert text to outlines afterwards.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use usvg::fontdb;

/// `DejaVu` Sans, the proportional font all diagram text is set in.
static SANS_BYTES: &[u8] =
    include_bytes!("../../../assets/fonts/DejaVu/DejaVuSans.ttf");
/// `DejaVu` Sans Mono, used for monospace text.
static MONO_BYTES: &[u8] =
    include_bytes!("../../../assets/fonts/DejaVu/DejaVuSansMono.ttf");

/// Family name of the embedded proportional font.
pub(crate) const SANS_FAMILY: &str = "DejaVu Sans";
/// Family name of the embedded monospace font.
pub(crate) const MONO_FAMILY: &str = "DejaVu Sans Mono";

/// Upper bound on memoised label widths; the memo is cleared when it fills.
const WIDTH_MEMO_LIMIT: usize = 8_192;

/// The font database used to resolve fonts when outlining text.
///
/// It holds only the embedded fonts, with every generic CSS family mapped to
/// one of them, so the result does not depend on the fonts of the machine.
pub(crate) fn database() -> Arc<fontdb::Database> {
    static DATABASE: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    DATABASE
        .get_or_init(|| {
            let mut database = fontdb::Database::new();
            database.load_font_source(fontdb::Source::Binary(Arc::new(SANS_BYTES)));
            database.load_font_source(fontdb::Source::Binary(Arc::new(MONO_BYTES)));
            database.set_sans_serif_family(SANS_FAMILY);
            database.set_serif_family(SANS_FAMILY);
            database.set_cursive_family(SANS_FAMILY);
            database.set_fantasy_family(SANS_FAMILY);
            database.set_monospace_family(MONO_FAMILY);
            if database.len() != 2 {
                tracing::error!(
                    faces = database.len(),
                    "embedded diagram fonts failed to load; diagram text will be missing"
                );
            }
            Arc::new(database)
        })
        .clone()
}

struct Faces {
    sans: Option<rustybuzz::Face<'static>>,
    mono: Option<rustybuzz::Face<'static>>,
}

fn faces() -> &'static Faces {
    static FACES: OnceLock<Faces> = OnceLock::new();
    FACES.get_or_init(|| {
        let load = |name: &str, bytes: &'static [u8]| {
            let face = rustybuzz::Face::from_slice(bytes, 0);
            if face.is_none() {
                tracing::error!(
                    "embedded font {name} could not be parsed; labels are measured approximately"
                );
            }
            face
        };
        Faces {
            sans: load(SANS_FAMILY, SANS_BYTES),
            mono: load(MONO_FAMILY, MONO_BYTES),
        }
    })
}

fn is_monospace(family: Option<&str>) -> bool {
    family.is_some_and(|family| {
        let family = family.to_ascii_lowercase();
        family.contains("mono") || family.contains("courier")
    })
}

/// Width in pixels of `text` set on one line at `font_size`.
///
/// The text is shaped with the same engine and font that later draw it, so
/// the boxes the layout reserves match the outlines that end up in the SVG.
pub(crate) fn text_width(text: &str, family: Option<&str>, font_size: f64) -> f64 {
    static MEMO: OnceLock<Mutex<HashMap<(bool, String), f64>>> = OnceLock::new();
    if text.is_empty() {
        return 0.0;
    }
    let mono = is_monospace(family);
    let memo = MEMO.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (mono, text.to_string());
    if let Some(advance_em) = memo.lock().get(&key) {
        return advance_em * font_size;
    }
    let faces = faces();
    let face = if mono { &faces.mono } else { &faces.sans };
    let advance_em = match face {
        Some(face) => shaped_advance_em(face, text),
        // Only reachable if the embedded font is corrupt (logged on load):
        // fall back to an average glyph width so layout still completes.
        None => average_advance_em(text),
    };
    let mut memo = memo.lock();
    if memo.len() >= WIDTH_MEMO_LIMIT {
        memo.clear();
    }
    memo.insert(key, advance_em);
    advance_em * font_size
}

/// The width of a text by an average glyph.
#[expect(
    clippy::cast_precision_loss,
    reason = "a label is much shorter than 2^52 characters"
)]
fn average_advance_em(text: &str) -> f64 {
    text.chars().count() as f64 * 0.6
}

fn shaped_advance_em(face: &rustybuzz::Face<'static>, text: &str) -> f64 {
    let units_per_em = f64::from(face.units_per_em());
    if units_per_em <= 0.0 {
        return average_advance_em(text);
    }
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    let glyphs = rustybuzz::shape(face, &[], buffer);
    let advance: f64 = glyphs
        .glyph_positions()
        .iter()
        .map(|position| f64::from(position.x_advance))
        .sum();
    advance / units_per_em
}

/// Characters of `text` that the embedded fonts cannot draw (for example CJK
/// or emoji). They would silently disappear from the diagram, so the caller
/// reports them.
pub(crate) fn uncovered_characters(text: &str) -> Vec<char> {
    let faces = faces();
    let mut missing = Vec::new();
    for character in text.chars() {
        if character.is_whitespace() || character.is_control() {
            continue;
        }
        let covered = [&faces.sans, &faces.mono]
            .into_iter()
            .flatten()
            .any(|face| face.glyph_index(character).is_some());
        if !covered && !missing.contains(&character) {
            missing.push(character);
            if missing.len() >= 16 {
                break;
            }
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_has_both_embedded_families() {
        let database = database();
        let families: Vec<String> = database
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect();
        assert!(families.iter().any(|family| family == SANS_FAMILY));
        assert!(families.iter().any(|family| family == MONO_FAMILY));
    }

    #[test]
    fn widths_scale_with_text_and_font_size() {
        let short = text_width("abc", None, 16.0);
        let long = text_width("abcabc", None, 16.0);
        assert!(short > 0.0);
        assert!((long - 2.0 * short).abs() < 0.5, "{short} {long}");
        assert!(
            (text_width("abc", None, 32.0) - 2.0 * short).abs() < 1e-6,
            "width is linear in the font size"
        );
        assert_eq!(text_width("", None, 16.0), 0.0);
        // Monospace: every glyph has the same advance.
        let narrow = text_width("iiii", Some("DejaVu Sans Mono, monospace"), 16.0);
        let wide = text_width("WWWW", Some("DejaVu Sans Mono, monospace"), 16.0);
        assert!((narrow - wide).abs() < 1e-6);
        assert!(text_width("iiii", None, 16.0) < text_width("WWWW", None, 16.0));
    }

    #[test]
    fn coverage_check_reports_missing_glyphs() {
        assert_eq!(
            uncovered_characters("Příliš žluťoučký kůň → αβγ"),
            [] as [char; 0]
        );
        assert_eq!(uncovered_characters("ok 日本"), vec!['日', '本']);
    }
}

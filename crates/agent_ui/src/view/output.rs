//! What a command printed, with the colours it asked for.

use std::ops::Range;

use floem::{
    IntoView,
    peniko::Color,
    text::{Attrs, AttrsList, FamilyOwned},
    views::{Decorators, RichText},
};

use super::parts::{low_scroll, wrap};
use crate::theme::{AgentTheme, ThemeFn};

/// How high an output is before it scrolls.
const HEIGHT: f64 = 240.0;

/// How many of the last lines are shown.
const LINES: usize = 500;

/// How long the shown part of a line is.
const LINE_CHARS: usize = 2000;

/// The colours of a terminal the panel tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ink {
    Red,
    Green,
    Yellow,
    Blue,
    Dim,
}

impl Ink {
    fn color(self, theme: &AgentTheme) -> Color {
        match self {
            Self::Red => theme.error,
            Self::Green => theme.success,
            Self::Yellow => theme.warning,
            Self::Blue => theme.accent,
            Self::Dim => theme.dim_text,
        }
    }

    /// The colour after the parameters of a `CSI … m`, when it was `now`.
    fn after(now: Option<Self>, parameters: &str) -> Option<Self> {
        let mut ink = now;
        let mut codes = parameters
            .split(';')
            .map(|code| code.parse::<u32>().unwrap_or(0));
        while let Some(code) = codes.next() {
            ink = match code {
                0 | 39 => None,
                2 | 90 => Some(Self::Dim),
                31 | 91 => Some(Self::Red),
                32 | 92 => Some(Self::Green),
                33 | 93 => Some(Self::Yellow),
                34..=36 | 94..=96 => Some(Self::Blue),
                // One of 256 colours or an RGB one, whose numbers are not codes.
                38 | 48 => {
                    let more = if codes.next() == Some(5) { 1 } else { 3 };
                    codes.by_ref().take(more).for_each(drop);
                    if code == 38 { None } else { ink }
                }
                _ => ink,
            };
        }
        ink
    }
}

/// `text` as a terminal would leave it, without its control sequences, and the colours of its
/// parts.
fn read_ansi(text: &str) -> (String, Vec<(Range<usize>, Ink)>) {
    let mut plain = String::with_capacity(text.len());
    let mut inks: Vec<(Range<usize>, Ink)> = Vec::new();
    let mut ink = None;
    let mut start = 0;
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\u{1b}' if rest.next_if_eq(&'[').is_some() => {
                let mut parameters = String::new();
                let mut end = None;
                for c in rest.by_ref() {
                    if ('@'..='~').contains(&c) {
                        end = Some(c);
                        break;
                    }
                    parameters.push(c);
                }
                if end == Some('m') {
                    let next = Ink::after(ink, &parameters);
                    if let Some(ink) = ink.filter(|_| start < plain.len()) {
                        inks.push((start..plain.len(), ink));
                    }
                    start = plain.len();
                    ink = next;
                }
            }
            // An operating system command, such as a link or a title.
            '\u{1b}' if rest.next_if_eq(&']').is_some() => {
                while let Some(c) = rest.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        rest.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            '\u{1b}' => {
                rest.next();
            }
            '\r' if rest.peek() == Some(&'\n') => {}
            '\n' | '\t' => plain.push(c),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    if let Some(ink) = ink.filter(|_| start < plain.len()) {
        inks.push((start..plain.len(), ink));
    }
    (plain, inks)
}

/// The last lines of `text`, none too long, and how many lines are not there.
fn last_lines(text: &str) -> (String, usize) {
    let lines: Vec<&str> = text.trim_end().split('\n').collect();
    let hidden = lines.len().saturating_sub(LINES);
    let shown = lines[hidden..].iter().map(|line| {
        match line.char_indices().nth(LINE_CHARS) {
            Some((end, _)) => format!("{}…", &line[..end]),
            None => line.to_string(),
        }
    });
    (shown.collect::<Vec<_>>().join("\n"), hidden)
}

/// The look of code.
pub(crate) fn code_attrs<'a>(
    theme: &AgentTheme,
    family: &'a [FamilyOwned],
) -> Attrs<'a> {
    let attrs = Attrs::new()
        .color(theme.text)
        .font_size(theme.small_font_size);
    if family.is_empty() {
        attrs
    } else {
        attrs.family(family)
    }
}

/// The fonts of code.
pub(crate) fn code_family(theme: &AgentTheme) -> Vec<FamilyOwned> {
    let family = theme.mono_font_family.as_deref().unwrap_or_default();
    FamilyOwned::parse_list(family).collect()
}

/// The box of an output.
pub(crate) fn output_view(text: &str, theme: &ThemeFn) -> impl IntoView + use<> {
    let (text, hidden) = last_lines(text);
    let (mut text, mut inks) = read_ansi(&text);
    if hidden > 0 {
        let note = format!("… {hidden} earlier lines\n");
        for (range, _) in &mut inks {
            *range = range.start + note.len()..range.end + note.len();
        }
        inks.push((0..note.len(), Ink::Dim));
        text.insert_str(0, &note);
    }
    let text_theme = theme.clone();
    let text = RichText::new(move || {
        let theme = text_theme();
        let family = code_family(&theme);
        let attrs = code_attrs(&theme, &family);
        let mut spans = AttrsList::new(attrs.clone());
        for (range, ink) in &inks {
            spans.add_span(range.clone(), attrs.clone().color(ink.color(&theme)));
        }
        (text.clone(), spans)
    })
    .style(|s| s.min_width(0.0).max_width_full());
    let theme = theme.clone();
    let text = wrap(text).style(|s| s.width_full().min_width(0.0).padding(6.0));
    low_scroll(text.into_any(), HEIGHT)
        .accessible_label("Output")
        .style(move |s| s.border_radius(4.0).background(theme().code_background))
}

#[cfg(test)]
mod tests {
    use super::{Ink, LINES, last_lines, read_ansi};

    #[test]
    fn colours_are_read_and_other_sequences_left_out() {
        let (text, inks) =
            read_ansi("a\u{1b}[31mbé\u{1b}[0mc\u{1b}[2K\r\nd\u{1b}[1;32me");
        assert_eq!(text, "abéc\nde");
        assert_eq!(inks, [(1..4, Ink::Red), (7..8, Ink::Green)]);
        let (text, inks) = read_ansi("\u{1b}]0;title\u{7}x\u{1b}[38;5;31my\u{1b}[");
        assert_eq!((text.as_str(), inks.len()), ("xy", 0));
        let (text, _) =
            read_ansi("\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\");
        assert_eq!(text, "link");
    }

    #[test]
    fn a_long_output_is_cut_to_its_end() {
        let (text, hidden) = last_lines(&"line\n".repeat(LINES + 3));
        assert_eq!((text.lines().count(), hidden), (LINES, 3));
        let (text, _) = last_lines(&"é".repeat(5000));
        assert_eq!(text.chars().count(), 2001);
    }
}

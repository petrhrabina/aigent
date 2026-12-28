//! What an edit has changed, line by line, inside of its tool call.

use std::{ops::Range, path::Path, rc::Rc};

use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    peniko::Color,
    reactive::{Memo, SignalWith},
    text::AttrsList,
    views::{Decorators, Label, RichText, Stack},
};

use super::{
    context::Cx,
    output::{code_attrs, code_family},
    parts::{dim_label, wrap},
};
use crate::{
    changes::{Counts, Hunk, LineKind, runs},
    theme::ThemeFn,
};

/// How many lines of an edit are shown. The diff editor has the rest.
const LINES: usize = 200;

/// Longer text is not coloured.
const COLOURED: usize = 50_000;

/// `+3 −1`, each in its colour.
pub(crate) fn counts_view(counts: Counts, theme: &ThemeFn) -> AnyView {
    let label = |text: String, is_added: bool| {
        let theme = theme.clone();
        Label::new(text).style(move |s| {
            let theme = theme();
            let color = if is_added { theme.success } else { theme.error };
            s.color(color).font_size(theme.small_font_size)
        })
    };
    let Counts { added, removed } = counts;
    Stack::horizontal()
        .children((
            label(format!("+{added}"), true),
            label(format!("−{removed}"), false),
        ))
        .style(|s| s.flex_row().flex_shrink(0.0).gap(4.0))
        .into_any()
}

/// The part of `text` with these lines, and where it is.
fn lines_at(starts: &[usize], text: &str, lines: &Range<usize>) -> Range<usize> {
    let end = starts.get(lines.end).copied().unwrap_or(text.len());
    let start = starts[lines.start];
    let end = if text[start..end].ends_with('\n') {
        end - 1
    } else {
        end
    };
    start..end
}

fn line_starts(text: &str) -> Vec<usize> {
    let after = text.match_indices('\n').map(|(at, _)| at + 1);
    std::iter::once(0).chain(after).collect()
}

/// The changed lines of `hunks` of the file at `path`, up to [`LINES`].
pub(crate) fn diff_view(
    path: &Path,
    hunks: &[Hunk],
    cx: &Cx,
) -> impl IntoView + use<> {
    let mut views: Vec<AnyView> = Vec::new();
    let mut left = LINES;
    let mut hidden = 0;
    for (at, hunk) in hunks.iter().enumerate() {
        let runs = runs(hunk.old.as_deref().unwrap_or_default(), &hunk.new);
        if left == 0 {
            hidden += runs.iter().map(|run| run.lines.len()).sum::<usize>();
            continue;
        }
        if at > 0 || hunk.line.is_some_and(|line| line > 1) {
            let place = match hunk.line {
                Some(line) => format!("⋯ line {line}"),
                None => "⋯".to_string(),
            };
            views.push(dim_label(place, &cx.theme).into_any());
        }
        let old = Side::new(path, hunk.old.as_deref().unwrap_or_default(), cx);
        let new = Side::new(path, &hunk.new, cx);
        for run in runs {
            let len = run.lines.len().min(left);
            hidden += run.lines.len() - len;
            left -= len;
            if len > 0 {
                let side = if run.kind == LineKind::Removed {
                    &old
                } else {
                    &new
                };
                let lines = run.lines.start..run.lines.start + len;
                views.push(run_view(side, run.kind, &lines, cx).into_any());
            }
        }
    }
    if hidden > 0 {
        let more = format!("… {hidden} more lines");
        views.push(dim_label(more, &cx.theme).into_any());
    }
    let theme = cx.theme.clone();
    Stack::vertical()
        .children(views)
        .accessible_role(Role::Group)
        .accessible_label("Diff")
        .style(move |s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .padding_vert(4.0)
                .border_radius(4.0)
                .background(theme().code_background)
        })
}

/// The old or the new text of a hunk.
struct Side {
    text: Rc<str>,
    starts: Vec<usize>,
    colours: Memo<Vec<(Range<usize>, Color)>>,
}

impl Side {
    fn new(path: &Path, text: &str, cx: &Cx) -> Self {
        let text: Rc<str> = text.replace("\r\n", "\n").into();
        let highlight = cx.highlight.clone();
        let (path, code) = (path.to_path_buf(), text.clone());
        Self {
            starts: line_starts(&text),
            text,
            colours: Memo::new(move |_| {
                if code.len() > COLOURED {
                    return Vec::new();
                }
                highlight(&path, &code)
            }),
        }
    }
}

fn run_view(
    side: &Side,
    kind: LineKind,
    lines: &Range<usize>,
    cx: &Cx,
) -> impl IntoView + use<> {
    let whole = side.text.clone();
    let colours = side.colours;
    let at = lines_at(&side.starts, &whole, lines);
    let theme = cx.theme.clone();
    let text = RichText::new(move || {
        let theme = theme();
        let family = code_family(&theme);
        let attrs = code_attrs(&theme, &family);
        let shown = signed(&whole[at.clone()], kind);
        let mut spans = AttrsList::new(attrs.clone());
        colours.with(|colours| {
            // Where the text is in what is shown, where each line has its sign.
            let place = |of: usize| {
                let before = &whole.as_bytes()[at.start..of];
                let breaks = before.iter().filter(|byte| **byte == b'\n').count();
                of - at.start + 2 * (1 + breaks)
            };
            for (range, color) in colours {
                let from = range.start.max(at.start);
                let to = range.end.min(at.end);
                if from < to {
                    let attrs = attrs.clone().color(*color);
                    spans.add_span(place(from)..place(to), attrs);
                }
            }
        });
        (shown, spans)
    })
    .style(|s| s.min_width(0.0).max_width_full());
    let theme = cx.theme.clone();
    wrap(text).style(move |s| {
        let theme = theme();
        let color = match kind {
            LineKind::Same => None,
            LineKind::Removed => Some(theme.error),
            LineKind::Added => Some(theme.success),
        };
        s.width_full()
            .min_width(0.0)
            .padding_horiz(6.0)
            .apply_opt(color, |s, color| s.background(color.multiply_alpha(0.16)))
    })
}

/// `text` with the sign of `kind` and a space before each line.
fn signed(text: &str, kind: LineKind) -> String {
    let sign = match kind {
        LineKind::Same => "  ",
        LineKind::Removed => "- ",
        LineKind::Added => "+ ",
    };
    let lines = text.split('\n').map(|line| [sign, line].concat());
    lines.collect::<Vec<_>>().join("\n")
}

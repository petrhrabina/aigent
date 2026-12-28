//! Text views in the styles Markdown has.

use std::{ops::Range, rc::Rc};

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    peniko::Color,
    reactive::{RwSignal, SignalGet, SignalWith},
    style::Style,
    taffy::Overflow,
    text::{Alignment, Attrs, AttrsList, FontStyle, FontWeight, LineHeightValue},
    views::{Decorators, Empty, Stack},
};
use markdown::AlertKind;

use crate::{
    ctx::{Ctx, Resolved, Tone},
    drawing::{BLANK, Drawing},
    inline::{InlineText, LinkAction},
    text::{Formula, LinkRects, MdText, Strike, TextRole, TextSpec, Wrap},
    theme::MarkdownTheme,
};

/// Line height of code blocks as a multiple of the font size.
const CODE_LINE_HEIGHT: f32 = 1.45;

/// Opacity of the background of `<mark>`.
const HIGHLIGHT_ALPHA: f32 = 0.3;

/// The role a piece of text plays, which decides its base style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    Body(Tone),
    Heading(u8),
    TableCell(Tone),
    TableHeader,
    /// Placeholder of an image that is not available.
    Placeholder,
    /// List bullets and numbers.
    Marker,
    AlertTitle(AlertKind),
    ErrorTitle,
    Error,
    /// A code block: monospace, one line per source line.
    Code,
    /// Code that wraps (the source of a failed diagram).
    CodeWrapped,
    /// A metadata block: dim code.
    DimCode,
    /// Small dim text (the language of a code block).
    Caption,
    /// The title of a chart.
    ChartTitle,
    /// A note next to a file in a tree.
    Note,
    /// The name of a file above its code.
    FileName,
}

struct Base {
    size: f32,
    color: Color,
    bold: bool,
    italic: bool,
    mono: bool,
    wrap: Wrap,
    line_height: f32,
}

fn base(theme: &MarkdownTheme, kind: TextKind) -> Base {
    let body = Base {
        size: theme.font_size,
        color: theme.text,
        bold: false,
        italic: false,
        mono: false,
        wrap: Wrap::Anywhere,
        line_height: theme.line_height,
    };
    let code = Base {
        size: theme.code_font_size(theme.font_size),
        color: theme.code_text,
        mono: true,
        wrap: Wrap::None,
        line_height: CODE_LINE_HEIGHT,
        ..body
    };
    match kind {
        TextKind::Body(Tone::Body) => body,
        TextKind::Body(Tone::Quote) => Base {
            color: theme.blockquote_text,
            ..body
        },
        TextKind::Heading(level) => Base {
            size: theme.heading_font_size(level),
            color: theme.heading,
            bold: true,
            line_height: 1.25,
            ..body
        },
        TextKind::TableCell(tone) => Base {
            color: match tone {
                Tone::Body => theme.text,
                Tone::Quote => theme.blockquote_text,
            },
            wrap: Wrap::Words,
            ..body
        },
        TextKind::TableHeader => Base {
            bold: true,
            wrap: Wrap::Words,
            ..body
        },
        TextKind::Placeholder => Base {
            color: theme.dim_text,
            italic: true,
            ..body
        },
        TextKind::Marker => Base {
            color: theme.dim_text,
            wrap: Wrap::None,
            ..body
        },
        TextKind::AlertTitle(kind) => Base {
            color: theme.alerts.color(kind),
            bold: true,
            ..body
        },
        TextKind::ErrorTitle => Base {
            color: theme.error,
            bold: true,
            ..body
        },
        TextKind::Error => Base {
            color: theme.error,
            ..body
        },
        TextKind::Code => code,
        TextKind::CodeWrapped => Base {
            wrap: Wrap::Anywhere,
            ..code
        },
        TextKind::DimCode => Base {
            color: theme.dim_text,
            ..code
        },
        TextKind::Caption => Base {
            size: theme.font_size * 0.8,
            color: theme.dim_text,
            wrap: Wrap::None,
            ..body
        },
        TextKind::ChartTitle => Base { bold: true, ..body },
        TextKind::Note => Base {
            color: theme.dim_text,
            wrap: Wrap::Words,
            ..body
        },
        TextKind::FileName => Base {
            size: theme.code_font_size(theme.font_size) * 0.95,
            ..code
        },
    }
}

/// Builds what the text view shows for `inline` under `theme`.
///
/// `highlight` are colours for byte ranges of the text (syntax highlighting),
/// which has no formulas then; ranges that do not fit the text are ignored.
pub(crate) fn build_spec(
    theme: &Resolved,
    inline: &InlineText,
    kind: TextKind,
    align: Option<Alignment>,
    highlight: &[(Range<usize>, Color)],
) -> TextSpec {
    let colors = &theme.theme;
    let base = base(colors, kind);
    let families = |mono: bool| if mono { &theme.mono } else { &theme.prose };
    let attrs_for =
        |mono: bool, size: f32, color: Color, bold: bool, italic: bool| {
            let mut attrs = Attrs::new()
                .color(color)
                .font_size(size)
                .line_height(LineHeightValue::Normal(base.line_height));
            let family = families(mono);
            if !family.is_empty() {
                attrs = attrs.family(family);
            }
            if bold {
                attrs = attrs.weight(FontWeight::BOLD);
            }
            if italic {
                attrs = attrs.font_style(FontStyle::Italic);
            }
            attrs
        };

    let mut attrs = AttrsList::new(attrs_for(
        base.mono,
        base.size,
        base.color,
        base.bold,
        base.italic,
    ));
    let mut backgrounds: Vec<(Range<usize>, Color)> = Vec::new();
    let mut strikes = Vec::new();
    // The text with blanks in place of its formulas.
    let mut text = String::with_capacity(inline.text.len());
    let mut formulas: Vec<Formula> = Vec::new();
    let mut links = vec![None::<Range<usize>>; inline.links.len()];
    for run in &inline.runs {
        let style = run.style;
        let source = &inline.text[run.range.clone()];
        let start = text.len();
        let monospace = style.code || style.math;
        let mut size = base.size;
        let mut color = base.color;
        if monospace && !base.mono {
            size = colors.code_font_size(size);
        }
        if style.code || style.math {
            color = colors.code_text;
        }
        if style.link.is_some() {
            color = colors.link;
        }
        if style.footnote || style.small {
            size *= 0.75;
        }
        let mut blanks = None;
        if style.math {
            // As large as the text around it, and in its colour.
            let size = if style.small {
                base.size * 0.75
            } else {
                base.size
            };
            let color = if style.link.is_some() {
                color
            } else {
                base.color
            };
            blanks =
                Drawing::new(source, style.display, size, color).map(|drawing| {
                    let family = families(false);
                    let line = base.size * base.line_height;
                    let (count, size, line) = drawing.blanks(family, size, line);
                    let mut attrs = Attrs::new().font_size(size).line_height(line);
                    if !family.is_empty() {
                        attrs = attrs.family(family);
                    }
                    text.extend(std::iter::repeat_n(BLANK, count));
                    formulas.push(Formula {
                        range: start..text.len(),
                        source: source.to_string(),
                        drawing,
                    });
                    attrs
                });
        }
        if blanks.is_none() {
            text.push_str(source);
        }
        let range = start..text.len();
        if let Some(link) = style.link.and_then(|link| links.get_mut(link)) {
            let start = link.as_ref().map_or(range.start, |link| link.start);
            *link = Some(start..range.end);
        }
        let run_attrs = blanks.unwrap_or_else(|| {
            attrs_for(
                base.mono || monospace,
                size,
                color,
                base.bold || style.bold,
                base.italic || style.italic,
            )
        });
        attrs.add_span(range.clone(), run_attrs);
        if style.code {
            backgrounds.push((range.clone(), colors.inline_code_background));
        }
        if style.highlight {
            let color = colors.alerts.warning.multiply_alpha(HIGHLIGHT_ALPHA);
            match backgrounds.last_mut() {
                // Text and a formula next to each other are one highlight.
                Some((last, last_color))
                    if last.end == range.start && *last_color == color =>
                {
                    last.end = range.end;
                }
                _ => backgrounds.push((range.clone(), color)),
            }
        }
        for (wanted, height) in [
            (style.strikethrough, Strike::THROUGH),
            (style.underline, Strike::UNDER),
        ] {
            if wanted {
                strikes.push(Strike {
                    range: range.clone(),
                    color,
                    width: f64::from((size / 14.0).max(1.0)),
                    height,
                });
            }
        }
    }
    for (range, color) in highlight {
        let valid = range.start < range.end
            && text.is_char_boundary(range.start)
            && text.is_char_boundary(range.end)
            && range.end <= text.len();
        if !valid {
            tracing::debug!(?range, "ignoring a highlight range outside the code");
            continue;
        }
        attrs.add_span(
            range.clone(),
            attrs_for(base.mono, base.size, *color, base.bold, base.italic),
        );
    }

    TextSpec {
        text,
        formulas,
        attrs,
        backgrounds,
        lines: Vec::new(),
        strikes,
        links: links.into_iter().map(Option::unwrap_or_default).collect(),
        selection: colors.selection,
        wrap: base.wrap,
        align,
    }
}

/// A text view for `inline` in the base style of `kind`.
pub(crate) fn plain_text_view(
    ctx: &Ctx,
    inline: InlineText,
    kind: TextKind,
) -> AnyView {
    text_view(ctx, inline, kind, None, true)
}

/// A text view for `inline`. With `fill` it takes the width of its parent,
/// which wrapped paragraphs need; without it is as wide as its text.
pub(crate) fn text_view(
    ctx: &Ctx,
    inline: InlineText,
    kind: TextKind,
    align: Option<Alignment>,
    fill: bool,
) -> AnyView {
    let inline = Rc::new(inline);
    let theme = ctx.theme;
    let role = match kind {
        TextKind::Heading(level) => TextRole::Heading(level),
        TextKind::Code | TextKind::CodeWrapped | TextKind::DimCode => TextRole::Code,
        _ => TextRole::Text,
    };
    let callbacks = ctx.callbacks.clone();
    let text = MdText::new({
        let inline = inline.clone();
        move || build_spec(&theme.get(), &inline, kind, align, &[])
    })
    .role(role)
    .on_copy(Rc::new(move |text| callbacks.copy(text)));

    if inline.links.is_empty() {
        return text
            .style(move |s| s.min_width(0.0).apply_if(fill, |s| s.width_full()))
            .into_any();
    }

    let rects: RwSignal<LinkRects> = RwSignal::new(Vec::new());
    let text = {
        let ctx = ctx.clone();
        let inline = inline.clone();
        text.link_rects(rects)
            .on_link(Rc::new(move |index, apart| {
                if let Some(link) = inline.links.get(index) {
                    ctx.activate(&link.action, apart);
                }
            }))
            .style(move |s| s.min_width(0.0).apply_if(fill, |s| s.width_full()))
            .into_any()
    };

    // One node per link over the first line of the link, so that links are
    // in the accessibility tree with their text and position. Pointer input
    // goes through them to the text, which hit-tests every line of a link.
    let mut children = vec![text];
    for (index, link) in inline.links.iter().enumerate() {
        let name = inline.link_text(index).to_string();
        let url = match &link.action {
            LinkAction::Link(link) => Some(link.destination.clone()),
            LinkAction::Footnote(_) => None,
        };
        let action = link.action.clone();
        let ctx = ctx.clone();
        children.push(
            Empty::new()
                .style(move |s| {
                    let rect =
                        rects.with(|rects| rects.get(index).copied().flatten());
                    let s = s.absolute().pointer_events_none();
                    match rect {
                        Some(rect) => s
                            .inset_left(rect.x0)
                            .inset_top(rect.y0)
                            .width(rect.width())
                            .height(rect.height()),
                        None => {
                            s.inset_left(0.0).inset_top(0.0).width(0.0).height(0.0)
                        }
                    }
                })
                .semantics(move |node| {
                    node.set_role(accesskit::Role::Link);
                    node.set_label(name.clone());
                    if let Some(url) = &url {
                        node.set_url(url.clone());
                    }
                    node.add_action(accesskit::Action::Click);
                })
                .on_click(move |_| ctx.activate(&action, false))
                .debug_name("MarkdownLink")
                .into_any(),
        );
    }
    Stack::new()
        .children(children)
        .style(move |s| s.min_width(0.0).apply_if(fill, |s| s.width_full()))
        .into_any()
}

/// A box around one child, to style.
pub(crate) fn boxed(child: impl IntoView + 'static) -> Stack {
    Stack::new().children(child)
}

/// The style of a picture that is scaled down when the view is narrower.
///
/// Without the clip the layout counts the natural size of a scaled down picture as overflow, and
/// the document scrolls further than what it shows.
pub(crate) fn shown_scaled(s: Style) -> Style {
    s.max_width_full()
        .overflow_x(Overflow::Clip)
        .overflow_y(Overflow::Clip)
}

pub(crate) fn text_alignment(alignment: markdown::Alignment) -> Option<Alignment> {
    match alignment {
        markdown::Alignment::Left => Some(Alignment::Start),
        markdown::Alignment::Center => Some(Alignment::Center),
        markdown::Alignment::Right => Some(Alignment::End),
        markdown::Alignment::None => None,
    }
}

/// A small dim caption that is not selectable text.
pub(crate) fn plain_text_label(ctx: &Ctx, text: String) -> AnyView {
    text_view(ctx, InlineText::plain(text), TextKind::Caption, None, false)
}

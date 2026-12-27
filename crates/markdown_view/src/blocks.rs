//! Turning blocks of a Markdown document into floem views.

use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    event::listener,
    peniko::Color,
    reactive::{Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{CursorStyle, Style},
    taffy::{AlignItems, Overflow, prelude::auto},
    text::{
        Alignment, Attrs, AttrsList, FamilyOwned, FontStyle, FontWeight,
        LineHeightValue,
    },
    unit::UnitExt,
    views::{Decorators, Empty, Img, Label, Scroll, Stack, Svg},
};
use markdown::{
    AlertKind, Aligned, Block, BlockKind, BlockQuote, Details, FootnoteDefinition,
    Heading, Inline, Length, LinkTarget, List, Table, classify_link,
};
use mermaid::{DiagramCache, RenderOptions};

use crate::{
    callbacks::{ImageSource, MarkdownCallbacks},
    diagram::{diagram_view, shared_cache},
    inline::{InlineImage, InlineText, LinkAction, Segment, flatten, flatten_text},
    key::{FootnoteNumbers, block_keys},
    layout::{
        ImageFormat, ListMarker, list_markers, sniff_image_format, table_grid,
    },
    scroll::MarkdownScroll,
    text::{LinkRects, MdText, Strike, TextRole, TextSpec, Wrap},
    theme::MarkdownTheme,
};

/// Line height of code blocks as a multiple of the font size.
const CODE_LINE_HEIGHT: f32 = 1.45;

/// Width at which the text of a table cell wraps.
const TABLE_CELL_MAX_WIDTH: f32 = 480.0;

/// Opacity of the background of `<mark>`.
const HIGHLIGHT_ALPHA: f32 = 0.3;

/// A theme with its font family lists parsed.
#[derive(Debug, PartialEq)]
pub(crate) struct Resolved {
    pub theme: MarkdownTheme,
    pub prose: Vec<FamilyOwned>,
    pub mono: Vec<FamilyOwned>,
}

impl Resolved {
    pub(crate) fn new(theme: MarkdownTheme) -> Self {
        let prose = FamilyOwned::parse_list(&theme.prose_font_family).collect();
        let mono = FamilyOwned::parse_list(&theme.monospace_font_family).collect();
        Self { theme, prose, mono }
    }
}

/// What every view of one Markdown view shares.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub theme: Memo<Rc<Resolved>>,
    pub callbacks: Rc<MarkdownCallbacks>,
    pub scroll: MarkdownScroll,
    pub mermaid_options: Memo<RenderOptions>,
    pub cache: Arc<DiagramCache>,
    /// Which `<details>` the user folded or unfolded, by their summary: an
    /// edit of the content builds the view anew.
    unfolded: Rc<RefCell<HashMap<u64, bool>>>,
}

impl Ctx {
    pub(crate) fn new(
        theme: impl Fn() -> MarkdownTheme + 'static,
        callbacks: MarkdownCallbacks,
        scroll: MarkdownScroll,
    ) -> Self {
        let theme = Memo::new(move |_| Rc::new(Resolved::new(theme())));
        // A memo of its own: diagrams are only rendered again when a colour
        // they use changes, not on every change of the theme.
        let mermaid_options =
            Memo::new(move |_| theme.get().theme.mermaid_options());
        let cache = callbacks.diagram_cache.clone().unwrap_or_else(shared_cache);
        Self {
            theme,
            callbacks: Rc::new(callbacks),
            scroll,
            mermaid_options,
            cache,
            unfolded: Rc::default(),
        }
    }

    /// Does what a click on a link does.
    pub(crate) fn activate(&self, action: &LinkAction) {
        match action {
            LinkAction::Link(link) => {
                let target = classify_link(&link.destination);
                if let LinkTarget::Anchor { fragment } = &target
                    && !self.scroll.scroll_to_anchor(fragment)
                {
                    tracing::debug!(
                        fragment,
                        "link to an anchor that does not exist"
                    );
                }
                match &self.callbacks.on_link {
                    Some(on_link) => on_link(target, link),
                    None => tracing::debug!(
                        destination = link.destination,
                        "link clicked but no link handler is set"
                    ),
                }
            }
            LinkAction::Footnote(label) => {
                if !self.scroll.scroll_to_footnote(label) {
                    tracing::debug!(label, "footnote definition is not shown");
                }
            }
        }
    }
}

/// Whether text is shown in the colour of body text or of a block quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Body,
    Quote,
}

/// Where in the document a block is rendered.
#[derive(Clone)]
pub(crate) struct Env {
    pub footnotes: Rc<FootnoteNumbers>,
    /// Number of lists around the block.
    pub list_depth: usize,
    pub tone: Tone,
    /// Whether the block is the first of a nested column, where a heading
    /// gets no extra space above it. The top-level column handles its first
    /// heading itself, because its blocks move while their views are kept.
    pub at_top: bool,
    /// The alignment given by an HTML element around the block.
    pub align: Option<Alignment>,
}

impl Env {
    pub(crate) fn new(footnotes: Rc<FootnoteNumbers>) -> Self {
        Self {
            footnotes,
            list_depth: 0,
            tone: Tone::Body,
            at_top: false,
            align: None,
        }
    }
}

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
    }
}

/// Builds what the text view shows for `inline` under `theme`.
///
/// `highlight` are colours for byte ranges of the text (syntax highlighting);
/// ranges that do not fit the text are ignored.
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
    let mut backgrounds = Vec::new();
    let mut strikes = Vec::new();
    for run in &inline.runs {
        let style = run.style;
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
        attrs.add_span(
            run.range.clone(),
            attrs_for(
                base.mono || monospace,
                size,
                color,
                base.bold || style.bold,
                base.italic || style.italic,
            ),
        );
        if style.code {
            backgrounds.push((run.range.clone(), colors.inline_code_background));
        }
        if style.highlight {
            let color = colors.alerts.warning.multiply_alpha(HIGHLIGHT_ALPHA);
            backgrounds.push((run.range.clone(), color));
        }
        for (wanted, height) in [
            (style.strikethrough, Strike::THROUGH),
            (style.underline, Strike::UNDER),
        ] {
            if wanted {
                strikes.push(Strike {
                    range: run.range.clone(),
                    color,
                    width: f64::from((size / 14.0).max(1.0)),
                    height,
                });
            }
        }
    }
    for (range, color) in highlight {
        let valid = range.start < range.end
            && inline.text.is_char_boundary(range.start)
            && inline.text.is_char_boundary(range.end)
            && range.end <= inline.text.len();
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
        text: inline.text.clone(),
        attrs,
        backgrounds,
        strikes,
        links: inline.links.iter().map(|link| link.range.clone()).collect(),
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
fn text_view(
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
            .on_link(Rc::new(move |index| {
                if let Some(link) = inline.links.get(index) {
                    ctx.activate(&link.action);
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
                .on_click(move |_| ctx.activate(&action))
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
fn boxed(child: impl IntoView + 'static) -> Stack {
    Stack::new().children(child)
}

/// Space between the blocks of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spacing {
    /// Paragraph spacing.
    Loose,
    /// The blocks of a tight list item.
    Tight,
}

fn gap(theme: &MarkdownTheme, spacing: Spacing) -> f32 {
    match spacing {
        Spacing::Loose => theme.block_spacing,
        Spacing::Tight => (theme.block_spacing * 0.3).round(),
    }
}

/// The blocks one below the other.
pub(crate) fn blocks_column(
    ctx: &Ctx,
    env: &Env,
    blocks: &[Block],
    spacing: Spacing,
) -> Stack {
    let theme = ctx.theme;
    let children: Vec<AnyView> = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let env = Env {
                at_top: index == 0,
                ..env.clone()
            };
            block_view(ctx, &env, block)
        })
        .collect();
    Stack::vertical().children(children).style(move |s| {
        s.flex_col()
            .width_full()
            .min_width(0.0)
            .gap(gap(&theme.get().theme, spacing))
    })
}

/// The view of one block.
pub(crate) fn block_view(ctx: &Ctx, env: &Env, block: &Block) -> AnyView {
    // Recursion depth is bounded by the parser's nesting cap.
    match &block.kind {
        BlockKind::Heading(heading) => heading_view(ctx, env, heading),
        BlockKind::Paragraph(inlines) => {
            inlines_view(ctx, env, inlines, TextKind::Body(env.tone))
        }
        BlockKind::List(list) => list_view(ctx, env, list),
        BlockKind::ListItem(item) => {
            blocks_column(ctx, env, &item.blocks, Spacing::Loose).into_any()
        }
        BlockKind::Table(table) => table_view(ctx, env, table),
        BlockKind::BlockQuote(quote) => quote_view(ctx, env, quote),
        BlockKind::CodeBlock(code) => {
            code_view(ctx, code.language.as_deref(), &code.text, CodeVariant::Code)
        }
        BlockKind::Mermaid(diagram) => diagram_view(ctx, &diagram.source),
        BlockKind::ThematicBreak => rule_view(ctx),
        BlockKind::Aligned(aligned) => aligned_view(ctx, env, aligned),
        BlockKind::Details(details) => details_view(ctx, env, details),
        BlockKind::Summary(blocks) => {
            blocks_column(ctx, env, blocks, Spacing::Loose).into_any()
        }
        BlockKind::FootnoteDefinition(definition) => {
            footnote_view(ctx, env, definition)
        }
        BlockKind::Math(source) => {
            code_view(ctx, None, source.trim(), CodeVariant::Math)
        }
        BlockKind::Metadata(metadata) => {
            code_view(ctx, None, &metadata.text, CodeVariant::Metadata)
        }
    }
}

/// The extra space above a heading of the given level, in pixels.
pub(crate) fn heading_margin(theme: &MarkdownTheme, level: u8) -> f32 {
    (theme.heading_font_size(level) * 0.4).round()
}

fn heading_view(ctx: &Ctx, env: &Env, heading: &Heading) -> AnyView {
    let theme = ctx.theme;
    let level = heading.level;
    let underlined = level <= 2;
    let at_top = env.at_top;
    let content = inlines_view(ctx, env, &heading.content, TextKind::Heading(level));
    boxed(content)
        .style(move |s| {
            let theme = theme.get();
            let theme = &theme.theme;
            let size = theme.heading_font_size(level);
            s.width_full()
                .min_width(0.0)
                .apply_if(!at_top, |s| s.margin_top(heading_margin(theme, level)))
                .apply_if(underlined, |s| {
                    s.padding_bottom((size * 0.25).round())
                        .border_bottom(1.0)
                        .border_color(theme.rule)
                })
        })
        .debug_name("MarkdownHeading")
        .into_any()
}

/// Inline content: one text view, or text views and image rows below each
/// other when the content has images.
fn inlines_view(
    ctx: &Ctx,
    env: &Env,
    inlines: &[Inline],
    kind: TextKind,
) -> AnyView {
    let align = env.align;
    let mut segments = flatten(inlines, &env.footnotes);
    if segments.len() == 1
        && let Some(Segment::Text(_)) = segments.first()
        && let Some(Segment::Text(text)) = segments.pop()
    {
        return text_view(ctx, text, kind, align, true);
    }
    if segments.is_empty() {
        return text_view(ctx, InlineText::default(), kind, align, true);
    }
    let children: Vec<AnyView> = segments
        .into_iter()
        .map(|segment| match segment {
            Segment::Text(text) => text_view(ctx, text, kind, align, true),
            Segment::Images(images) => {
                let images: Vec<AnyView> = images
                    .into_iter()
                    .map(|image| image_view(ctx, image))
                    .collect();
                Stack::horizontal()
                    .children(images)
                    .style(move |s| {
                        justified(s.flex_row(), align)
                            .flex_wrap(floem::taffy::FlexWrap::Wrap)
                            .items_center()
                            .gap(6.0)
                            .width_full()
                            .min_width(0.0)
                    })
                    .into_any()
            }
        })
        .collect();
    Stack::vertical()
        .children(children)
        .style(|s| s.flex_col().width_full().min_width(0.0).gap(6.0))
        .into_any()
}

/// Places the children of a row as text with the given alignment is.
fn justified(s: Style, align: Option<Alignment>) -> Style {
    match align {
        Some(Alignment::Center) => s.justify_center(),
        Some(Alignment::End) => s.justify_end(),
        _ => s,
    }
}

fn text_alignment(alignment: markdown::Alignment) -> Option<Alignment> {
    match alignment {
        markdown::Alignment::Left => Some(Alignment::Start),
        markdown::Alignment::Center => Some(Alignment::Center),
        markdown::Alignment::Right => Some(Alignment::End),
        markdown::Alignment::None => None,
    }
}

fn aligned_view(ctx: &Ctx, env: &Env, aligned: &Aligned) -> AnyView {
    let env = Env {
        align: text_alignment(aligned.alignment),
        ..env.clone()
    };
    blocks_column(ctx, &env, &aligned.blocks, Spacing::Loose)
        .debug_name("MarkdownAligned")
        .into_any()
}

/// The triangle in front of a summary, folded and unfolded.
const FOLDED_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M5 2.5v11l7.5-5.5z"/></svg>"#;
const UNFOLDED_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.5 5h11l-5.5 7.5z"/></svg>"#;

fn details_view(ctx: &Ctx, env: &Env, details: &Details) -> AnyView {
    let theme = ctx.theme;
    let (summary, content) = details.parts();
    let id = {
        let mut hasher = DefaultHasher::new();
        details.open.hash(&mut hasher);
        block_keys(summary, &env.footnotes).hash(&mut hasher);
        hasher.finish()
    };
    let unfolded = ctx.unfolded.clone();
    let open =
        RwSignal::new(unfolded.borrow().get(&id).copied().unwrap_or(details.open));

    let marker = Svg::new(
        move || if open.get() { UNFOLDED_SVG } else { FOLDED_SVG },
    )
    .style(move |s| {
        let theme = theme.get();
        let theme = &theme.theme;
        let size = (theme.font_size * 0.75).round();
        let line = theme.font_size * theme.line_height;
        s.size(size, size)
            .flex_shrink(0.0)
            .margin_top(((line - size) / 2.0).max(0.0))
            .color(theme.dim_text)
    });
    let summary_env = Env {
        at_top: true,
        ..env.clone()
    };
    let summary = if summary.is_empty() {
        // What browsers show for one without a summary.
        plain_text_view(ctx, InlineText::plain("Details"), TextKind::Body(env.tone))
    } else {
        blocks_column(ctx, &summary_env, summary, Spacing::Loose).into_any()
    };
    // A click anywhere on the summary folds, so its text takes no pointer
    // input of its own.
    let summary = boxed(summary).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .pointer_events_none()
    });
    let header = Stack::horizontal()
        .children((marker, summary))
        .style(|s| {
            s.flex_row()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .cursor(CursorStyle::Pointer)
        })
        .on_click(move |_| {
            let next = !open.get_untracked();
            open.set(next);
            unfolded.borrow_mut().insert(id, next);
        })
        .semantics(move |node| {
            node.set_role(accesskit::Role::DisclosureTriangle);
            node.set_expanded(open.get());
        })
        .debug_name("MarkdownSummary");
    let content = blocks_column(ctx, env, content, Spacing::Loose)
        .style(move |s| s.apply_if(!open.get(), |s| s.hide()))
        .debug_name("MarkdownDetailsContent");
    Stack::vertical()
        .children((header, content))
        .style(move |s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .gap(gap(&theme.get().theme, Spacing::Tight))
        })
        .accessible_role(accesskit::Role::Details)
        .debug_name("MarkdownDetails")
        .into_any()
}

/// Image data ready to be shown.
#[derive(Clone)]
enum LoadedImage {
    Svg(String),
    Raster {
        bytes: Vec<u8>,
        width: u32,
        height: u32,
    },
}

/// Reads and checks the data of an image. Failures are logged and yield
/// `None`, which shows the alt text.
fn load_image(destination: &str, source: ImageSource) -> Option<LoadedImage> {
    let bytes = match source {
        ImageSource::Bytes(bytes) => bytes,
        ImageSource::Path(path) => match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(path = %path.display(), "cannot read image: {error}");
                return None;
            }
        },
    };
    match sniff_image_format(&bytes) {
        ImageFormat::Svg => match String::from_utf8(bytes) {
            Ok(svg) => Some(LoadedImage::Svg(svg)),
            Err(error) => {
                tracing::warn!(destination, "SVG image is not UTF-8: {error}");
                None
            }
        },
        ImageFormat::Raster => {
            let dimensions = image::io::Reader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .map_err(image::ImageError::IoError)
                .and_then(|reader| reader.into_dimensions());
            match dimensions {
                Ok((width, height)) if width > 0 && height > 0 => {
                    Some(LoadedImage::Raster {
                        bytes,
                        width,
                        height,
                    })
                }
                Ok(_) => {
                    tracing::warn!(destination, "image is empty");
                    None
                }
                Err(error) => {
                    tracing::warn!(destination, "cannot decode image: {error}");
                    None
                }
            }
        }
    }
}

/// The ratio of the sides given with an image when both are in pixels.
fn given_ratio(width: Option<Length>, height: Option<Length>) -> Option<f32> {
    match (width, height) {
        (Some(Length::Pixels(width)), Some(Length::Pixels(height))) => {
            Some(width / height)
        }
        _ => None,
    }
}

/// The size given with an image. A percentage of the width is that of the box
/// around the image; the height of a document has no end to take one from.
fn sized(s: Style, width: Option<Length>, height: Option<Length>) -> Style {
    let s = match width {
        Some(Length::Pixels(width)) => s.width(width),
        Some(Length::Percent(_)) => s.width_full(),
        None => s,
    };
    match height {
        Some(Length::Pixels(height)) => s.height(height),
        Some(Length::Percent(_)) | None => s,
    }
}

fn image_view(ctx: &Ctx, image: InlineImage) -> AnyView {
    let loader = ctx.callbacks.load_image.clone();
    let destination = image.image.destination.clone();
    let alt = image.image.alt.clone();
    let label = if alt.trim().is_empty() {
        destination.clone()
    } else {
        alt.clone()
    };
    let link = image.link.clone();
    let has_link = link.is_some();
    let (given_width, given_height) = (image.image.width, image.image.height);
    let inner = {
        let ctx = ctx.clone();
        Stack::new()
            .children_from(
                move || {
                    let source =
                        loader.as_ref().and_then(|load| load(&destination))?;
                    load_image(&destination, source)
                },
                move |loaded| {
                    let label = label.clone();
                    let name = label.clone();
                    let semantics = move |node: &mut accesskit::Node| {
                        node.set_role(accesskit::Role::Image);
                        node.set_label(name.clone());
                    };
                    match loaded {
                        Some(LoadedImage::Raster {
                            bytes,
                            width,
                            height,
                        }) => {
                            let (width, height) = (width as f32, height as f32);
                            let ratio = width / height;
                            Img::new(bytes)
                                .style(move |s| {
                                    let s = match (given_width, given_height) {
                                        (None, None) => s.width(width),
                                        // A width leaves the height to the
                                        // ratio, so a picture scaled down in
                                        // a narrow view is not distorted.
                                        (None, Some(Length::Pixels(height))) => {
                                            s.width(height * ratio)
                                        }
                                        _ => sized(s, given_width, None),
                                    };
                                    let ratio =
                                        given_ratio(given_width, given_height)
                                            .unwrap_or(ratio);
                                    shown_scaled(s).aspect_ratio(ratio)
                                })
                                .semantics(semantics)
                                .into_any()
                        }
                        Some(LoadedImage::Svg(svg)) => Svg::new(svg)
                            .style(move |s| {
                                shown_scaled(sized(s, given_width, given_height))
                            })
                            .semantics(semantics)
                            .into_any(),
                        None => {
                            let theme = ctx.theme;
                            boxed(text_view(
                                &ctx,
                                InlineText::plain(label.clone()),
                                TextKind::Placeholder,
                                None,
                                false,
                            ))
                            .style(move |s| {
                                let theme = theme.get();
                                s.padding_horiz(6.0)
                                    .padding_vert(2.0)
                                    .border(1.0)
                                    .border_color(theme.theme.rule)
                                    .border_radius(4.0)
                                    .max_width_full()
                            })
                            .semantics(semantics)
                            .into_any()
                        }
                    }
                },
            )
            .style(move |s| {
                // A percentage is one of the row the image is in.
                let s = match given_width {
                    Some(Length::Percent(percent)) => s.width(percent.pct()),
                    _ => s,
                };
                s.max_width_full().min_width(0.0)
            })
            .debug_name("MarkdownImage")
    };
    match link {
        Some(link) => {
            let ctx = ctx.clone();
            inner
                .style(move |s| {
                    s.apply_if(has_link, |s| s.cursor(CursorStyle::Pointer))
                })
                .on_click(move |_| ctx.activate(&LinkAction::Link(link.clone())))
                .into_any()
        }
        None => inner.into_any(),
    }
}

fn list_view(ctx: &Ctx, env: &Env, list: &List) -> AnyView {
    let theme = ctx.theme;
    let spacing = if list.tight {
        Spacing::Tight
    } else {
        Spacing::Loose
    };
    let child_env = Env {
        list_depth: env.list_depth + 1,
        ..env.clone()
    };
    let rows: Vec<AnyView> = list
        .items
        .iter()
        .zip(list_markers(list, env.list_depth))
        .map(|(item, marker)| {
            let content = blocks_column(ctx, &child_env, item.children(), spacing)
                .style(|s| s.flex_grow(1.0).flex_basis(0.0));
            Stack::horizontal()
                .children((marker_view(ctx, marker), content))
                .style(|s| s.flex_row().items_start().width_full().min_width(0.0))
                .accessible_role(accesskit::Role::ListItem)
                .into_any()
        })
        .collect();
    Stack::vertical()
        .children(rows)
        .style(move |s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .gap(gap(&theme.get().theme, spacing))
        })
        .accessible_role(accesskit::Role::List)
        .debug_name("MarkdownList")
        .into_any()
}

/// The check mark of a checked task item.
const CHECK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.2 8.4l3.1 3.1L12.8 5" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;

fn marker_view(ctx: &Ctx, marker: ListMarker) -> AnyView {
    let theme = ctx.theme;
    let inner = match marker {
        ListMarker::Task(checked) => {
            let mark = if checked {
                Svg::new(CHECK_SVG)
                    .style(move |s| {
                        s.size_full().color(theme.get().theme.background)
                    })
                    .into_any()
            } else {
                Empty::new().into_any()
            };
            boxed(mark)
                .style(move |s| {
                    let theme = theme.get();
                    let theme = &theme.theme;
                    let size = (theme.font_size * 0.95).round();
                    let line = theme.font_size * theme.line_height;
                    let s = s
                        .size(size, size)
                        .margin_top(((line - size) / 2.0).max(0.0))
                        .border(1.5)
                        .border_radius(3.0);
                    if checked {
                        s.border_color(theme.link).background(theme.link)
                    } else {
                        s.border_color(theme.dim_text)
                    }
                })
                .semantics(move |node| {
                    node.set_role(accesskit::Role::CheckBox);
                    node.set_toggled(if checked {
                        accesskit::Toggled::True
                    } else {
                        accesskit::Toggled::False
                    });
                })
                .debug_name("MarkdownTaskMarker")
                .into_any()
        }
        ListMarker::Bullet { .. } | ListMarker::Number(_) => text_view(
            ctx,
            InlineText::plain(marker.text()),
            TextKind::Marker,
            None,
            false,
        ),
    };
    boxed(inner)
        .style(move |s| {
            let theme = theme.get();
            s.min_width(theme.theme.list_indent)
                .flex_shrink(0.0)
                .padding_right(8.0)
                .justify_end()
        })
        .into_any()
}

fn table_view(ctx: &Ctx, env: &Env, table: &Table) -> AnyView {
    let theme = ctx.theme;
    let grid = table_grid(table);
    let columns = grid.columns();
    let mut cells: Vec<AnyView> =
        Vec::with_capacity(columns * (grid.rows.len() + 1));
    let rows = std::iter::once((&grid.header, true))
        .chain(grid.rows.iter().map(|row| (row, false)));
    for (row, header) in rows {
        for (column, cell) in row.iter().enumerate() {
            let align = cell
                .map(|cell| cell.alignment)
                .filter(|alignment| *alignment != markdown::Alignment::None)
                .or_else(|| grid.alignments.get(column).copied())
                .and_then(text_alignment);
            let kind = if header {
                TextKind::TableHeader
            } else {
                TextKind::TableCell(env.tone)
            };
            let content = match cell {
                Some(cell) if !cell.blocks.is_empty() => {
                    let env = Env {
                        align,
                        ..env.clone()
                    };
                    blocks_column(ctx, &env, &cell.blocks, Spacing::Loose).into_any()
                }
                Some(cell) => text_view(
                    ctx,
                    flatten_text(&cell.content, &env.footnotes),
                    kind,
                    align,
                    true,
                ),
                None => Empty::new().into_any(),
            };
            cells.push(
                boxed(content)
                    .style(move |s| {
                        let theme = theme.get();
                        let theme = &theme.theme;
                        s.padding_horiz(theme.box_padding)
                            .padding_vert((theme.box_padding * 0.5).round())
                            .max_width(TABLE_CELL_MAX_WIDTH)
                            .border_right(1.0)
                            .border_bottom(1.0)
                            .border_color(theme.table_border)
                            .apply_if(header, |s| {
                                s.background(theme.table_header_background)
                            })
                    })
                    .accessible_role(if header {
                        accesskit::Role::ColumnHeader
                    } else {
                        accesskit::Role::Cell
                    })
                    .debug_name("MarkdownTableCell")
                    .into_any(),
            );
        }
    }
    let grid_view = Stack::new()
        .children(cells)
        .style(move |s| {
            let theme = theme.get();
            s.grid()
                .grid_template_columns(
                    (0..columns).map(|_| auto()).collect::<Vec<_>>(),
                )
                .border_left(1.0)
                .border_top(1.0)
                .border_color(theme.theme.table_border)
        })
        .accessible_role(accesskit::Role::Table)
        .debug_name("MarkdownTable");
    let align = env.align;
    // Wider than the view: the table scrolls horizontally on its own.
    Scroll::new(grid_view)
        .scroll_style(|s| s.propagate_pointer_wheel(true))
        .style(move |s| {
            let s = s.max_width_full().min_width(0.0);
            match align {
                Some(Alignment::Center) => s.align_self(AlignItems::CENTER),
                Some(Alignment::End) => s.align_self(AlignItems::FLEX_END),
                _ => s,
            }
        })
        .debug_name("MarkdownTableScroll")
        .into_any()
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

fn quote_view(ctx: &Ctx, env: &Env, quote: &BlockQuote) -> AnyView {
    let theme = ctx.theme;
    let alert = quote.alert;
    let child_env = Env {
        tone: if alert.is_some() {
            Tone::Body
        } else {
            Tone::Quote
        },
        ..env.clone()
    };
    let content = blocks_column(ctx, &child_env, &quote.blocks, Spacing::Loose);
    let inner = match alert {
        Some(kind) => Stack::vertical()
            .children((
                plain_text_view(
                    ctx,
                    InlineText::plain(kind.title()),
                    TextKind::AlertTitle(kind),
                ),
                content,
            ))
            .style(|s| s.flex_col().width_full().min_width(0.0).gap(6.0)),
        None => content,
    };
    inner
        .style(move |s| {
            let theme = theme.get();
            let theme = &theme.theme;
            let bar = match alert {
                Some(kind) => theme.alerts.color(kind),
                None => theme.blockquote_bar,
            };
            s.border_left(4.0)
                .border_color(bar)
                .padding_left(theme.box_padding)
                .padding_vert(2.0)
        })
        .accessible_role(if alert.is_some() {
            accesskit::Role::Note
        } else {
            accesskit::Role::Blockquote
        })
        .debug_name(if alert.is_some() {
            "MarkdownAlert"
        } else {
            "MarkdownBlockQuote"
        })
        .into_any()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodeVariant {
    /// A code block with its language label and copy button.
    Code,
    /// Display math, shown as its source.
    Math,
    /// Front matter, shown dim.
    Metadata,
}

fn code_view(
    ctx: &Ctx,
    language: Option<&str>,
    text: &str,
    variant: CodeVariant,
) -> AnyView {
    let theme = ctx.theme;
    // The final line ending of a block is not a line of its own.
    let code = text.strip_suffix('\n').unwrap_or(text);
    let code = code.strip_suffix('\r').unwrap_or(code).to_string();
    let inline = Rc::new(InlineText::plain(code.clone()));
    let kind = match variant {
        CodeVariant::Code | CodeVariant::Math => TextKind::Code,
        CodeVariant::Metadata => TextKind::DimCode,
    };
    let highlighter = match variant {
        CodeVariant::Code => ctx.callbacks.highlight_code.clone(),
        CodeVariant::Math | CodeVariant::Metadata => None,
    };
    let language_tag = language.map(str::to_string);
    let callbacks = ctx.callbacks.clone();
    let body = MdText::new({
        let inline = inline.clone();
        let language_tag = language_tag.clone();
        move || {
            let highlight = match (&highlighter, &language_tag) {
                (Some(highlight), Some(language)) => {
                    highlight(language, &inline.text).unwrap_or_default()
                }
                _ => Vec::new(),
            };
            build_spec(&theme.get(), &inline, kind, None, &highlight)
        }
    })
    .role(TextRole::Code)
    .on_copy(Rc::new(move |text| callbacks.copy(text)));
    let body = Scroll::new(body)
        .scroll_style(|s| s.propagate_pointer_wheel(true))
        .style(|s| s.width_full().min_width(0.0))
        .debug_name("MarkdownCodeScroll");

    let outer_style = move |s: floem::style::Style| {
        let theme = theme.get();
        let theme = &theme.theme;
        s.flex_col()
            .width_full()
            .min_width(0.0)
            .padding(theme.box_padding)
            .gap(4.0)
            .border_radius(6.0)
            .background(theme.code_block_background)
    };
    if variant != CodeVariant::Code {
        return Stack::vertical()
            .children((body,))
            .style(outer_style)
            .debug_name(match variant {
                CodeVariant::Math => "MarkdownMath",
                _ => "MarkdownMetadata",
            })
            .into_any();
    }

    let header = Stack::horizontal()
        .children((
            plain_text_label(ctx, language_tag.unwrap_or_default()),
            Empty::new().style(|s| s.flex_grow(1.0)),
            copy_button(ctx, code),
        ))
        .style(|s| s.flex_row().items_center().width_full());
    Stack::vertical()
        .children((header, body))
        .style(outer_style)
        .debug_name("MarkdownCodeBlock")
        .into_any()
}

/// A small dim caption that is not selectable text.
fn plain_text_label(ctx: &Ctx, text: String) -> AnyView {
    text_view(ctx, InlineText::plain(text), TextKind::Caption, None, false)
}

/// The button that copies a code block.
fn copy_button(ctx: &Ctx, code: String) -> AnyView {
    let theme = ctx.theme;
    let callbacks = ctx.callbacks.clone();
    let copied = RwSignal::new(false);
    Label::new(move || {
        if copied.get() {
            "Copied".to_string()
        } else {
            "Copy".to_string()
        }
    })
    .style(move |s| {
        let theme = theme.get();
        let theme = &theme.theme;
        let hover = theme.inline_code_background;
        s.font_size(theme.font_size * 0.8)
            .color(theme.dim_text)
            .padding_horiz(6.0)
            .padding_vert(1.0)
            .border_radius(4.0)
            .selectable(false)
            .cursor(CursorStyle::Pointer)
            .hover(move |s| s.background(hover))
    })
    .on_click(move |_| {
        callbacks.copy(code.clone());
        copied.set(true);
    })
    .on_event_cont(listener::PointerLeave, move |_, _| {
        if copied.get_untracked() {
            copied.set(false);
        }
    })
    .semantics(|node| {
        node.set_role(accesskit::Role::Button);
        node.set_label("Copy code");
    })
    .debug_name("MarkdownCopyButton")
    .into_any()
}

fn rule_view(ctx: &Ctx) -> AnyView {
    let theme = ctx.theme;
    Empty::new()
        .style(move |s| {
            s.width_full()
                .height(2.0)
                .background(theme.get().theme.rule)
        })
        .accessible_role(accesskit::Role::Splitter)
        .debug_name("MarkdownRule")
        .into_any()
}

fn footnote_view(ctx: &Ctx, env: &Env, definition: &FootnoteDefinition) -> AnyView {
    let marker = match env.footnotes.number(&definition.label) {
        Some(number) => format!("{number}."),
        None => format!("[^{}]", definition.label),
    };
    let content = blocks_column(ctx, env, &definition.blocks, Spacing::Loose)
        .style(|s| s.flex_grow(1.0).flex_basis(0.0));
    let theme = ctx.theme;
    let marker = boxed(text_view(
        ctx,
        InlineText::plain(marker),
        TextKind::Marker,
        None,
        false,
    ))
    .style(move |s| {
        s.min_width(theme.get().theme.list_indent)
            .flex_shrink(0.0)
            .padding_right(8.0)
            .justify_end()
    });
    Stack::horizontal()
        .children((marker, content))
        .style(|s| s.flex_row().items_start().width_full().min_width(0.0))
        .accessible_role(accesskit::Role::DocFootnote)
        .debug_name("MarkdownFootnote")
        .into_any()
}

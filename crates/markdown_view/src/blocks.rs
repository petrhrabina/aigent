//! Turning blocks of a Markdown document into floem views.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    rc::Rc,
};

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    event::listener,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    style::{CursorStyle, Style},
    text::Alignment,
    unit::UnitExt,
    views::{Decorators, Empty, Img, Label, Stack, Svg},
};
use markdown::{
    Aligned, Block, BlockKind, BlockQuote, Details, FootnoteDefinition, Heading,
    Inline, Length, List, Metadata, Table, plain_text,
};

use crate::{
    action::action_view,
    callbacks::ImageSource,
    chart::chart_view,
    code::{Does, code_view, header_button_style, source_view},
    ctx::{Ctx, Env, Tone},
    diagram::diagram_view,
    formula::formula_view,
    front_matter::front_matter_table,
    inline::{InlineImage, InlineText, LinkAction, Segment, flatten},
    key::block_keys,
    layout::{ImageFormat, ListMarker, list_markers, sniff_image_format},
    styled::{
        TextKind, boxed, plain_text_view, shown_scaled, text_alignment, text_view,
    },
    table::table_view,
    theme::MarkdownTheme,
    tree::tree_view,
};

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
        BlockKind::Table(table) => block_table_view(ctx, env, table),
        BlockKind::BlockQuote(quote) => quote_view(ctx, env, quote),
        BlockKind::CodeBlock(code) => code_view(ctx, code),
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
        BlockKind::Math(source) => formula_view(ctx, source),
        BlockKind::Metadata(metadata) => metadata_view(ctx, env, metadata),
        BlockKind::Tree(tree) => tree_view(ctx, env, tree),
        BlockKind::Chart(chart) => chart_view(ctx, chart),
        BlockKind::Action(action) => action_view(ctx, action),
        BlockKind::Unknown(name) => unknown_view(ctx, name),
    }
}

fn block_table_view(ctx: &Ctx, env: &Env, table: &Table) -> AnyView {
    table_view(ctx, env, table, |env, blocks| {
        blocks_column(ctx, env, blocks, Spacing::Loose).into_any()
    })
}

/// A note in place of a block that is not known.
fn unknown_view(ctx: &Ctx, name: &str) -> AnyView {
    let theme = ctx.theme;
    boxed(plain_text_view(
        ctx,
        InlineText::plain(format!(
            "The block \u{201C}{name}\u{201D} cannot be shown here."
        )),
        TextKind::Placeholder,
    ))
    .style(move |s| {
        let theme = theme.get();
        let theme = &theme.theme;
        s.width_full()
            .min_width(0.0)
            .border_left(4.0)
            .border_color(theme.blockquote_bar)
            .padding_left(theme.box_padding)
            .padding_vert(2.0)
    })
    .accessible_role(accesskit::Role::Note)
    .debug_name("MarkdownUnknown")
    .into_any()
}

/// Front matter: its keys and values, or its source when they are not known.
fn metadata_view(ctx: &Ctx, env: &Env, metadata: &Metadata) -> AnyView {
    match front_matter_table(metadata) {
        Some(table) => boxed(block_table_view(ctx, env, &table))
            .style(|s| s.width_full().min_width(0.0))
            .debug_name("MarkdownMetadata")
            .into_any(),
        None => source_view(ctx, &metadata.text, TextKind::DimCode)
            .debug_name("MarkdownMetadata")
            .into_any(),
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
    let name = match summary.first().map(|block| &block.kind) {
        Some(BlockKind::Paragraph(text)) => plain_text(text),
        _ => "Details".to_string(),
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
            node.set_label(name.as_str());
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

/// What there is of an image.
enum ShownImage {
    Loaded(LoadedImage),
    /// It is loaded when the user wants it: what a click does.
    Offered(Rc<dyn Fn()>),
    Missing,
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

/// The server an address names.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    host.split(':').next().unwrap_or(host)
}

fn image_view(ctx: &Ctx, image: InlineImage) -> AnyView {
    let loader = ctx.callbacks.load_image.clone();
    let offer = ctx.callbacks.offer_image.clone();
    let host = host_of(&image.image.destination).to_string();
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
                    let source = loader.as_ref().and_then(|load| load(&destination));
                    let offer = offer.as_ref().and_then(|offer| offer(&destination));
                    let loaded =
                        source.and_then(|source| load_image(&destination, source));
                    match (loaded, offer) {
                        (Some(loaded), _) => ShownImage::Loaded(loaded),
                        (None, Some(load)) => ShownImage::Offered(load),
                        (None, None) => ShownImage::Missing,
                    }
                },
                move |loaded| {
                    let label = label.clone();
                    let name = label.clone();
                    let semantics = move |node: &mut accesskit::Node| {
                        node.set_role(accesskit::Role::Image);
                        node.set_label(name.clone());
                    };
                    match loaded {
                        ShownImage::Loaded(LoadedImage::Raster {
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
                        ShownImage::Offered(load) => {
                            let name = format!("Load picture from {host}: {label}");
                            let tip = format!("Load the picture from {host}");
                            let theme = ctx.theme;
                            Label::new(name.clone())
                                .style(move |s| {
                                    let theme = theme.get();
                                    header_button_style(s, &theme.theme)
                                        .border(1.0)
                                        .border_color(theme.theme.rule)
                                        .max_width_full()
                                        .text_ellipsis()
                                })
                                .semantics(move |node| {
                                    node.set_role(accesskit::Role::Button);
                                    node.set_label(name.as_str());
                                })
                                .does(move || tip.clone(), &ctx)
                                // Not the link it may be in.
                                .on_event_stop(listener::Click, move |_, _| load())
                                .into_any()
                        }
                        ShownImage::Loaded(LoadedImage::Svg(svg)) => Svg::new(svg)
                            .style(move |s| {
                                shown_scaled(sized(s, given_width, given_height))
                            })
                            .semantics(semantics)
                            .into_any(),
                        ShownImage::Missing => {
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
                .on_click(move |_| {
                    ctx.activate(&LinkAction::Link(link.clone()), false)
                })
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

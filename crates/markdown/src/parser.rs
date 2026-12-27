//! Builds the block model from pulldown-cmark's event stream.

use std::ops::Range;

use pulldown_cmark::{
    Alignment as CmarkAlignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel,
    LinkType, MetadataBlockKind, Options, Parser, Tag,
};

use crate::model::{
    AlertKind, Alignment, Block, BlockKind, BlockQuote, CodeBlock,
    FootnoteDefinition, Heading, Image, Inline, Link, List, ListItem,
    MermaidDiagram, Metadata, MetadataKind, SourceSpan, Table, TableCell, TableRow,
    plain_text,
};

/// Maximum nesting depth kept in the model.
///
/// Containers (quotes, lists, emphasis, links, ...) nested deeper than this
/// are flattened into their nearest kept ancestor: their content is kept, the
/// wrapper is dropped. This bounds recursion in every consumer of the model
/// (walking, dropping, comparing) so pathological input cannot overflow the
/// stack.
pub(crate) const MAX_DEPTH: usize = 96;

/// The pulldown-cmark extensions the crate enables.
pub(crate) fn parser_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
}

/// Maps byte offsets to 0-based line numbers.
pub(crate) struct LineIndex {
    /// Byte offset of the start of every line.
    starts: Vec<usize>,
}

impl LineIndex {
    pub(crate) fn new(source: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(
            source
                .bytes()
                .enumerate()
                .filter(|(_, byte)| *byte == b'\n')
                .map(|(index, _)| index + 1),
        );
        Self { starts }
    }

    /// The line containing byte `offset`.
    pub(crate) fn line_of(&self, offset: usize) -> usize {
        self.starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1)
    }

    /// Number of lines in the source. A trailing newline does not start a new
    /// line; an empty source has one (empty) line.
    pub(crate) fn line_count(&self, source_len: usize) -> usize {
        match self.starts.last() {
            Some(last) if *last == source_len && self.starts.len() > 1 => {
                self.starts.len() - 1
            }
            _ => self.starts.len(),
        }
    }
}

enum FrameKind {
    Root,
    Paragraph,
    Heading {
        level: u8,
        id: Option<String>,
        classes: Vec<String>,
    },
    BlockQuote(Option<AlertKind>),
    List {
        start: Option<u64>,
        loose: bool,
    },
    Item {
        task: Option<bool>,
    },
    FootnoteDefinition(String),
    CodeBlock {
        /// The info string of a fenced block, `None` for an indented block.
        info: Option<String>,
    },
    HtmlBlock,
    Metadata(MetadataKind),
    Table(Vec<Alignment>),
    TableHead,
    TableRow,
    TableCell,
    Emphasis,
    Strong,
    Strikethrough,
    Link {
        destination: String,
        title: String,
        autolink: bool,
    },
    Image {
        destination: String,
        title: String,
    },
}

impl FrameKind {
    /// Frames whose direct inline content forms an implicit paragraph.
    fn is_block_container(&self) -> bool {
        matches!(
            self,
            FrameKind::Root
                | FrameKind::BlockQuote(_)
                | FrameKind::Item { .. }
                | FrameKind::FootnoteDefinition(_)
        )
    }

    /// Frames that collect raw text instead of inlines.
    fn is_text(&self) -> bool {
        matches!(
            self,
            FrameKind::CodeBlock { .. }
                | FrameKind::HtmlBlock
                | FrameKind::Metadata(_)
        )
    }
}

struct Frame {
    kind: FrameKind,
    range: Range<usize>,
    blocks: Vec<Block>,
    inlines: Vec<Inline>,
    /// Source range covered by `inlines`, for implicit paragraphs.
    inline_range: Option<Range<usize>>,
    text: String,
    header: Option<TableRow>,
    rows: Vec<TableRow>,
    cells: Vec<TableCell>,
}

impl Frame {
    fn new(kind: FrameKind, range: Range<usize>) -> Self {
        Self {
            kind,
            range,
            blocks: Vec::new(),
            inlines: Vec::new(),
            inline_range: None,
            text: String::new(),
            header: None,
            rows: Vec::new(),
            cells: Vec::new(),
        }
    }
}

struct Builder<'s> {
    source: &'s str,
    lines: &'s LineIndex,
    /// Open frames; the first is always the root.
    stack: Vec<Frame>,
    /// For every open tag, whether it has a frame on `stack` (`true`) or was
    /// flattened because of the depth cap (`false`).
    opened: Vec<bool>,
}

/// Parses `source` into top-level blocks.
pub(crate) fn build(source: &str, lines: &LineIndex) -> Vec<Block> {
    let mut builder = Builder {
        source,
        lines,
        stack: vec![Frame::new(FrameKind::Root, 0..source.len())],
        opened: Vec::new(),
    };
    let parser = Parser::new_ext(source, parser_options());
    for (event, range) in parser.into_offset_iter() {
        builder.event(event, range);
    }
    builder.finish()
}

impl Builder<'_> {
    fn span(&self, range: &Range<usize>) -> SourceSpan {
        let len = self.source.len();
        let start = range.start.min(len);
        let end = range.end.clamp(start, len);
        // The range of a block usually includes its trailing line ending;
        // that must not count as an extra line.
        let bytes = self.source.as_bytes();
        let mut content_end = end;
        while content_end > start && matches!(bytes[content_end - 1], b'\n' | b'\r')
        {
            content_end -= 1;
        }
        let last_byte = content_end.saturating_sub(1).max(start);
        SourceSpan {
            start,
            end,
            start_line: self.lines.line_of(start),
            end_line: self.lines.line_of(last_byte),
        }
    }

    fn top(&mut self) -> &mut Frame {
        if self.stack.is_empty() {
            // Unreachable: the root frame is only removed by `finish`. Kept
            // so that a logic error degrades instead of panicking.
            tracing::error!("markdown builder lost its root frame");
            self.stack
                .push(Frame::new(FrameKind::Root, 0..self.source.len()));
        }
        let last = self.stack.len() - 1;
        &mut self.stack[last]
    }

    /// Turns inline content collected directly in a block container (tight
    /// list item text, for instance) into a paragraph block.
    fn flush_inlines(&mut self) {
        let frame = self.top();
        if !frame.kind.is_block_container() || frame.inlines.is_empty() {
            return;
        }
        let inlines = std::mem::take(&mut frame.inlines);
        let range = frame.inline_range.take().unwrap_or(frame.range.clone());
        let block = paragraph_block(inlines, self.span(&range));
        self.top().blocks.push(block);
    }

    fn add_block(&mut self, kind: BlockKind, range: &Range<usize>) {
        self.flush_inlines();
        let span = self.span(range);
        self.top().blocks.push(Block { kind, span });
    }

    fn add_inline(&mut self, inline: Inline, range: &Range<usize>) {
        let frame = self.top();
        if frame.kind.is_text() {
            // Text frames only ever receive text events; anything else would
            // be a parser bug. Keep what can be kept.
            if let Inline::Text(text) | Inline::Html(text) = inline {
                frame.text.push_str(&text);
            }
            return;
        }
        frame.inline_range = Some(match frame.inline_range.take() {
            Some(existing) => {
                existing.start.min(range.start)..existing.end.max(range.end)
            }
            None => range.clone(),
        });
        match (frame.inlines.last_mut(), inline) {
            (Some(Inline::Text(existing)), Inline::Text(text)) => {
                existing.push_str(&text)
            }
            (_, inline) => frame.inlines.push(inline),
        }
    }

    fn event(&mut self, event: Event<'_>, range: Range<usize>) {
        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(_) => self.end(),
            Event::Text(text) => {
                self.add_inline(Inline::Text(text.into_string()), &range)
            }
            Event::Code(code) => {
                self.add_inline(Inline::Code(code.into_string()), &range)
            }
            Event::InlineMath(source) => self.add_inline(
                Inline::Math {
                    display: false,
                    source: source.into_string(),
                },
                &range,
            ),
            Event::DisplayMath(source) => self.add_inline(
                Inline::Math {
                    display: true,
                    source: source.into_string(),
                },
                &range,
            ),
            Event::Html(html) | Event::InlineHtml(html) => {
                self.add_inline(Inline::Html(html.into_string()), &range)
            }
            Event::FootnoteReference(label) => self
                .add_inline(Inline::FootnoteReference(label.into_string()), &range),
            Event::SoftBreak => self.add_inline(Inline::SoftBreak, &range),
            Event::HardBreak => self.add_inline(Inline::HardBreak, &range),
            Event::Rule => self.add_block(BlockKind::ThematicBreak, &range),
            Event::TaskListMarker(checked) => self.task_marker(checked, &range),
        }
    }

    fn task_marker(&mut self, checked: bool, range: &Range<usize>) {
        // The marker is the first event of an item: directly in the item for
        // a tight list, inside the item's first paragraph for a loose one.
        let len = self.stack.len();
        let item_index = match self.stack.last().map(|frame| &frame.kind) {
            Some(FrameKind::Item { .. }) => Some(len - 1),
            Some(FrameKind::Paragraph) if len >= 2 => Some(len - 2),
            _ => None,
        };
        if let Some(index) = item_index
            && let FrameKind::Item { task } = &mut self.stack[index].kind
        {
            *task = Some(checked);
            return;
        }
        // The item itself was flattened by the depth cap: keep the marker
        // visible as text rather than dropping it.
        let marker = if checked { "[x] " } else { "[ ] " };
        self.add_inline(Inline::Text(marker.to_string()), range);
    }

    fn start(&mut self, tag: Tag<'_>, range: Range<usize>) {
        let kind = match tag {
            Tag::Paragraph => {
                self.mark_list_loose();
                FrameKind::Paragraph
            }
            Tag::Heading {
                level, id, classes, ..
            } => FrameKind::Heading {
                level: heading_level(level),
                id: id.map(|id| id.into_string()),
                classes: classes
                    .into_iter()
                    .map(|class| class.into_string())
                    .collect(),
            },
            Tag::BlockQuote(kind) => FrameKind::BlockQuote(kind.map(alert_kind)),
            Tag::CodeBlock(kind) => FrameKind::CodeBlock {
                info: match kind {
                    CodeBlockKind::Fenced(info) => Some(info.into_string()),
                    CodeBlockKind::Indented => None,
                },
            },
            Tag::HtmlBlock => FrameKind::HtmlBlock,
            Tag::List(start) => FrameKind::List {
                start,
                loose: false,
            },
            Tag::Item => FrameKind::Item { task: None },
            Tag::FootnoteDefinition(label) => {
                FrameKind::FootnoteDefinition(label.into_string())
            }
            Tag::Table(alignments) => {
                FrameKind::Table(alignments.into_iter().map(alignment).collect())
            }
            Tag::TableHead => FrameKind::TableHead,
            Tag::TableRow => FrameKind::TableRow,
            Tag::TableCell => FrameKind::TableCell,
            Tag::Emphasis => FrameKind::Emphasis,
            Tag::Strong => FrameKind::Strong,
            Tag::Strikethrough => FrameKind::Strikethrough,
            Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            } => {
                let mut destination = dest_url.into_string();
                if link_type == LinkType::Email
                    && !destination
                        .get(..7)
                        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
                {
                    destination.insert_str(0, "mailto:");
                }
                FrameKind::Link {
                    destination,
                    title: title.into_string(),
                    autolink: matches!(
                        link_type,
                        LinkType::Autolink | LinkType::Email
                    ),
                }
            }
            Tag::Image {
                dest_url, title, ..
            } => FrameKind::Image {
                destination: dest_url.into_string(),
                title: title.into_string(),
            },
            Tag::MetadataBlock(kind) => FrameKind::Metadata(match kind {
                MetadataBlockKind::YamlStyle => MetadataKind::Yaml,
                MetadataBlockKind::PlusesStyle => MetadataKind::Toml,
            }),
        };

        // Wrappers that may nest without bound are flattened past the cap. A
        // list needs room for its items too, so that a kept list never has to
        // hold content of flattened items.
        let needed = match kind {
            FrameKind::List { .. } => 2,
            FrameKind::BlockQuote(_)
            | FrameKind::Item { .. }
            | FrameKind::FootnoteDefinition(_)
            | FrameKind::Emphasis
            | FrameKind::Strong
            | FrameKind::Strikethrough
            | FrameKind::Link { .. }
            | FrameKind::Image { .. } => 1,
            _ => 0,
        };
        // An item whose list was flattened is flattened as well, so that
        // items only ever appear inside lists.
        let orphan_item = matches!(kind, FrameKind::Item { .. })
            && !matches!(
                self.stack.last().map(|frame| &frame.kind),
                Some(FrameKind::List { .. })
            );
        if orphan_item || (needed > 0 && self.stack.len() + needed > MAX_DEPTH) {
            self.opened.push(false);
            return;
        }
        if !matches!(
            kind,
            FrameKind::Emphasis
                | FrameKind::Strong
                | FrameKind::Strikethrough
                | FrameKind::Link { .. }
                | FrameKind::Image { .. }
        ) {
            // A block starts: inline content collected so far in the parent
            // container is a finished implicit paragraph.
            self.flush_inlines();
        }
        self.opened.push(true);
        self.stack.push(Frame::new(kind, range));
    }

    /// A paragraph directly inside a list item means the list is loose:
    /// pulldown-cmark omits paragraph tags in tight lists.
    fn mark_list_loose(&mut self) {
        let len = self.stack.len();
        if len >= 2
            && matches!(self.stack[len - 1].kind, FrameKind::Item { .. })
            && let FrameKind::List { loose, .. } = &mut self.stack[len - 2].kind
        {
            *loose = true;
        }
    }

    fn end(&mut self) {
        match self.opened.pop() {
            Some(true) => self.close_top(),
            Some(false) => {}
            None => {
                tracing::warn!("markdown parser produced an unbalanced end tag")
            }
        }
    }

    fn close_top(&mut self) {
        if self.stack.len() <= 1 {
            tracing::warn!("markdown parser tried to close the document root");
            return;
        }
        self.flush_inlines();
        let Some(frame) = self.stack.pop() else {
            return;
        };
        let range = frame.range.clone();
        match frame.kind {
            FrameKind::Root => {}
            FrameKind::Paragraph => {
                let span = self.span(&range);
                self.flush_inlines();
                self.top().blocks.push(paragraph_block(frame.inlines, span));
            }
            FrameKind::Heading { level, id, classes } => self.add_block(
                BlockKind::Heading(Heading {
                    level,
                    explicit_id: id,
                    // Filled in by `assign_anchors` once all headings exist.
                    anchor: String::new(),
                    classes,
                    content: frame.inlines,
                }),
                &range,
            ),
            FrameKind::BlockQuote(alert) => self.add_block(
                BlockKind::BlockQuote(BlockQuote {
                    alert,
                    blocks: frame.blocks,
                }),
                &range,
            ),
            FrameKind::List { start, loose } => self.add_block(
                BlockKind::List(List {
                    start,
                    tight: !loose,
                    items: frame.blocks,
                }),
                &range,
            ),
            FrameKind::Item { task } => self.add_block(
                BlockKind::ListItem(ListItem {
                    task,
                    blocks: frame.blocks,
                }),
                &range,
            ),
            FrameKind::FootnoteDefinition(label) => self.add_block(
                BlockKind::FootnoteDefinition(FootnoteDefinition {
                    label,
                    blocks: frame.blocks,
                }),
                &range,
            ),
            FrameKind::CodeBlock { info } => {
                self.add_block(code_block(info, frame.text), &range)
            }
            FrameKind::HtmlBlock => {
                self.add_block(BlockKind::Html(frame.text), &range)
            }
            FrameKind::Metadata(kind) => self.add_block(
                BlockKind::Metadata(Metadata {
                    kind,
                    text: frame.text,
                }),
                &range,
            ),
            FrameKind::Table(alignments) => self.add_block(
                BlockKind::Table(Table {
                    alignments,
                    header: frame.header.unwrap_or_default(),
                    rows: frame.rows,
                }),
                &range,
            ),
            FrameKind::TableHead => {
                let row = TableRow {
                    cells: frame.cells,
                    span: self.span(&range),
                };
                self.top().header = Some(row);
            }
            FrameKind::TableRow => {
                let row = TableRow {
                    cells: frame.cells,
                    span: self.span(&range),
                };
                self.top().rows.push(row);
            }
            FrameKind::TableCell => {
                let cell = TableCell {
                    content: frame.inlines,
                    span: self.span(&range),
                };
                self.top().cells.push(cell);
            }
            FrameKind::Emphasis => {
                self.add_inline(Inline::Emphasis(frame.inlines), &range)
            }
            FrameKind::Strong => {
                self.add_inline(Inline::Strong(frame.inlines), &range)
            }
            FrameKind::Strikethrough => {
                self.add_inline(Inline::Strikethrough(frame.inlines), &range)
            }
            FrameKind::Link {
                destination,
                title,
                autolink,
            } => self.add_inline(
                Inline::Link(Link {
                    destination,
                    title: non_empty(title),
                    content: frame.inlines,
                    autolink,
                }),
                &range,
            ),
            FrameKind::Image { destination, title } => self.add_inline(
                Inline::Image(Image {
                    destination,
                    title: non_empty(title),
                    alt: plain_text(&frame.inlines),
                }),
                &range,
            ),
        }
    }

    fn finish(mut self) -> Vec<Block> {
        // pulldown-cmark closes every tag it opens; this loop only matters if
        // that invariant is ever broken.
        while self.stack.len() > 1 {
            self.close_top();
        }
        self.flush_inlines();
        self.stack.pop().map(|root| root.blocks).unwrap_or_else(|| {
            tracing::error!("markdown builder finished without a root frame");
            Vec::new()
        })
    }
}

/// Builds a paragraph, or a math block when the paragraph is nothing but one
/// display-math span.
fn paragraph_block(inlines: Vec<Inline>, span: SourceSpan) -> Block {
    let mut significant = inlines.iter().filter(|inline| match inline {
        Inline::Text(text) => !text.trim().is_empty(),
        Inline::SoftBreak => false,
        _ => true,
    });
    let kind = match (significant.next(), significant.next()) {
        (
            Some(Inline::Math {
                display: true,
                source,
            }),
            None,
        ) => BlockKind::Math(source.clone()),
        _ => BlockKind::Paragraph(inlines),
    };
    Block { kind, span }
}

fn code_block(info: Option<String>, text: String) -> BlockKind {
    let Some(info) = info else {
        return BlockKind::CodeBlock(CodeBlock {
            fenced: false,
            language: None,
            attributes: String::new(),
            text,
        });
    };
    let (language, attributes) = split_info_string(&info);
    if language.is_some_and(|language| language.eq_ignore_ascii_case("mermaid")) {
        return BlockKind::Mermaid(MermaidDiagram {
            source: text,
            attributes: attributes.to_string(),
        });
    }
    BlockKind::CodeBlock(CodeBlock {
        fenced: true,
        language: language.map(str::to_string),
        attributes: attributes.to_string(),
        text,
    })
}

/// Splits a fenced code block info string into the language tag and the rest.
///
/// The tag ends at the first whitespace, comma or opening brace, which covers
/// `rust`, `rust,ignore`, `mermaid {theme: dark}` and `js title="x"`.
pub(crate) fn split_info_string(info: &str) -> (Option<&str>, &str) {
    let info = info.trim();
    let end = info
        .find(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .unwrap_or(info.len());
    let (language, rest) = info.split_at(end);
    let rest = rest.strip_prefix(',').unwrap_or(rest).trim();
    ((!language.is_empty()).then_some(language), rest)
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn alert_kind(kind: BlockQuoteKind) -> AlertKind {
    match kind {
        BlockQuoteKind::Note => AlertKind::Note,
        BlockQuoteKind::Tip => AlertKind::Tip,
        BlockQuoteKind::Important => AlertKind::Important,
        BlockQuoteKind::Warning => AlertKind::Warning,
        BlockQuoteKind::Caution => AlertKind::Caution,
    }
}

fn alignment(alignment: CmarkAlignment) -> Alignment {
    match alignment {
        CmarkAlignment::None => Alignment::None,
        CmarkAlignment::Left => Alignment::Left,
        CmarkAlignment::Center => Alignment::Center,
        CmarkAlignment::Right => Alignment::Right,
    }
}

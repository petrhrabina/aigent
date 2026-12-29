//! Builds the block model from pulldown-cmark's event stream.

use std::ops::Range;

use pulldown_cmark::{
    Alignment as CmarkAlignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel,
    LinkType, MetadataBlockKind, Options, Parser, Tag,
};

use crate::{
    autolink,
    code_info::{CodeInfo, code_info},
    front_matter,
    html::{self, Element, OpenTag, Token},
    model::{
        AlertKind, Aligned, Alignment, Block, BlockKind, BlockQuote, CodeBlock,
        Details, FootnoteDefinition, Heading, Image, Inline, Link, List, ListItem,
        MermaidDiagram, Metadata, MetadataKind, SourceSpan, Table, TableCell,
        TableRow, TextStyle, has_image, place_cells, plain_text,
    },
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
    // The kinds below are only opened by HTML elements.
    Styled(TextStyle),
    /// An element shown as code.
    InlineCode,
    /// An element that is not shown.
    Hidden,
    /// A block with nothing but an alignment.
    Division(Alignment),
    Details {
        open: bool,
    },
    Summary,
    HtmlHeading {
        level: u8,
        id: Option<String>,
        align: Alignment,
    },
    Preformatted {
        language: String,
    },
    HtmlTable {
        /// Whether a `thead` is open.
        in_head: bool,
    },
    HtmlRow {
        in_head: bool,
        /// How many of the cells are header cells.
        headers: usize,
    },
    HtmlCell {
        header: bool,
        align: Alignment,
        col_span: usize,
        row_span: usize,
    },
    Caption,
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
                | FrameKind::Division(_)
                | FrameKind::Details { .. }
                | FrameKind::Summary
                | FrameKind::HtmlHeading { .. }
                | FrameKind::HtmlCell { .. }
                | FrameKind::Caption
        )
    }

    /// Frames of content inside a line of text.
    fn is_inline(&self) -> bool {
        matches!(
            self,
            FrameKind::Emphasis
                | FrameKind::Strong
                | FrameKind::Strikethrough
                | FrameKind::Link { .. }
                | FrameKind::Image { .. }
                | FrameKind::Styled(_)
                | FrameKind::InlineCode
        )
    }

    /// Frames that hold items, rows or cells and no content of their own.
    fn is_structure(&self) -> bool {
        matches!(
            self,
            FrameKind::List { .. }
                | FrameKind::HtmlTable { .. }
                | FrameKind::HtmlRow { .. }
        )
    }

    /// Frames that collect raw text instead of inlines.
    fn is_text(&self) -> bool {
        matches!(
            self,
            FrameKind::CodeBlock { .. }
                | FrameKind::HtmlBlock
                | FrameKind::Metadata(_)
                | FrameKind::Preformatted { .. }
        )
    }
}

struct Frame {
    kind: FrameKind,
    /// The name of the HTML element that opened the frame; `None` for one
    /// opened by Markdown syntax.
    element: Option<String>,
    range: Range<usize>,
    blocks: Vec<Block>,
    inlines: Vec<Inline>,
    /// Source range covered by `inlines`, for implicit paragraphs.
    inline_range: Option<Range<usize>>,
    text: String,
    /// Where each piece of `text` starts in it and sits in the source. Kept
    /// for HTML blocks only.
    pieces: Vec<(usize, Range<usize>)>,
    header: Option<TableRow>,
    rows: Vec<TableRow>,
    cells: Vec<TableCell>,
}

impl Frame {
    fn new(kind: FrameKind, range: Range<usize>) -> Self {
        Self {
            kind,
            element: None,
            range,
            blocks: Vec::new(),
            inlines: Vec::new(),
            inline_range: None,
            text: String::new(),
            pieces: Vec::new(),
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
    /// The end of the source read so far, where an HTML element ends that
    /// has no closing tag.
    position: usize,
    /// The ids and names of HTML elements with their lines.
    anchors: Vec<(String, usize)>,
}

/// Parses `source` into top-level blocks, and the ids of HTML elements with
/// the line each is on.
pub(crate) fn build(
    source: &str,
    lines: &LineIndex,
) -> (Vec<Block>, Vec<(String, usize)>) {
    let mut builder = Builder {
        source,
        lines,
        stack: vec![Frame::new(FrameKind::Root, 0..source.len())],
        opened: Vec::new(),
        position: 0,
        anchors: Vec::new(),
    };
    let parser = Parser::new_ext(source, parser_options());
    let mut events = parser.into_offset_iter();
    while let Some((event, range)) = events.next() {
        if !builder.is_in_address(&event, &range) {
            builder.event(event, range);
            continue;
        }
        if matches!(event, Event::Start(_)) {
            let mut open = 1;
            while open > 0 {
                match events.next() {
                    Some((Event::Start(_), _)) => open += 1,
                    Some((Event::End(_), _)) => open -= 1,
                    Some(_) => {}
                    None => break,
                }
            }
        }
        let written = html::decode(&source[range.clone()]);
        builder.event(Event::Text(written.into()), range);
    }
    builder.finish()
}

impl Builder<'_> {
    /// Whether `event` starts formatting or math that is a part of the bare
    /// address before it: `https://example.com/_next_/`.
    fn is_in_address(&self, event: &Event<'_>, range: &Range<usize>) -> bool {
        if !matches!(
            event,
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
                | Event::InlineMath(_)
        ) {
            return false;
        }
        let ends_address = |c: char| c.is_whitespace() || c == '<';
        let Some(Inline::Text(text)) =
            self.stack.last().and_then(|frame| frame.inlines.last())
        else {
            return false;
        };
        !self.stack.iter().any(|frame| {
            matches!(
                frame.kind,
                FrameKind::Link { .. }
                    | FrameKind::Image { .. }
                    | FrameKind::InlineCode
            )
        }) && !self.source[range.clone()].contains(ends_address)
            && autolink::ends_in_web_address(text)
    }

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

    /// What is written after the fence of the code block at `start`. The parser
    /// gives it without the backslashes, which tell the end of a file name.
    fn info_string(&self, start: usize) -> String {
        let line = self.source.get(start..).unwrap_or_default();
        let line = line.lines().next().unwrap_or_default().trim_start();
        let fence = if line.starts_with('~') { '~' } else { '`' };
        line.trim_start_matches(fence).trim().to_string()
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
        let mut inlines = std::mem::take(&mut frame.inlines);
        let range = frame.inline_range.take().unwrap_or(frame.range.clone());
        trim_breaks(&mut inlines);
        if inlines.is_empty() {
            return;
        }
        let block = paragraph_block(inlines, self.span(&range));
        self.top().blocks.push(block);
    }

    fn add_block(&mut self, kind: BlockKind, range: &Range<usize>) {
        self.flush_inlines();
        let span = self.span(range);
        self.top().blocks.push(Block { kind, span });
    }

    fn add_inline(&mut self, inline: Inline, range: &Range<usize>) {
        self.open_content();
        let frame = self.top();
        if frame.kind.is_text() {
            // Text frames only ever receive text events; anything else would
            // be a parser bug. Keep what can be kept.
            if let Inline::Text(text) = inline {
                // The indentation of a line of an HTML block comes as text.
                if matches!(frame.kind, FrameKind::HtmlBlock) {
                    frame.pieces.push((frame.text.len(), range.clone()));
                }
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
        let end = range.end;
        match event {
            Event::Start(tag) => {
                self.start(tag, range);
                return;
            }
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
                let frame = self.top();
                if matches!(frame.kind, FrameKind::HtmlBlock) {
                    // Read as a whole when the block ends: a tag can go on
                    // over several lines.
                    frame.pieces.push((frame.text.len(), range));
                    frame.text.push_str(&html);
                } else {
                    self.html(&html, &[(0, range)]);
                }
            }
            Event::FootnoteReference(label) => self
                .add_inline(Inline::FootnoteReference(label.into_string()), &range),
            Event::SoftBreak => self.add_inline(Inline::SoftBreak, &range),
            Event::HardBreak => self.add_inline(Inline::HardBreak, &range),
            Event::Rule => {
                self.open_block();
                self.add_block(BlockKind::ThematicBreak, &range)
            }
            Event::TaskListMarker(checked) => self.task_marker(checked, &range),
        }
        self.position = self.position.max(end);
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
                    CodeBlockKind::Fenced(_) => Some(self.info_string(range.start)),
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
            // `parser_options` does not turn these on. Were they there, their text would stay.
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript => {
                self.opened.push(false);
                return;
            }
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
        match kind {
            // These go where they are; HTML may continue a list or a table.
            FrameKind::HtmlBlock
            | FrameKind::Item { .. }
            | FrameKind::TableHead
            | FrameKind::TableRow
            | FrameKind::TableCell => {}
            _ if kind.is_inline() => self.open_content(),
            _ => self.open_block(),
        }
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
        if !kind.is_inline() {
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
            Some(true) => {
                // HTML elements end with the Markdown they were opened in.
                while self.top().element.is_some() {
                    self.close_top();
                }
                self.close_top();
            }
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
        let mut range = frame.range.clone();
        if frame.element.is_some() {
            range.end = range.end.max(self.position);
        }
        match frame.kind {
            FrameKind::Root | FrameKind::Hidden => {}
            // Nothing but HTML that is not shown.
            FrameKind::Paragraph if frame.inlines.is_empty() => {}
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
                self.html(&frame.text, &frame.pieces);
                // Elements inside a line of text do not go on in the blocks
                // that follow.
                self.close_inline_elements();
                self.flush_inlines();
            }
            FrameKind::Metadata(kind) => self.add_block(
                BlockKind::Metadata(Metadata {
                    kind,
                    entries: front_matter::entries(kind, &frame.text),
                    text: frame.text,
                }),
                &range,
            ),
            FrameKind::Table(alignments) => self.add_block(
                BlockKind::Table(Table {
                    alignments,
                    header: frame.header.unwrap_or_default(),
                    rows: frame.rows,
                    footer: Vec::new(),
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
                    ..TableCell::default()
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
                    width: None,
                    height: None,
                }),
                &range,
            ),
            FrameKind::Styled(style) => {
                self.add_inline(Inline::Styled(style, frame.inlines), &range)
            }
            FrameKind::InlineCode => {
                self.add_inline(Inline::Code(plain_text(&frame.inlines)), &range)
            }
            FrameKind::Division(align) => {
                self.add_aligned(frame.blocks, align, &range)
            }
            FrameKind::Details { open } => self.add_block(
                BlockKind::Details(Details {
                    open,
                    blocks: frame.blocks,
                }),
                &range,
            ),
            FrameKind::Summary => {
                let span = self.span(&range);
                let kind = BlockKind::Summary(frame.blocks);
                // First also when it is written after some of the content.
                self.top().blocks.insert(0, Block { kind, span });
            }
            FrameKind::HtmlHeading { level, id, align } => {
                let (content, rest) = split_text(frame.blocks);
                let mut blocks = Vec::new();
                if !content.is_empty() {
                    blocks.push(Block {
                        kind: BlockKind::Heading(Heading {
                            level,
                            explicit_id: id,
                            anchor: String::new(),
                            classes: Vec::new(),
                            content,
                        }),
                        span: self.span(&range),
                    });
                }
                blocks.extend(rest);
                self.add_aligned(blocks, align, &range);
            }
            FrameKind::Preformatted { language } => {
                // As in browsers, a line ending right after the tag is not
                // part of the text.
                let text = frame.text.trim_start_matches('\r');
                let text = text.strip_prefix('\n').unwrap_or(text).to_string();
                self.add_block(code_block(Some(language), text), &range)
            }
            FrameKind::HtmlTable { .. } => {
                // The caption.
                self.flush_inlines();
                self.top().blocks.extend(frame.blocks);
                let header = frame.header.unwrap_or_default();
                // A column only the end of a wide cell reaches is not shown.
                let columns =
                    place_cells(std::iter::once(&header).chain(&frame.rows))
                        .iter()
                        .map(|placed| placed.column + 1)
                        .max()
                        .unwrap_or_default();
                if columns > 0 {
                    self.add_block(
                        BlockKind::Table(Table {
                            alignments: vec![Alignment::None; columns],
                            header,
                            rows: frame.rows,
                            footer: Vec::new(),
                        }),
                        &range,
                    );
                }
            }
            FrameKind::HtmlRow { in_head, headers } => {
                let is_header = in_head || headers == frame.cells.len();
                let row = TableRow {
                    cells: frame.cells,
                    span: self.span(&range),
                };
                let table = self.top();
                if row.cells.is_empty() {
                    return;
                }
                if is_header && table.header.is_none() && table.rows.is_empty() {
                    table.header = Some(row);
                } else {
                    table.rows.push(row);
                }
            }
            FrameKind::HtmlCell {
                header,
                align,
                col_span,
                row_span,
            } => {
                let mut blocks = frame.blocks;
                let content = match blocks.as_mut_slice() {
                    [
                        Block {
                            kind: BlockKind::Paragraph(inlines),
                            ..
                        },
                    ] if !has_image(inlines) => std::mem::take(inlines),
                    _ => Vec::new(),
                };
                if !content.is_empty() {
                    blocks.clear();
                }
                let cell = TableCell {
                    content,
                    blocks,
                    alignment: align,
                    header,
                    col_span,
                    row_span,
                    span: self.span(&range),
                };
                let row = self.top();
                if header && let FrameKind::HtmlRow { headers, .. } = &mut row.kind {
                    *headers += 1;
                }
                row.cells.push(cell);
            }
            FrameKind::Caption => self.top().blocks.extend(frame.blocks),
        }
    }

    /// Adds `blocks` with the alignment of the element around them.
    fn add_aligned(
        &mut self,
        blocks: Vec<Block>,
        alignment: Alignment,
        range: &Range<usize>,
    ) {
        if blocks.is_empty() {
            return;
        }
        if alignment == Alignment::None {
            self.flush_inlines();
            self.top().blocks.extend(blocks);
        } else {
            let aligned = Aligned { alignment, blocks };
            self.add_block(BlockKind::Aligned(aligned), range);
        }
    }

    /// Opens an item, row or cell when the innermost frame is a list or table
    /// that content was put directly into.
    fn open_content(&mut self) {
        loop {
            let (kind, element) = match self.top().kind {
                FrameKind::List { .. } => (FrameKind::Item { task: None }, "li"),
                FrameKind::HtmlTable { in_head } => (
                    FrameKind::HtmlRow {
                        in_head,
                        headers: 0,
                    },
                    "tr",
                ),
                FrameKind::HtmlRow { .. } => (
                    FrameKind::HtmlCell {
                        header: false,
                        align: Alignment::None,
                        col_span: 1,
                        row_span: 1,
                    },
                    "td",
                ),
                _ => return,
            };
            let at = self.position;
            self.push_element(kind, element, at..at);
        }
    }

    /// Makes the innermost frame one that a block can be put into.
    fn open_block(&mut self) {
        self.close_inline_elements();
        if self.top().element.is_some()
            && matches!(self.top().kind, FrameKind::Preformatted { .. })
        {
            self.close_top();
        }
        self.open_content();
        self.flush_inlines();
    }

    /// Closes the HTML elements that are part of a line of text, and one that
    /// is not shown: without its closing tag it would hide what follows.
    fn close_inline_elements(&mut self) {
        while self.top().element.is_some()
            && (self.top().kind.is_inline()
                || matches!(self.top().kind, FrameKind::Hidden))
        {
            self.close_top();
        }
    }

    fn push_element(&mut self, kind: FrameKind, name: &str, range: Range<usize>) {
        let mut frame = Frame::new(kind, range);
        frame.element = Some(name.to_string());
        self.stack.push(frame);
    }

    /// Opens an HTML element unless that would exceed the depth cap; its
    /// content is then added to the frame around it.
    fn open_element(&mut self, kind: FrameKind, name: &str, range: Range<usize>) {
        // Lists and tables need room for their items, rows and cells.
        let needed = match kind {
            FrameKind::List { .. } => 2,
            FrameKind::HtmlTable { .. } => 3,
            _ => 1,
        };
        if self.stack.len() + needed <= MAX_DEPTH {
            self.push_element(kind, name, range);
        }
    }

    /// The index of the innermost HTML frame that `matches`, not looking
    /// further than the Markdown frame around the HTML.
    fn find_element(&self, matches: impl Fn(&Frame) -> bool) -> Option<usize> {
        self.stack
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, frame)| frame.element.is_some())
            .find(|(_, frame)| matches(frame))
            .map(|(index, _)| index)
    }

    /// Closes the frames inside the one at `index`.
    fn close_inside(&mut self, index: usize) {
        while self.stack.len() > index + 1 {
            self.close_top();
        }
    }

    /// Whether the innermost frame is in a line of text, where no block can
    /// be: a Markdown paragraph, heading or table cell.
    fn in_text(&self) -> bool {
        self.stack
            .iter()
            .rev()
            .find(|frame| frame.element.is_none() || !frame.kind.is_inline())
            .is_some_and(|frame| {
                !frame.kind.is_block_container() && !frame.kind.is_structure()
            })
    }

    /// Whether text added now would be the first on its line.
    fn at_line_start(&self) -> bool {
        for frame in self.stack.iter().rev() {
            if let Some(inline) = frame.inlines.last() {
                return ends_with_space(inline);
            }
            if !frame.kind.is_inline() {
                break;
            }
        }
        true
    }

    /// Adds what the HTML in `text` stands for. `pieces` say where the text
    /// is in the source.
    fn html(&mut self, text: &str, pieces: &[(usize, Range<usize>)]) {
        for (token, range) in html::tokenize(text) {
            let written = &text[range.clone()];
            let range = self.source_range(&range, pieces);
            let end = range.end;
            match token {
                Token::Open(tag) => self.html_open(&tag, written, range),
                Token::Close(name) => {
                    self.position = self.position.max(end);
                    self.html_close(&name, written, range)
                }
                Token::Text => self.html_text(written, range),
            }
            self.position = self.position.max(end);
        }
    }

    /// Maps a range of the text of an HTML block to the source.
    fn source_range(
        &self,
        range: &Range<usize>,
        pieces: &[(usize, Range<usize>)],
    ) -> Range<usize> {
        let source_offset = |offset: usize| {
            let index = pieces.partition_point(|(start, _)| *start <= offset);
            let (start, source) = &pieces[index.saturating_sub(1)];
            (source.start + (offset - start)).min(source.end)
        };
        if pieces.is_empty() {
            return self.position..self.position;
        }
        let mut start = source_offset(range.start);
        // The end is where the last byte is, not where the next piece starts.
        let mut end = source_offset(range.end.saturating_sub(1)) + 1;
        // The parser replaces some characters, so the text can differ.
        end = end.min(self.source.len());
        while !self.source.is_char_boundary(start) {
            start -= 1;
        }
        while end < self.source.len() && !self.source.is_char_boundary(end) {
            end += 1;
        }
        start..end.max(start)
    }

    fn html_text(&mut self, written: &str, range: Range<usize>) {
        let text = html::decode(written);
        if self.top().kind.is_text() {
            self.top().text.push_str(&text);
            return;
        }
        let mut shown = String::with_capacity(text.len());
        for part in text.split_inclusive(|c: char| c.is_ascii_whitespace()) {
            let word = part.trim_end_matches(|c: char| c.is_ascii_whitespace());
            shown.push_str(word);
            if word.len() < part.len() && !shown.ends_with(' ') {
                shown.push(' ');
            }
        }
        if self.top().kind.is_structure() && shown.trim().is_empty() {
            return;
        }
        let shown = if self.at_line_start() {
            shown.trim_start_matches(' ')
        } else {
            &shown
        };
        if !shown.is_empty() {
            self.add_inline(Inline::Text(shown.to_string()), &range);
        }
    }

    /// Starts a new line for a block element inside a line of text.
    fn break_line(&mut self, range: &Range<usize>) {
        if !self.at_line_start() {
            self.add_inline(Inline::HardBreak, range);
        }
    }

    fn html_open(&mut self, tag: &OpenTag, written: &str, range: Range<usize>) {
        let element = html::element(&tag.name);
        if element == Element::Unknown {
            self.html_text(written, range);
            return;
        }
        if let Some(id) = tag.non_blank("id").or_else(|| tag.non_blank("name")) {
            let line = self.lines.line_of(range.start);
            self.anchors.push((id, line));
        }
        if let FrameKind::Preformatted { language } = &mut self.top().kind {
            match element {
                Element::Code if language.is_empty() => {
                    *language = code_language(tag);
                }
                Element::LineBreak => self.top().text.push('\n'),
                _ => {}
            }
            return;
        }
        if element.is_inline() {
            self.open_inline_element(element, tag, range);
        } else if self.in_text() {
            match element {
                // Common in table cells, which have no other way to a list.
                Element::Item => {
                    self.break_line(&range);
                    self.add_inline(Inline::Text("\u{2022} ".into()), &range);
                }
                Element::TableCell { .. } => {
                    self.add_inline(Inline::Text(" ".into()), &range)
                }
                _ => self.break_line(&range),
            }
        } else {
            self.open_block_element(element, tag, range);
        }
    }

    fn open_inline_element(
        &mut self,
        element: Element,
        tag: &OpenTag,
        range: Range<usize>,
    ) {
        let kind = match element {
            Element::Emphasis => FrameKind::Emphasis,
            Element::Strong => FrameKind::Strong,
            Element::Strikethrough => FrameKind::Strikethrough,
            Element::Styled(style) => FrameKind::Styled(style),
            Element::Code => FrameKind::InlineCode,
            Element::Hidden => FrameKind::Hidden,
            Element::Link => {
                // Links do not nest: a second one ends the first.
                let is_link =
                    |frame: &Frame| matches!(frame.kind, FrameKind::Link { .. });
                if let Some(open) = self
                    .find_element(|frame| is_link(frame) || !frame.kind.is_inline())
                    && is_link(&self.stack[open])
                {
                    self.close_inside(open);
                    self.close_top();
                }
                let Some(destination) = tag.non_blank("href") else {
                    return;
                };
                FrameKind::Link {
                    destination,
                    title: tag.non_blank("title").unwrap_or_default(),
                    autolink: false,
                }
            }
            Element::Image => {
                if let Some(destination) = tag.non_blank("src") {
                    let image = Image {
                        destination,
                        title: tag.non_blank("title"),
                        alt: tag.non_blank("alt").unwrap_or_default(),
                        width: tag.length("width"),
                        height: tag.length("height"),
                    };
                    self.add_inline(Inline::Image(image), &range);
                }
                return;
            }
            Element::LineBreak => {
                self.add_inline(Inline::HardBreak, &range);
                return;
            }
            _ => return,
        };
        if element != Element::Hidden {
            self.open_content();
        }
        self.open_element(kind, &tag.name, range);
    }

    fn open_block_element(
        &mut self,
        element: Element,
        tag: &OpenTag,
        range: Range<usize>,
    ) {
        let name = tag.name.as_str();
        let align = tag.alignment();
        // Close what the start of this element ends, as the closing tags of
        // paragraphs, items, rows and cells can be left out.
        match element {
            Element::Paragraph => {
                self.close_inline_elements();
                if self.top().element.as_deref() == Some("p") {
                    self.close_top();
                }
            }
            Element::Item => {
                match self.find_element(|frame| {
                    matches!(frame.kind, FrameKind::List { .. })
                }) {
                    Some(list) => {
                        self.close_inside(list);
                        let kind = FrameKind::Item { task: None };
                        self.push_element(kind, name, range);
                        return;
                    }
                    None => {
                        self.open_block();
                        self.open_element(FrameKind::Division(align), name, range);
                        return;
                    }
                }
            }
            Element::TableSection { .. }
            | Element::TableRow
            | Element::TableCell { .. }
            | Element::Caption => {
                self.open_table_part(element, tag, range);
                return;
            }
            _ => {}
        }
        self.open_block();
        let kind = match element {
            Element::Rule => {
                self.add_block(BlockKind::ThematicBreak, &range);
                return;
            }
            Element::Heading(level) => FrameKind::HtmlHeading {
                level,
                id: tag.non_blank("id"),
                align,
            },
            Element::Details => FrameKind::Details {
                open: tag.attribute("open").is_some(),
            },
            Element::Summary if self.takes_summary() => FrameKind::Summary,
            Element::List { ordered } => FrameKind::List {
                start: ordered.then(|| {
                    tag.attribute("start")
                        .and_then(|start| start.trim().parse().ok())
                        .unwrap_or(1)
                }),
                loose: false,
            },
            Element::Quote => FrameKind::BlockQuote(None),
            Element::Preformatted => FrameKind::Preformatted {
                language: code_language(tag),
            },
            Element::Table => FrameKind::HtmlTable { in_head: false },
            _ => FrameKind::Division(align),
        };
        self.open_element(kind, name, range.clone());
        if element == Element::Term {
            self.open_element(FrameKind::Strong, "b", range);
        }
    }

    /// Whether the innermost frame is a `details` element without a summary.
    fn takes_summary(&mut self) -> bool {
        let frame = self.top();
        matches!(frame.kind, FrameKind::Details { .. })
            && !matches!(
                frame.blocks.first().map(|block| &block.kind),
                Some(BlockKind::Summary(_))
            )
    }

    fn open_table_part(
        &mut self,
        element: Element,
        tag: &OpenTag,
        range: Range<usize>,
    ) {
        let is_table =
            |frame: &Frame| matches!(frame.kind, FrameKind::HtmlTable { .. });
        let is_row = |frame: &Frame| matches!(frame.kind, FrameKind::HtmlRow { .. });
        let around = match element {
            Element::TableCell { .. } => {
                self.find_element(|frame| is_table(frame) || is_row(frame))
            }
            _ => self.find_element(is_table),
        };
        let Some(around) = around else {
            // Outside a table only the content counts.
            self.open_block();
            return;
        };
        self.close_inside(around);
        let kind = match (element, &mut self.top().kind) {
            (Element::TableSection { head }, FrameKind::HtmlTable { in_head }) => {
                *in_head = head;
                return;
            }
            (Element::TableRow, FrameKind::HtmlTable { in_head }) => {
                FrameKind::HtmlRow {
                    in_head: *in_head,
                    headers: 0,
                }
            }
            (Element::TableCell { header }, kind) => {
                if let FrameKind::HtmlTable { in_head } = kind {
                    let in_head = *in_head;
                    let row = FrameKind::HtmlRow {
                        in_head,
                        headers: 0,
                    };
                    self.push_element(row, "tr", range.clone());
                }
                FrameKind::HtmlCell {
                    header,
                    align: tag.alignment(),
                    col_span: tag.cell_span("colspan"),
                    row_span: tag.cell_span("rowspan"),
                }
            }
            _ => FrameKind::Caption,
        };
        // A table is only opened where there is room for its rows and cells.
        self.push_element(kind, &tag.name, range);
    }

    fn html_close(&mut self, name: &str, written: &str, range: Range<usize>) {
        let element = html::element(name);
        match element {
            Element::Unknown => {
                self.html_text(written, range);
                return;
            }
            // What browsers make of `</br>`.
            Element::LineBreak => {
                if self.top().kind.is_text() {
                    self.top().text.push('\n');
                } else {
                    self.add_inline(Inline::HardBreak, &range);
                }
                return;
            }
            Element::TableSection { .. } => {
                if let Some(table) = self.find_element(|frame| {
                    matches!(frame.kind, FrameKind::HtmlTable { .. })
                }) {
                    self.close_inside(table);
                    if let FrameKind::HtmlTable { in_head } = &mut self.top().kind {
                        *in_head = false;
                    }
                }
                return;
            }
            _ => {}
        }
        let is_target = |frame: &Frame| frame.element.as_deref() == Some(name);
        // A tag does not close elements around the text or the cell it is in. A block element
        // is closed also from inside a Markdown list or quote in it, as in browsers.
        let is_barrier = |frame: &Frame| {
            if element.is_inline() {
                frame.element.is_none() || !frame.kind.is_inline()
            } else if frame.element.is_none() {
                !matches!(
                    frame.kind,
                    FrameKind::List { .. }
                        | FrameKind::Item { .. }
                        | FrameKind::BlockQuote(_)
                )
            } else {
                matches!(frame.kind, FrameKind::HtmlCell { .. })
                    && !element.is_table_part()
            }
        };
        let found = self
            .stack
            .iter()
            .rposition(|frame| is_target(frame) || is_barrier(frame));
        if let Some(index) = found
            && is_target(&self.stack[index])
        {
            // The parser still ends the Markdown that is closed early.
            let early = self.stack[index..]
                .iter()
                .filter(|frame| frame.element.is_none())
                .count();
            for opened in self
                .opened
                .iter_mut()
                .rev()
                .filter(|opened| **opened)
                .take(early)
            {
                *opened = false;
            }
            self.close_inside(index);
            self.close_top();
        } else if !element.is_inline() && self.in_text() {
            self.break_line(&range);
        }
    }

    fn finish(mut self) -> (Vec<Block>, Vec<(String, usize)>) {
        // pulldown-cmark closes every tag it opens, so what is left here are
        // HTML elements that were not closed.
        while self.stack.len() > 1 {
            self.close_top();
        }
        self.flush_inlines();
        let blocks = self.stack.pop().map(|root| root.blocks).unwrap_or_else(|| {
            tracing::error!("markdown builder finished without a root frame");
            Vec::new()
        });
        (blocks, self.anchors)
    }
}

/// Whether text after `inline` starts a line or follows a space.
fn ends_with_space(inline: &Inline) -> bool {
    match inline {
        Inline::Text(text) => text.ends_with(|c: char| c.is_ascii_whitespace()),
        Inline::SoftBreak | Inline::HardBreak => true,
        Inline::Emphasis(children)
        | Inline::Strong(children)
        | Inline::Strikethrough(children)
        | Inline::Styled(_, children) => {
            children.last().is_some_and(ends_with_space)
        }
        Inline::Link(link) => link.content.last().is_some_and(ends_with_space),
        Inline::Code(_)
        | Inline::Image(_)
        | Inline::FootnoteReference(_)
        | Inline::Math { .. } => false,
    }
}

/// Removes white space and line breaks around the content of a paragraph.
fn trim_breaks(inlines: &mut Vec<Inline>) {
    fn is_blank(inline: &Inline) -> bool {
        match inline {
            Inline::Text(text) => text.trim_ascii().is_empty(),
            Inline::SoftBreak | Inline::HardBreak => true,
            _ => false,
        }
    }
    let blank = inlines.iter().take_while(|inline| is_blank(inline)).count();
    inlines.drain(..blank);
    while inlines.last().is_some_and(is_blank) {
        inlines.pop();
    }
    if let Some(Inline::Text(text)) = inlines.last_mut() {
        text.truncate(text.trim_ascii_end().len());
    }
}

/// Splits the blocks of a heading into its text and what a heading cannot
/// have.
fn split_text(blocks: Vec<Block>) -> (Vec<Inline>, Vec<Block>) {
    let mut text = Vec::new();
    let mut rest = Vec::new();
    for block in blocks {
        match block.kind {
            BlockKind::Paragraph(inlines)
            | BlockKind::Heading(Heading {
                content: inlines, ..
            }) => {
                if !text.is_empty() {
                    text.push(Inline::HardBreak);
                }
                text.extend(inlines);
            }
            _ => rest.push(block),
        }
    }
    (text, rest)
}

/// The language of an HTML `pre` or `code` element: `lang="rust"` or
/// `class="language-rust"`.
fn code_language(tag: &OpenTag) -> String {
    tag.non_blank("lang")
        .or_else(|| {
            tag.attribute("class")?
                .split_ascii_whitespace()
                .find_map(|class| class.strip_prefix("language-"))
                .map(str::to_string)
        })
        .unwrap_or_default()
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
    let fenced = info.is_some();
    let CodeInfo {
        language,
        attributes,
        file_name,
        highlighted,
    } = info.as_deref().map(code_info).unwrap_or_default();
    let is_mermaid = |language: &str| language.eq_ignore_ascii_case("mermaid");
    if language.as_deref().is_some_and(is_mermaid) {
        return BlockKind::Mermaid(MermaidDiagram {
            source: text,
            attributes,
        });
    }
    BlockKind::CodeBlock(CodeBlock {
        fenced,
        language,
        file_name,
        highlighted,
        attributes,
        text,
    })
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

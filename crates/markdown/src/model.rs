//! The block and inline model produced by [`crate::parse`].

use std::ops::{Range, RangeInclusive};

/// Location of a block in the Markdown source.
///
/// Byte offsets index the original source string and always fall on UTF-8
/// character boundaries. Lines are 0-based and both ends are inclusive, so a
/// single-line block has `start_line == end_line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SourceSpan {
    /// Byte offset of the first byte of the block.
    pub start: usize,
    /// Byte offset one past the last byte of the block.
    pub end: usize,
    /// 0-based line on which the block starts.
    pub start_line: usize,
    /// 0-based line on which the block ends (inclusive).
    pub end_line: usize,
}

impl SourceSpan {
    /// The byte range of the block in the source.
    pub fn byte_range(&self) -> Range<usize> {
        self.start..self.end
    }

    /// Whether the 0-based `line` lies inside the block.
    pub(crate) fn contains_line(&self, line: usize) -> bool {
        self.start_line <= line && line <= self.end_line
    }

    /// Number of source lines the block covers (at least 1).
    pub fn line_count(&self) -> usize {
        self.end_line.saturating_sub(self.start_line) + 1
    }
}

/// A block-level element together with its source location.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// What kind of block this is, with its content.
    pub kind: BlockKind,
    /// Where the block sits in the source.
    pub span: SourceSpan,
}

impl SourceSpan {
    fn move_by(&mut self, offset: usize, lines: usize) {
        self.start += offset;
        self.end += offset;
        self.start_line += lines;
        self.end_line += lines;
    }
}

impl Block {
    /// Moves the block and all in it further down in the source.
    pub(crate) fn move_by(&mut self, offset: usize, lines: usize) {
        self.span.move_by(offset, lines);
        if let BlockKind::Table(table) = &mut self.kind {
            let rows = std::iter::once(&mut table.header)
                .chain(&mut table.rows)
                .chain(&mut table.footer);
            for row in rows {
                row.span.move_by(offset, lines);
                for cell in &mut row.cells {
                    cell.span.move_by(offset, lines);
                    for block in &mut cell.blocks {
                        block.move_by(offset, lines);
                    }
                }
            }
        }
        for block in self.children_mut() {
            block.move_by(offset, lines);
        }
    }

    /// The child blocks of a container block, in document order.
    ///
    /// Lists return their items (each a [`BlockKind::ListItem`]), list items,
    /// block quotes, footnote definitions, aligned blocks, details and their
    /// summaries return their content. Leaf blocks
    /// (paragraphs, headings, tables, code, ...) return an empty slice.
    pub fn children(&self) -> &[Block] {
        match &self.kind {
            BlockKind::List(list) => &list.items,
            BlockKind::ListItem(item) => &item.blocks,
            BlockKind::BlockQuote(quote) => &quote.blocks,
            BlockKind::FootnoteDefinition(definition) => &definition.blocks,
            BlockKind::Aligned(aligned) => &aligned.blocks,
            BlockKind::Details(details) => &details.blocks,
            BlockKind::Summary(blocks) => blocks,
            BlockKind::Heading(_)
            | BlockKind::Paragraph(_)
            | BlockKind::Table(_)
            | BlockKind::CodeBlock(_)
            | BlockKind::Mermaid(_)
            | BlockKind::ThematicBreak
            | BlockKind::Math(_)
            | BlockKind::Metadata(_)
            | BlockKind::Tree(_)
            | BlockKind::Chart(_)
            | BlockKind::Action(_)
            | BlockKind::Unknown(_) => &[],
        }
    }

    pub(crate) fn children_mut(&mut self) -> &mut [Block] {
        match &mut self.kind {
            BlockKind::List(list) => &mut list.items,
            BlockKind::ListItem(item) => &mut item.blocks,
            BlockKind::BlockQuote(quote) => &mut quote.blocks,
            BlockKind::FootnoteDefinition(definition) => &mut definition.blocks,
            BlockKind::Aligned(aligned) => &mut aligned.blocks,
            BlockKind::Details(details) => &mut details.blocks,
            BlockKind::Summary(blocks) => blocks,
            BlockKind::Heading(_)
            | BlockKind::Paragraph(_)
            | BlockKind::Table(_)
            | BlockKind::CodeBlock(_)
            | BlockKind::Mermaid(_)
            | BlockKind::ThematicBreak
            | BlockKind::Math(_)
            | BlockKind::Metadata(_)
            | BlockKind::Tree(_)
            | BlockKind::Chart(_)
            | BlockKind::Action(_)
            | BlockKind::Unknown(_) => &mut [],
        }
    }
}

/// The kinds of block a Markdown document is made of.
#[derive(Debug, Clone, PartialEq)]
pub enum BlockKind {
    /// An ATX or setext heading.
    Heading(Heading),
    /// A paragraph of inline content.
    Paragraph(Vec<Inline>),
    /// A bullet or ordered list. Its items are [`BlockKind::ListItem`] blocks.
    List(List),
    /// One item of a list. Only ever appears as a child of [`BlockKind::List`].
    ListItem(ListItem),
    /// A GFM pipe table.
    Table(Table),
    /// A block quote, possibly a GFM alert (`> [!NOTE]`).
    BlockQuote(BlockQuote),
    /// A fenced or indented code block (except Mermaid diagrams).
    CodeBlock(CodeBlock),
    /// A fenced code block whose language is `mermaid`.
    Mermaid(MermaidDiagram),
    /// A thematic break (`---`, `***`, `___`).
    ThematicBreak,
    /// Blocks inside an HTML element that aligns them
    /// (`<div align="center">`, `<center>`).
    Aligned(Aligned),
    /// An HTML `<details>` element, whose content can be folded away.
    Details(Details),
    /// The `<summary>` of a `<details>` element: what shows when it is folded.
    /// Only ever appears as the first child of [`BlockKind::Details`].
    Summary(Vec<Block>),
    /// The definition of a footnote (`[^label]: ...`).
    FootnoteDefinition(FootnoteDefinition),
    /// A display math block: a paragraph consisting only of `$$ ... $$`.
    /// The string is the TeX source without the delimiters.
    Math(String),
    /// A front-matter metadata block at the start of the document.
    Metadata(Metadata),
    // The kinds below are only made by [`crate::page`].
    /// A folder with what is in it.
    Tree(Tree),
    /// A bar or line chart.
    Chart(Chart),
    /// A button.
    Action(Action),
    /// A block of a page that is not known, by the name of its type.
    Unknown(String),
}

/// A folder tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    pub root: TreeNode,
}

/// A file or folder of a [`Tree`].
#[derive(Debug, Clone, PartialEq)]
pub struct TreeNode {
    pub name: String,
    /// What is said about it, empty for nothing.
    pub note: Vec<Inline>,
    /// What is in a folder; `None` for a file.
    pub children: Option<Vec<TreeNode>>,
}

/// How the values of a [`Chart`] are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartKind {
    Bar,
    Line,
}

/// A chart of one or more series of numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub kind: ChartKind,
    pub title: Option<String>,
    /// The unit of all values.
    pub unit: Option<String>,
    /// The names of the places along the horizontal axis.
    pub labels: Vec<String>,
    pub series: Vec<ChartSeries>,
}

/// The values of one thing at every label of a [`Chart`].
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSeries {
    pub name: String,
    /// One value for each label. One that is not finite is missing.
    pub values: Vec<f64>,
}

/// A button that asks the host of the document to do something.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Action {
    /// The text of the button.
    pub label: String,
    /// What the host does.
    pub method: String,
    /// The parameters of the method as JSON. Only the host reads them.
    pub params: String,
    /// The question the host asks before it does it.
    pub confirm: Option<String>,
}

/// A heading with its level, anchor and inline content.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    /// Heading level, 1 to 6.
    pub level: u8,
    /// The id given explicitly with heading attributes (`# Title {#id}`).
    pub explicit_id: Option<String>,
    /// The anchor that in-document links (`#anchor`) resolve to: the explicit
    /// id when present, otherwise a GitHub-style slug of the heading text,
    /// made unique within the document (`title`, `title-1`, `title-2`, ...).
    pub anchor: String,
    /// Classes given with heading attributes (`# Title {.class}`).
    pub classes: Vec<String>,
    /// The inline content of the heading.
    pub content: Vec<Inline>,
}

/// A bullet or ordered list.
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    /// `Some(n)` for an ordered list starting at `n`, `None` for a bullet list.
    pub start: Option<u64>,
    /// A tight list has no blank lines between items and is rendered without
    /// paragraph spacing; a loose list is rendered with it.
    pub tight: bool,
    /// The items, each a block of kind [`BlockKind::ListItem`].
    pub items: Vec<Block>,
}

impl List {
    /// Whether the list is ordered (numbered).
    #[cfg(test)]
    pub(crate) fn is_ordered(&self) -> bool {
        self.start.is_some()
    }
}

/// One item of a list.
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// `Some(checked)` when the item starts with a task marker (`[ ]`/`[x]`).
    pub task: Option<bool>,
    /// The content of the item. In a tight list the item text is still
    /// delivered as a [`BlockKind::Paragraph`].
    pub blocks: Vec<Block>,
}

/// Horizontal alignment of a table column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Alignment {
    /// No alignment given (`---`).
    #[default]
    None,
    /// Left aligned (`:---`).
    Left,
    /// Centred (`:---:`).
    Center,
    /// Right aligned (`---:`).
    Right,
}

/// A GFM table or an HTML `<table>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// Alignment of each column; its length is the column count.
    pub alignments: Vec<Alignment>,
    /// The header row. Without cells in an HTML table that has none.
    pub header: TableRow,
    /// The body rows.
    pub rows: Vec<TableRow>,
    /// The rows under the body that sum it up.
    pub footer: Vec<TableRow>,
}

impl Table {
    /// Number of columns in the table.
    #[cfg(test)]
    pub(crate) fn column_count(&self) -> usize {
        self.alignments.len()
    }
}

/// One row of a table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableRow {
    /// The cells of the row, one per column unless a cell spans several.
    pub cells: Vec<TableCell>,
    /// Where the row sits in the source.
    pub span: SourceSpan,
}

/// One cell of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    /// The inline content of the cell.
    pub content: Vec<Inline>,
    /// The content of a cell of an HTML table that is more than a line of
    /// text; `content` is empty then.
    pub blocks: Vec<Block>,
    /// The alignment of this cell alone, given with HTML.
    pub alignment: Alignment,
    /// Whether it is the header of a row or column (`<th>`). The cells of the
    /// header row are headers without it.
    pub header: bool,
    /// How many columns the cell takes, at least 1.
    pub col_span: usize,
    /// How many rows the cell takes, at least 1.
    pub row_span: usize,
    /// Where the cell sits in the source.
    pub span: SourceSpan,
}

impl Default for TableCell {
    fn default() -> Self {
        Self {
            content: Vec::new(),
            blocks: Vec::new(),
            alignment: Alignment::None,
            header: false,
            col_span: 1,
            row_span: 1,
            span: SourceSpan::default(),
        }
    }
}

/// A cell of a table with its place in the grid, from [`place_cells`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedCell<'a> {
    /// Index of the first row of the cell.
    pub row: usize,
    /// Index of the first column of the cell.
    pub column: usize,
    /// How many columns are the cell's.
    pub col_span: usize,
    /// The cell itself. Its `row_span` can reach under the last row.
    pub cell: &'a TableCell,
}

/// Finds the column of every cell of `rows`: the first one that no cell before
/// it and none from a row above takes. No two cells overlap.
pub fn place_cells<'a>(
    rows: impl IntoIterator<Item = &'a TableRow>,
) -> Vec<PlacedCell<'a>> {
    let mut placed = Vec::new();
    // For every column, how many rows from the current one on are taken.
    let mut taken: Vec<usize> = Vec::new();
    for (row, cells) in rows.into_iter().enumerate() {
        let mut column = 0;
        for cell in &cells.cells {
            while taken.get(column).is_some_and(|rows| *rows > 0) {
                column += 1;
            }
            let free = taken[column.min(taken.len())..]
                .iter()
                .position(|rows| *rows > 0)
                .unwrap_or(usize::MAX);
            let col_span = cell.col_span.clamp(1, free);
            let end = column + col_span;
            if taken.len() < end {
                taken.resize(end, 0);
            }
            taken[column..end].fill(cell.row_span.max(1));
            placed.push(PlacedCell {
                row,
                column,
                col_span,
                cell,
            });
            column = end;
        }
        for rows in &mut taken {
            *rows = rows.saturating_sub(1);
        }
    }
    placed
}

/// The kind of a GFM alert block quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertKind {
    /// `> [!NOTE]`
    Note,
    /// `> [!TIP]`
    Tip,
    /// `> [!IMPORTANT]`
    Important,
    /// `> [!WARNING]`
    Warning,
    /// `> [!CAUTION]`
    Caution,
}

impl AlertKind {
    /// The conventional title of the alert, e.g. `"Note"`.
    pub fn title(self) -> &'static str {
        match self {
            AlertKind::Note => "Note",
            AlertKind::Tip => "Tip",
            AlertKind::Important => "Important",
            AlertKind::Warning => "Warning",
            AlertKind::Caution => "Caution",
        }
    }
}

/// A block quote.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockQuote {
    /// The alert kind when the quote is a GFM alert, otherwise `None`.
    pub alert: Option<AlertKind>,
    /// The quoted content. The `[!NOTE]` marker line is not part of it.
    pub blocks: Vec<Block>,
}

/// A fenced or indented code block.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeBlock {
    /// `true` for a fenced block, `false` for an indented one.
    pub fenced: bool,
    /// The language tag: the first word of the info string, or the extension
    /// of the file name when there is none.
    pub language: Option<String>,
    /// The name of the file the code is from (`[src/main.ts]`).
    pub file_name: Option<String>,
    /// The lines to highlight (`{1-3,7}`), counted from 1. They can lie
    /// outside the code.
    pub highlighted: Vec<RangeInclusive<usize>>,
    /// The rest of the info string after the language tag, trimmed.
    pub attributes: String,
    /// The complete text of the block, with `\n` line endings preserved as
    /// delivered by the parser (including the final newline, if any).
    pub text: String,
}

/// A Mermaid diagram: a fenced code block tagged `mermaid`.
#[derive(Debug, Clone, PartialEq)]
pub struct MermaidDiagram {
    /// The diagram source, i.e. the content of the code block.
    pub source: String,
    /// The rest of the info string after the `mermaid` tag, trimmed.
    pub attributes: String,
}

/// The definition of a footnote.
#[derive(Debug, Clone, PartialEq)]
pub struct FootnoteDefinition {
    /// The label used to reference the footnote (`[^label]`).
    pub label: String,
    /// The content of the footnote.
    pub blocks: Vec<Block>,
}

/// Blocks with a horizontal alignment.
#[derive(Debug, Clone, PartialEq)]
pub struct Aligned {
    /// The alignment, never [`Alignment::None`].
    pub alignment: Alignment,
    /// The aligned content.
    pub blocks: Vec<Block>,
}

/// An HTML `<details>` element.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    /// Whether it starts unfolded (`<details open>`).
    pub open: bool,
    /// The [`BlockKind::Summary`], if there is one, and the content that is
    /// folded away.
    pub blocks: Vec<Block>,
}

impl Details {
    /// The content of the summary and the content that is folded away.
    pub fn parts(&self) -> (&[Block], &[Block]) {
        match self.blocks.split_first() {
            Some((
                Block {
                    kind: BlockKind::Summary(summary),
                    ..
                },
                content,
            )) => (summary, content),
            _ => (&[], &self.blocks),
        }
    }
}

/// The syntax of a front-matter block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetadataKind {
    /// Delimited by `---`, conventionally YAML.
    Yaml,
    /// Delimited by `+++`, conventionally TOML.
    Toml,
}

/// A front-matter metadata block.
#[derive(Debug, Clone, PartialEq)]
pub struct Metadata {
    /// Which delimiter style was used.
    pub kind: MetadataKind,
    /// The raw text between the delimiters.
    pub text: String,
    /// The top-level keys with their values. Empty when the text cannot be
    /// read as a list of them.
    pub entries: Vec<MetadataEntry>,
}

/// A top-level key of front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataEntry {
    pub key: String,
    pub value: MetadataValue,
}

/// The value of a front-matter key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetadataValue {
    /// A plain value, without quotes.
    Text(String),
    /// A list or map on one line, as it is written.
    Code(String),
    /// A value over several lines with a structure of its own, as it is
    /// written.
    Nested(String),
}

/// An inline element.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    /// Plain text. Adjacent text runs are merged.
    Text(String),
    /// Emphasised (usually italic) content.
    Emphasis(Vec<Inline>),
    /// Strongly emphasised (usually bold) content.
    Strong(Vec<Inline>),
    /// Struck-through content.
    Strikethrough(Vec<Inline>),
    /// Content with a look that only HTML can give it.
    Styled(TextStyle, Vec<Inline>),
    /// An inline code span.
    Code(String),
    /// A link. Reference-style links arrive resolved.
    Link(Link),
    /// An image.
    Image(Image),
    /// A reference to a footnote, carrying its label.
    FootnoteReference(String),
    /// A line ending inside a paragraph that renders as a space.
    SoftBreak,
    /// An explicit line break.
    HardBreak,
    /// Inline math (`$...$`) or display math inside a paragraph (`$$...$$`).
    Math {
        /// `true` for `$$...$$`, `false` for `$...$`.
        display: bool,
        /// The TeX source without the delimiters.
        source: String,
    },
}

/// The look of [`Inline::Styled`] content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextStyle {
    /// `<ins>` and `<u>`.
    Underline,
    /// `<mark>`.
    Highlight,
    /// `<small>`, `<sub>` and `<sup>`.
    Small,
}

/// The width or height given to an HTML `<img>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    /// A length in pixels.
    Pixels(f32),
    /// A percentage of the space there is.
    Percent(f32),
}

/// A link with its destination and content.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// The destination URL exactly as resolved by the parser. E-mail
    /// autolinks are given the `mailto:` scheme. Use
    /// [`crate::classify_link`] to decide how to open it.
    pub destination: String,
    /// The link title, if one was given.
    pub title: Option<String>,
    /// The inline content shown for the link.
    pub content: Vec<Inline>,
    /// `true` when the link was written as an autolink (`<https://...>`) or as
    /// a bare address.
    pub autolink: bool,
}

/// An image.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// The image URL exactly as resolved by the parser.
    pub destination: String,
    /// The image title, if one was given.
    pub title: Option<String>,
    /// The alternative text, flattened to plain text.
    pub alt: String,
    /// The width given with an HTML `<img>`.
    pub width: Option<Length>,
    /// The height given with an HTML `<img>`.
    pub height: Option<Length>,
}

/// Flattens inline content to plain text.
///
/// Formatting is dropped, code spans and math contribute their source, images
/// their alt text, soft breaks become a space and hard breaks a newline.
/// Footnote references contribute nothing. Useful for heading text,
/// alt text and accessibility names.
pub(crate) fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    push_plain_text(inlines, &mut out);
    out
}

fn push_plain_text(inlines: &[Inline], out: &mut String) {
    // Recursion depth is bounded by the parser's nesting cap.
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Styled(_, children) => push_plain_text(children, out),
            Inline::Link(link) => push_plain_text(&link.content, out),
            Inline::Image(image) => out.push_str(&image.alt),
            Inline::Math { source, .. } => out.push_str(source),
            Inline::SoftBreak => out.push(' '),
            Inline::HardBreak => out.push('\n'),
            Inline::FootnoteReference(_) => {}
        }
    }
}

/// Whether there is an image anywhere in the inlines.
pub(crate) fn has_image(inlines: &[Inline]) -> bool {
    // Recursion depth is bounded by the nesting cap.
    inlines.iter().any(|inline| match inline {
        Inline::Image(_) => true,
        Inline::Emphasis(children)
        | Inline::Strong(children)
        | Inline::Strikethrough(children)
        | Inline::Styled(_, children) => has_image(children),
        Inline::Link(link) => has_image(&link.content),
        _ => false,
    })
}

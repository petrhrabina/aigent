//! A block model for CommonMark and GitHub Flavored Markdown.
//!
//! [`parse`] turns Markdown source into a [`Document`]: a tree of [`Block`]s
//! (headings, paragraphs, lists, tables, quotes, code, Mermaid diagrams, ...)
//! whose leaves hold [`Inline`] content. Every block records where it came
//! from in the source ([`SourceSpan`]), so a preview can scroll to the block
//! for an editor line and back.
//!
//! HTML in the document becomes the same blocks and inlines as Markdown
//! syntax does, as far as the model has a place for it.
//!
//! The crate is a pure library: no UI, no I/O.

mod autolink;
mod code_info;
mod front_matter;
mod html;
mod link;
mod model;
mod page;
mod parser;
mod slug;

#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};

pub use link::{LinkTarget, classify_link};
pub(crate) use model::plain_text;
pub use model::{
    Action, AlertKind, Aligned, Alignment, Block, BlockKind, BlockQuote, Chart,
    ChartKind, ChartSeries, CodeBlock, Details, FootnoteDefinition, Heading, Image,
    Inline, Length, Link, List, ListItem, MermaidDiagram, Metadata, MetadataEntry,
    MetadataKind, MetadataValue, PlacedCell, SourceSpan, Table, TableCell, TableRow,
    TextStyle, Tree, TreeNode, place_cells,
};

pub use page::{PageBlock, PageCell, PageItem, PageNode, PageTable, page};

use parser::LineIndex;

/// Index path to a block: the first element indexes [`Document::blocks`], each
/// following element indexes [`Block::children`] of the block before it.
pub type BlockPath = Vec<usize>;

/// A parsed Markdown document.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Document {
    /// The top-level blocks in document order.
    pub blocks: Vec<Block>,
    line_count: usize,
    /// The ids and names of HTML elements with the line each is on.
    html_anchors: Vec<(String, usize)>,
}

/// A heading as listed by [`Document::outline`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineEntry {
    /// Heading level, 1 to 6.
    pub level: u8,
    /// The heading text without formatting.
    pub text: String,
    /// The anchor of the heading (see [`Heading::anchor`]).
    pub anchor: String,
    /// 0-based source line of the heading.
    pub line: usize,
    /// Path of the heading block in the document.
    pub path: BlockPath,
}

/// A block visited by [`Document::walk`].
#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntry<'a> {
    /// Path of the block in the document.
    pub path: BlockPath,
    /// The block itself.
    pub block: &'a Block,
}

impl BlockEntry<'_> {
    /// Nesting depth of the block: 0 for top-level blocks.
    pub fn depth(&self) -> usize {
        self.path.len().saturating_sub(1)
    }

    /// The 0-based inclusive line range `(start_line, end_line)` of the block.
    #[cfg(test)]
    pub(crate) fn line_range(&self) -> (usize, usize) {
        (self.block.span.start_line, self.block.span.end_line)
    }
}

/// Parses Markdown `source` into a [`Document`].
///
/// Enabled syntax: CommonMark plus tables, footnotes, strikethrough, task
/// lists, bare web and e-mail addresses as links, heading attributes, GFM alerts, math (`$...$`, `$$...$$`) and
/// YAML/TOML front matter. HTML elements become the blocks and inlines that
/// Markdown syntax gives, or [`BlockKind::Aligned`], [`BlockKind::Details`] and
/// [`Inline::Styled`]; comments, scripts and styles are left out, and a tag
/// that HTML does not have stays as text.
///
/// Never panics: should the underlying parser fail on some input, the failure
/// is logged and the whole source is returned as a single paragraph of plain
/// text, so the caller always has something to show.
pub fn parse(source: &str) -> Document {
    let (mut blocks, html_anchors, line_count) = parse_blocks(source);
    autolink::link_blocks(&mut blocks);
    slug::assign_anchors(&mut blocks);
    Document {
        blocks,
        line_count,
        html_anchors,
    }
}

/// The blocks of [`parse`] before bare addresses are links and headings have
/// anchors, the ids of HTML elements with their lines, and the number of lines.
fn parse_blocks(source: &str) -> (Vec<Block>, Vec<(String, usize)>, usize) {
    let lines = LineIndex::new(source);
    let line_count = lines.line_count(source.len());
    match catch_unwind(AssertUnwindSafe(|| parser::build(source, &lines))) {
        Ok((blocks, html_anchors)) => (blocks, html_anchors, line_count),
        Err(panic) => {
            let message = panic
                .downcast_ref::<&str>()
                .map(|message| message.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            tracing::error!(
                source_len = source.len(),
                "markdown parser panicked, showing source as plain text: {message}"
            );
            (fallback_blocks(source, line_count), Vec::new(), line_count)
        }
    }
}

/// The document shown when parsing failed: the source as one plain paragraph.
fn fallback_blocks(source: &str, line_count: usize) -> Vec<Block> {
    if source.trim().is_empty() {
        return Vec::new();
    }
    vec![Block {
        kind: BlockKind::Paragraph(vec![Inline::Text(source.to_string())]),
        span: SourceSpan {
            start: 0,
            end: source.len(),
            start_line: 0,
            end_line: line_count.saturating_sub(1),
        },
    }]
}

impl Document {
    /// Whether the document has no blocks.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Number of lines in the source the document was parsed from. A trailing
    /// newline does not count as an extra line; empty source has one line.
    pub fn line_count(&self) -> usize {
        self.line_count
    }

    /// The block at `path`, if the path is valid.
    pub fn block(&self, path: &[usize]) -> Option<&Block> {
        let (first, rest) = path.split_first()?;
        let mut block = self.blocks.get(*first)?;
        for index in rest {
            block = block.children().get(*index)?;
        }
        Some(block)
    }

    /// Iterates over all blocks depth-first in document order (a container
    /// comes before its children), with the path of each block.
    pub fn walk(&self) -> Walk<'_> {
        Walk {
            stack: vec![(&self.blocks, 0)],
        }
    }

    /// The path of the innermost block whose line range contains the 0-based
    /// `line`, or `None` when the line is blank space between blocks or past
    /// the end of the document.
    #[cfg(test)]
    pub(crate) fn block_at_line(&self, line: usize) -> Option<BlockPath> {
        let mut path = BlockPath::new();
        let mut blocks: &[Block] = &self.blocks;
        while let Some(index) = blocks
            .iter()
            .position(|block| block.span.contains_line(line))
        {
            path.push(index);
            blocks = blocks[index].children();
        }
        (!path.is_empty()).then_some(path)
    }

    /// Like [`Document::block_at_line`], but always finds a block in a
    /// non-empty document: for a line between blocks it returns the closest
    /// block that starts before the line, and for a line before the first
    /// block the first block. Meant for scroll synchronisation.
    pub fn nearest_block_at_line(&self, line: usize) -> Option<BlockPath> {
        if self.blocks.is_empty() {
            return None;
        }
        let mut path = BlockPath::new();
        let mut blocks: &[Block] = &self.blocks;
        while let Some(index) = blocks
            .iter()
            .rposition(|block| block.span.start_line <= line)
        {
            path.push(index);
            if !blocks[index].span.contains_line(line) {
                break;
            }
            blocks = blocks[index].children();
        }
        if path.is_empty() {
            path.push(0);
        }
        Some(path)
    }

    /// The headings of the document in order, for an outline or table of
    /// contents. Headings nested in quotes and lists are included.
    pub fn outline(&self) -> Vec<OutlineEntry> {
        self.walk()
            .filter_map(|entry| match &entry.block.kind {
                BlockKind::Heading(heading) => Some(OutlineEntry {
                    level: heading.level,
                    text: plain_text(&heading.content),
                    anchor: heading.anchor.clone(),
                    line: entry.block.span.start_line,
                    path: entry.path,
                }),
                _ => None,
            })
            .collect()
    }

    /// The path of the innermost block at the 0-based `line`, or of the first
    /// one after it: what an anchor written on that line stands in front of.
    fn block_from_line(&self, line: usize) -> Option<BlockPath> {
        let mut path = BlockPath::new();
        let mut blocks: &[Block] = &self.blocks;
        while let Some(index) =
            blocks.iter().position(|block| block.span.end_line >= line)
        {
            path.push(index);
            if blocks[index].span.start_line >= line {
                break;
            }
            blocks = blocks[index].children();
        }
        (!path.is_empty()).then_some(path)
    }

    /// Finds the heading an in-document link points at, or the block at an
    /// HTML element with that `id` or `name`.
    ///
    /// `fragment` is the link fragment without `#`, percent-decoded (as given
    /// by [`LinkTarget::Anchor`]). Matching is exact first, then
    /// case-insensitive.
    pub fn resolve_anchor(&self, fragment: &str) -> Option<BlockPath> {
        let headings = || {
            self.walk().filter_map(|entry| match &entry.block.kind {
                BlockKind::Heading(heading) => Some((entry.path, &heading.anchor)),
                _ => None,
            })
        };
        let exact = headings()
            .find(|(_, anchor)| anchor.as_str() == fragment)
            .map(|(path, _)| path);
        exact
            .or_else(|| {
                let (_, line) =
                    self.html_anchors.iter().find(|(id, _)| id == fragment)?;
                self.block_from_line(*line)
            })
            .or_else(|| {
                let lowered = fragment.to_lowercase();
                headings()
                    .find(|(_, anchor)| anchor.to_lowercase() == lowered)
                    .map(|(path, _)| path)
            })
    }

    /// Finds the definition of the footnote with the given label.
    pub fn footnote_definition(&self, label: &str) -> Option<BlockPath> {
        self.walk()
            .find(|entry| {
                matches!(
                    &entry.block.kind,
                    BlockKind::FootnoteDefinition(definition)
                        if definition.label == label
                )
            })
            .map(|entry| entry.path)
    }
}

/// Depth-first iterator over the blocks of a [`Document`], created by
/// [`Document::walk`].
#[derive(Debug, Clone)]
pub struct Walk<'a> {
    /// For each open level: its blocks and the index of the next one.
    stack: Vec<(&'a [Block], usize)>,
}

impl<'a> Iterator for Walk<'a> {
    type Item = BlockEntry<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (blocks, next) = self.stack.last_mut()?;
            let Some(block) = blocks.get(*next) else {
                self.stack.pop();
                continue;
            };
            *next += 1;
            let path = self.stack.iter().map(|(_, next)| next - 1).collect();
            self.stack.push((block.children(), 0));
            return Some(BlockEntry { path, block });
        }
    }
}

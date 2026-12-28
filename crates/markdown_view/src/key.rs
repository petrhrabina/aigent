//! Stable identity of blocks across document versions, and footnote numbers.
//!
//! While the user types in the source, the document is re-parsed and almost
//! all blocks come back unchanged, only at other positions. A [`BlockKey`]
//! identifies a block by its content alone, so the views of unchanged blocks
//! can be kept and only the edited block is rebuilt.

use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};

use markdown::{Block, BlockKind, Document, Inline, Length, Table, TreeNode};

/// Identity of a block among its siblings.
///
/// Two blocks have the same key when they have the same kind and content
/// (source positions are ignored) and are the same occurrence of that content
/// among their siblings: the first of three identical paragraphs has
/// occurrence 0, the second 1 and so on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BlockKey {
    /// Hash of the kind and content of the block.
    pub content: u64,
    /// Index of the block among the siblings with the same content hash.
    pub occurrence: u32,
}

/// The numbers footnotes are shown with.
///
/// Footnotes are numbered from 1 in the order in which they are first
/// referenced; definitions that are never referenced get the following
/// numbers in document order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FootnoteNumbers {
    numbers: HashMap<String, usize>,
}

impl FootnoteNumbers {
    /// Numbers the footnotes of `document`.
    pub fn collect(document: &Document) -> Self {
        let mut numbers = HashMap::new();
        let mut defined: Vec<&str> = Vec::new();
        let mut referenced: Vec<&str> = Vec::new();
        for entry in document.walk() {
            if let BlockKind::FootnoteDefinition(definition) = &entry.block.kind {
                defined.push(&definition.label);
            }
            for_each_inline(entry.block, &mut |inline| {
                if let Inline::FootnoteReference(label) = inline {
                    referenced.push(label);
                }
            });
        }
        // A reference without a definition is not a footnote: it is shown as
        // written and gets no number.
        for label in referenced {
            if defined.contains(&label) && !numbers.contains_key(label) {
                numbers.insert(label.to_string(), numbers.len() + 1);
            }
        }
        for label in defined {
            if !numbers.contains_key(label) {
                numbers.insert(label.to_string(), numbers.len() + 1);
            }
        }
        Self { numbers }
    }

    /// The number of the footnote with the given label, if it is defined.
    pub fn number(&self, label: &str) -> Option<usize> {
        self.numbers.get(label).copied()
    }

    /// Number of footnotes.
    pub fn len(&self) -> usize {
        self.numbers.len()
    }

    /// Whether the document has no footnotes.
    pub fn is_empty(&self) -> bool {
        self.numbers.is_empty()
    }
}

/// Calls `f` for every inline directly owned by `block` (not by its child
/// blocks), including inlines nested in emphasis, links and so on, and all of
/// those in the cells of a table.
pub(crate) fn for_each_inline<'a>(block: &'a Block, f: &mut impl FnMut(&'a Inline)) {
    match &block.kind {
        BlockKind::Heading(heading) => walk_inlines(&heading.content, f),
        BlockKind::Paragraph(inlines) => walk_inlines(inlines, f),
        BlockKind::Table(table) => {
            for row in std::iter::once(&table.header)
                .chain(&table.rows)
                .chain(&table.footer)
            {
                for cell in &row.cells {
                    walk_inlines(&cell.content, f);
                    for_each_inline_below(&cell.blocks, f);
                }
            }
        }
        BlockKind::Tree(tree) => for_each_note(&tree.root, f),
        BlockKind::List(_)
        | BlockKind::ListItem(_)
        | BlockKind::BlockQuote(_)
        | BlockKind::CodeBlock(_)
        | BlockKind::Mermaid(_)
        | BlockKind::ThematicBreak
        | BlockKind::FootnoteDefinition(_)
        | BlockKind::Aligned(_)
        | BlockKind::Details(_)
        | BlockKind::Summary(_)
        | BlockKind::Math(_)
        | BlockKind::Metadata(_)
        | BlockKind::Chart(_)
        | BlockKind::Action(_)
        | BlockKind::Unknown(_) => {}
    }
}

fn for_each_note<'a>(node: &'a TreeNode, f: &mut impl FnMut(&'a Inline)) {
    walk_inlines(&node.note, f);
    for child in node.children.iter().flatten() {
        for_each_note(child, f);
    }
}

/// Like [`for_each_inline`] for `blocks` and all blocks inside them.
fn for_each_inline_below<'a>(blocks: &'a [Block], f: &mut impl FnMut(&'a Inline)) {
    // Recursion depth is bounded by the parser's nesting cap.
    for block in blocks {
        for_each_inline(block, f);
        for_each_inline_below(block.children(), f);
    }
}

fn walk_inlines<'a>(inlines: &'a [Inline], f: &mut impl FnMut(&'a Inline)) {
    // Recursion depth is bounded by the parser's nesting cap.
    for inline in inlines {
        f(inline);
        match inline {
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Styled(_, children) => walk_inlines(children, f),
            Inline::Link(link) => walk_inlines(&link.content, f),
            Inline::Text(_)
            | Inline::Code(_)
            | Inline::Image(_)
            | Inline::FootnoteReference(_)
            | Inline::SoftBreak
            | Inline::HardBreak
            | Inline::Math { .. } => {}
        }
    }
}

/// The keys of `blocks`, in order.
///
/// The footnote numbers shown inside a block are part of its identity, so a
/// block is rebuilt when one of its footnotes is renumbered.
pub(crate) fn block_keys(
    blocks: &[Block],
    footnotes: &FootnoteNumbers,
) -> Vec<BlockKey> {
    let mut seen: HashMap<u64, u32> = HashMap::with_capacity(blocks.len());
    blocks
        .iter()
        .map(|block| {
            let content = content_hash(block, footnotes);
            let occurrence = seen.entry(content).or_insert(0);
            let key = BlockKey {
                content,
                occurrence: *occurrence,
            };
            *occurrence += 1;
            key
        })
        .collect()
}

/// Hash of the kind and content of `block`, ignoring source positions.
pub(crate) fn content_hash(block: &Block, footnotes: &FootnoteNumbers) -> u64 {
    let mut hasher = DefaultHasher::new();
    hash_block(block, footnotes, &mut hasher);
    hasher.finish()
}

fn hash_blocks(
    blocks: &[Block],
    footnotes: &FootnoteNumbers,
    state: &mut DefaultHasher,
) {
    blocks.len().hash(state);
    for block in blocks {
        hash_block(block, footnotes, state);
    }
}

fn hash_block(
    block: &Block,
    footnotes: &FootnoteNumbers,
    state: &mut DefaultHasher,
) {
    // Recursion depth is bounded by the parser's nesting cap.
    match &block.kind {
        BlockKind::Heading(heading) => {
            0u8.hash(state);
            heading.level.hash(state);
            heading.anchor.hash(state);
            hash_inlines(&heading.content, footnotes, state);
        }
        BlockKind::Paragraph(inlines) => {
            1u8.hash(state);
            hash_inlines(inlines, footnotes, state);
        }
        BlockKind::List(list) => {
            2u8.hash(state);
            list.start.hash(state);
            list.tight.hash(state);
            hash_blocks(&list.items, footnotes, state);
        }
        BlockKind::ListItem(item) => {
            3u8.hash(state);
            item.task.hash(state);
            hash_blocks(&item.blocks, footnotes, state);
        }
        BlockKind::Table(table) => {
            4u8.hash(state);
            hash_table(table, footnotes, state);
        }
        BlockKind::BlockQuote(quote) => {
            5u8.hash(state);
            quote.alert.hash(state);
            hash_blocks(&quote.blocks, footnotes, state);
        }
        BlockKind::CodeBlock(code) => {
            6u8.hash(state);
            code.fenced.hash(state);
            code.language.hash(state);
            code.file_name.hash(state);
            code.highlighted.hash(state);
            code.text.hash(state);
        }
        BlockKind::Mermaid(diagram) => {
            7u8.hash(state);
            diagram.source.hash(state);
        }
        BlockKind::ThematicBreak => 8u8.hash(state),
        BlockKind::Aligned(aligned) => {
            9u8.hash(state);
            aligned.alignment.hash(state);
            hash_blocks(&aligned.blocks, footnotes, state);
        }
        BlockKind::FootnoteDefinition(definition) => {
            10u8.hash(state);
            definition.label.hash(state);
            footnotes.number(&definition.label).hash(state);
            hash_blocks(&definition.blocks, footnotes, state);
        }
        BlockKind::Math(source) => {
            11u8.hash(state);
            source.hash(state);
        }
        BlockKind::Metadata(metadata) => {
            12u8.hash(state);
            metadata.kind.hash(state);
            metadata.text.hash(state);
        }
        BlockKind::Details(details) => {
            13u8.hash(state);
            details.open.hash(state);
            hash_blocks(&details.blocks, footnotes, state);
        }
        BlockKind::Summary(blocks) => {
            14u8.hash(state);
            hash_blocks(blocks, footnotes, state);
        }
        BlockKind::Tree(tree) => {
            15u8.hash(state);
            hash_tree_node(&tree.root, footnotes, state);
        }
        BlockKind::Chart(chart) => {
            16u8.hash(state);
            chart.kind.hash(state);
            (&chart.title, &chart.unit, &chart.labels).hash(state);
            chart.series.len().hash(state);
            for series in &chart.series {
                series.name.hash(state);
                series.values.len().hash(state);
                for value in &series.values {
                    value.to_bits().hash(state);
                }
            }
        }
        BlockKind::Action(action) => {
            17u8.hash(state);
            action.hash(state);
        }
        BlockKind::Unknown(name) => {
            18u8.hash(state);
            name.hash(state);
        }
    }
}

fn hash_tree_node(
    node: &TreeNode,
    footnotes: &FootnoteNumbers,
    state: &mut DefaultHasher,
) {
    node.name.hash(state);
    hash_inlines(&node.note, footnotes, state);
    node.children.as_ref().map(Vec::len).hash(state);
    for child in node.children.iter().flatten() {
        hash_tree_node(child, footnotes, state);
    }
}

fn hash_table(
    table: &Table,
    footnotes: &FootnoteNumbers,
    state: &mut DefaultHasher,
) {
    table.alignments.hash(state);
    (table.rows.len(), table.footer.len()).hash(state);
    for row in std::iter::once(&table.header)
        .chain(&table.rows)
        .chain(&table.footer)
    {
        row.cells.len().hash(state);
        for cell in &row.cells {
            hash_inlines(&cell.content, footnotes, state);
            hash_blocks(&cell.blocks, footnotes, state);
            cell.alignment.hash(state);
            (cell.header, cell.col_span, cell.row_span).hash(state);
        }
    }
}

fn hash_inlines(
    inlines: &[Inline],
    footnotes: &FootnoteNumbers,
    state: &mut DefaultHasher,
) {
    inlines.len().hash(state);
    for inline in inlines {
        match inline {
            Inline::Text(text) => {
                0u8.hash(state);
                text.hash(state);
            }
            Inline::Emphasis(children) => {
                1u8.hash(state);
                hash_inlines(children, footnotes, state);
            }
            Inline::Strong(children) => {
                2u8.hash(state);
                hash_inlines(children, footnotes, state);
            }
            Inline::Strikethrough(children) => {
                3u8.hash(state);
                hash_inlines(children, footnotes, state);
            }
            Inline::Code(code) => {
                4u8.hash(state);
                code.hash(state);
            }
            Inline::Link(link) => {
                5u8.hash(state);
                link.destination.hash(state);
                link.title.hash(state);
                link.autolink.hash(state);
                hash_inlines(&link.content, footnotes, state);
            }
            Inline::Image(image) => {
                6u8.hash(state);
                image.destination.hash(state);
                image.title.hash(state);
                image.alt.hash(state);
                for length in [image.width, image.height] {
                    match length {
                        None => 0u8.hash(state),
                        Some(Length::Pixels(pixels)) => {
                            (1u8, pixels.to_bits()).hash(state)
                        }
                        Some(Length::Percent(percent)) => {
                            (2u8, percent.to_bits()).hash(state)
                        }
                    }
                }
            }
            Inline::FootnoteReference(label) => {
                7u8.hash(state);
                label.hash(state);
                footnotes.number(label).hash(state);
            }
            Inline::SoftBreak => 8u8.hash(state),
            Inline::HardBreak => 9u8.hash(state),
            Inline::Styled(style, children) => {
                10u8.hash(state);
                style.hash(state);
                hash_inlines(children, footnotes, state);
            }
            Inline::Math { display, source } => {
                11u8.hash(state);
                display.hash(state);
                source.hash(state);
            }
        }
    }
}

/// How the keys of two versions of a list of blocks relate.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct KeyDiff {
    /// Indices into the new list of blocks whose views are kept.
    pub kept: Vec<usize>,
    /// Indices into the new list of blocks that need a new view.
    pub added: Vec<usize>,
    /// Indices into the old list of blocks whose views are dropped.
    pub removed: Vec<usize>,
}

/// Compares the keys of two versions of a list of blocks, the way the keyed
/// view list does: a block keeps its view exactly when its key exists in both
/// versions.
#[cfg(test)]
pub(crate) fn diff_keys(old: &[BlockKey], new: &[BlockKey]) -> KeyDiff {
    let old_set: std::collections::HashSet<&BlockKey> = old.iter().collect();
    let new_set: std::collections::HashSet<&BlockKey> = new.iter().collect();
    let mut diff = KeyDiff::default();
    for (index, key) in new.iter().enumerate() {
        if old_set.contains(key) {
            diff.kept.push(index);
        } else {
            diff.added.push(index);
        }
    }
    for (index, key) in old.iter().enumerate() {
        if !new_set.contains(key) {
            diff.removed.push(index);
        }
    }
    diff
}

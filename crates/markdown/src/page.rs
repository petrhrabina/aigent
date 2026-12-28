//! Pages made of components.
//!
//! A page is a tree of blocks whose structure is given as data, with Markdown in the texts:
//! [`page`] makes the same [`Document`] of it that [`crate::parse`] makes of Markdown source. So
//! it is shown by the same views, and headings and links work across its blocks.
//!
//! The blocks have no place in a source file. Their spans count the lines of the texts one after
//! the other, which keeps them in order for scrolling to an anchor.

use crate::{
    Document, autolink,
    model::{
        Action, Alignment, Block, BlockKind, Chart, Details, Inline, List, ListItem,
        SourceSpan, Table, TableCell, TableRow, Tree, TreeNode, has_image,
    },
    parse_blocks, slug,
};

/// How deep blocks, and folders in a tree, are shown.
const MAX_DEPTH: usize = 24;

/// A block of a page.
#[derive(Debug, Clone, PartialEq)]
pub enum PageBlock {
    /// Any Markdown: prose, headings, code, diagrams.
    Markdown(String),
    Table(PageTable),
    List {
        /// The first number of an ordered list, `None` for bullets.
        start: Option<u64>,
        items: Vec<PageItem>,
    },
    /// A folder with what is in it.
    Tree(PageNode),
    /// Blocks that a click on the summary folds and unfolds.
    Details {
        /// Inline Markdown.
        summary: String,
        open: bool,
        blocks: Vec<PageBlock>,
    },
    Chart(Chart),
    Action(Action),
    /// A block this version does not know, by the name of its type.
    Unknown(String),
}

/// A table of a page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageTable {
    /// The alignment of each column. More columns than these are not shown.
    pub alignments: Vec<Alignment>,
    pub header: Option<Vec<PageCell>>,
    pub rows: Vec<Vec<PageCell>>,
    pub footer: Option<Vec<PageCell>>,
}

/// A cell of a [`PageTable`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageCell {
    /// Inline Markdown.
    pub text: String,
    /// How many columns the cell takes; 0 counts as 1.
    pub col_span: usize,
    /// The alignment of this cell alone.
    pub alignment: Alignment,
}

/// An item of a list of a page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageItem {
    /// Inline Markdown.
    pub text: String,
    /// What is under the text.
    pub blocks: Vec<PageBlock>,
}

/// A file or folder of a [`PageBlock::Tree`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageNode {
    /// Plain text.
    pub name: String,
    /// Inline Markdown.
    pub note: Option<String>,
    /// What is in a folder; `None` for a file.
    pub children: Option<Vec<PageNode>>,
}

/// Makes the document that shows `blocks`.
pub fn page(blocks: &[PageBlock]) -> Document {
    let mut builder = Builder::default();
    let mut blocks = builder.blocks(blocks, 0);
    slug::assign_anchors(&mut blocks);
    Document {
        blocks,
        line_count: builder.line.max(1),
        html_anchors: builder.anchors,
    }
}

#[derive(Default)]
struct Builder {
    /// The line and offset after the texts so far.
    line: usize,
    offset: usize,
    anchors: Vec<(String, usize)>,
}

impl Builder {
    fn blocks(&mut self, blocks: &[PageBlock], depth: usize) -> Vec<Block> {
        blocks
            .iter()
            .flat_map(|block| self.block(block, depth))
            .collect()
    }

    fn block(&mut self, block: &PageBlock, depth: usize) -> Vec<Block> {
        if let PageBlock::Markdown(text) = block {
            return self.markdown(text);
        }
        let start = (self.line, self.offset);
        let kind = if depth >= MAX_DEPTH {
            tracing::warn!("a page has blocks nested too deep to be shown");
            BlockKind::Unknown("\u{2026}".to_string())
        } else {
            self.component(block, depth)
        };
        // A line of its own, also for what has no text.
        self.line += 1;
        self.offset += 1;
        vec![Block {
            kind,
            span: SourceSpan {
                start: start.1,
                end: self.offset,
                start_line: start.0,
                end_line: self.line - 1,
            },
        }]
    }

    fn component(&mut self, block: &PageBlock, depth: usize) -> BlockKind {
        match block {
            // Has no span of its own, see `block`.
            PageBlock::Markdown(_) => BlockKind::Paragraph(Vec::new()),
            PageBlock::Table(table) => BlockKind::Table(self.table(table)),
            PageBlock::List { start, items } => BlockKind::List(List {
                start: *start,
                tight: true,
                items: items.iter().map(|item| self.item(item, depth)).collect(),
            }),
            PageBlock::Tree(root) => BlockKind::Tree(Tree {
                root: tree_node(root, 0),
            }),
            PageBlock::Details {
                summary,
                open,
                blocks,
            } => {
                let summary = self.here(BlockKind::Paragraph(inline(summary)));
                let mut content = vec![self.here(BlockKind::Summary(vec![summary]))];
                content.extend(self.blocks(blocks, depth + 1));
                BlockKind::Details(Details {
                    open: *open,
                    blocks: content,
                })
            }
            PageBlock::Chart(chart) => BlockKind::Chart(chart.clone()),
            PageBlock::Action(action) => BlockKind::Action(action.clone()),
            PageBlock::Unknown(name) => BlockKind::Unknown(name.clone()),
        }
    }

    /// The blocks of Markdown source, moved to where its text is in the page.
    fn markdown(&mut self, text: &str) -> Vec<Block> {
        let (mut blocks, anchors, lines) = parse_blocks(text);
        autolink::link_blocks(&mut blocks);
        for block in &mut blocks {
            block.move_by(self.offset, self.line);
        }
        let line = self.line;
        self.anchors
            .extend(anchors.into_iter().map(|(id, at)| (id, at + line)));
        self.line += lines;
        self.offset += text.len() + 1;
        blocks
    }

    /// A block at the current line.
    fn here(&self, kind: BlockKind) -> Block {
        Block {
            kind,
            span: SourceSpan {
                start: self.offset,
                end: self.offset,
                start_line: self.line,
                end_line: self.line,
            },
        }
    }

    fn item(&mut self, item: &PageItem, depth: usize) -> Block {
        let mut block = self.here(BlockKind::ThematicBreak);
        let mut blocks = vec![self.here(BlockKind::Paragraph(inline(&item.text)))];
        self.line += 1;
        self.offset += 1;
        blocks.extend(self.blocks(&item.blocks, depth + 1));
        block.kind = BlockKind::ListItem(ListItem { task: None, blocks });
        block.span.end = self.offset;
        block.span.end_line = self.line - 1;
        block
    }

    fn table(&self, table: &PageTable) -> Table {
        let row = |cells: &Vec<PageCell>| TableRow {
            cells: cells.iter().map(|cell| self.cell(cell)).collect(),
            ..TableRow::default()
        };
        Table {
            alignments: table.alignments.clone(),
            header: table.header.as_ref().map(row).unwrap_or_default(),
            rows: table.rows.iter().map(row).collect(),
            footer: table.footer.iter().map(row).collect(),
        }
    }

    fn cell(&self, cell: &PageCell) -> TableCell {
        let content = inline(&cell.text);
        // A line of text has no place for a picture.
        let (content, blocks) = if has_image(&content) {
            (Vec::new(), vec![self.here(BlockKind::Paragraph(content))])
        } else {
            (content, Vec::new())
        };
        TableCell {
            content,
            blocks,
            alignment: cell.alignment,
            col_span: cell.col_span.max(1),
            ..TableCell::default()
        }
    }
}

fn tree_node(node: &PageNode, depth: usize) -> TreeNode {
    let children = node.children.as_ref().map(|children| {
        if depth >= MAX_DEPTH {
            tracing::warn!("a folder tree is too deep to be shown whole");
            return Vec::new();
        }
        children
            .iter()
            .map(|child| tree_node(child, depth + 1))
            .collect()
    });
    TreeNode {
        name: node.name.clone(),
        note: node.note.as_deref().map(inline).unwrap_or_default(),
        children,
    }
}

/// The inlines of `text`, which is a line whatever it starts with: `# 1` is no heading here.
fn inline(text: &str) -> Vec<Inline> {
    // Nothing that starts a block follows a full stop, and formatting can.
    const START: &str = ".";
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return Vec::new();
    }
    let (mut blocks, ..) = parse_blocks(&format!("{START}{line}"));
    let mut inlines = match blocks.pop().map(|block| block.kind) {
        Some(BlockKind::Paragraph(inlines)) if blocks.is_empty() => inlines,
        _ => {
            tracing::debug!(line, "a line of a page is not read as one");
            return vec![Inline::Text(line)];
        }
    };
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        *first = first.strip_prefix(START).unwrap_or(first).to_string();
        if first.is_empty() {
            inlines.remove(0);
        }
    }
    autolink::link_inlines(&mut inlines);
    inlines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChartKind, plain_text};

    fn text(text: &str) -> PageBlock {
        PageBlock::Markdown(text.to_string())
    }

    fn cell(text: &str) -> PageCell {
        PageCell {
            text: text.to_string(),
            ..PageCell::default()
        }
    }

    #[test]
    fn a_line_stays_a_line() {
        for line in [
            "# a", "- a", "1. a", "> a", "```", "[a]: b", "a\n\nb", "---",
        ] {
            let shown = line.split_whitespace().collect::<Vec<_>>().join(" ");
            assert_eq!(plain_text(&inline(line)), shown, "{line:?}");
        }
        assert!(matches!(
            &inline("**a** b")[..],
            [Inline::Strong(_), Inline::Text(_)]
        ));
        assert!(matches!(&inline("_a_")[..], [Inline::Emphasis(_)]));
        assert!(matches!(&inline("`a`")[..], [Inline::Code(_)]));
        assert!(matches!(&inline("[a](/b#c)")[..], [Inline::Link(_)]));
        assert!(matches!(&inline("$x$")[..], [Inline::Math { .. }]));
        assert!(inline(" \n").is_empty());
        assert_eq!(plain_text(&inline(".a")), ".a");
    }

    #[test]
    fn headings_and_anchors_are_those_of_the_whole_page() {
        let page = page(&[
            text("# Ports\n\ntext\n"),
            PageBlock::Details {
                summary: "**More**".into(),
                open: false,
                blocks: vec![text("## Ports\n\n<a name=\"deep\"></a>\n\nlast")],
            },
            PageBlock::Unknown("map".into()),
            text("## End"),
        ]);
        let outline = page.outline();
        let anchors: Vec<_> =
            outline.iter().map(|entry| entry.anchor.as_str()).collect();
        assert_eq!(anchors, ["ports", "ports-1", "end"]);
        assert_eq!(page.resolve_anchor("ports-1"), Some(vec![2, 1]));
        assert_eq!(page.resolve_anchor("deep"), Some(vec![2, 2]));
        let BlockKind::Details(details) = &page.blocks[2].kind else {
            panic!("details: {:?}", page.blocks[2]);
        };
        assert_eq!(details.parts().0.len(), 1);

        // Every block is after the one before it, and inside the one around it.
        fn check(blocks: &[Block], mut line: usize, end: usize) {
            for block in blocks {
                assert!(block.span.start_line >= line, "{:?}", block.span);
                assert!(block.span.end_line <= end, "{:?}", block.span);
                line = block.span.start_line;
                check(block.children(), line, block.span.end_line);
            }
        }
        check(&page.blocks, 0, page.line_count());
        let starts: Vec<_> = page
            .blocks
            .iter()
            .map(|block| block.span.start_line)
            .collect();
        assert!(
            starts.windows(2).all(|pair| pair[0] < pair[1]),
            "{starts:?}"
        );
    }

    #[test]
    fn tables_lists_and_trees() {
        let page = page(&[
            PageBlock::Table(PageTable {
                alignments: vec![Alignment::Left, Alignment::Right],
                header: Some(vec![cell("Name"), cell("Size")]),
                rows: vec![
                    vec![PageCell {
                        col_span: 2,
                        ..cell("**wide**")
                    }],
                    vec![cell("![a](b.png)"), cell("- 1")],
                ],
                footer: Some(vec![cell("Total"), cell("2")]),
            }),
            PageBlock::List {
                start: Some(3),
                items: vec![PageItem {
                    text: "Copy *it*".into(),
                    blocks: vec![PageBlock::List {
                        start: None,
                        items: vec![PageItem {
                            text: "all".into(),
                            blocks: Vec::new(),
                        }],
                    }],
                }],
            },
            PageBlock::Tree(PageNode {
                name: "data".into(),
                note: Some("in `home`".into()),
                children: Some(vec![PageNode {
                    name: "a.sqlite".into(),
                    ..PageNode::default()
                }]),
            }),
        ]);
        let [
            BlockKind::Table(table),
            BlockKind::List(list),
            BlockKind::Tree(tree),
        ] = [
            &page.blocks[0].kind,
            &page.blocks[1].kind,
            &page.blocks[2].kind,
        ]
        else {
            panic!("{:?}", page.blocks);
        };
        assert_eq!(table.rows[0].cells[0].col_span, 2);
        assert_eq!(
            table.rows[1].cells[0].blocks.len(),
            1,
            "a picture is a block"
        );
        assert_eq!(plain_text(&table.rows[1].cells[1].content), "- 1");
        assert_eq!(table.footer.len(), 1);
        assert_eq!(list.start, Some(3));
        assert_eq!(list.items[0].children().len(), 2);
        assert_eq!(tree.root.note.len(), 2);
        let children = tree.root.children.as_ref().unwrap();
        assert!(children[0].children.is_none());
    }

    #[test]
    fn nesting_ends() {
        let mut block = text("deep");
        let mut node = PageNode::default();
        for _ in 0..200 {
            block = PageBlock::Details {
                summary: String::new(),
                open: true,
                blocks: vec![block],
            };
            node = PageNode {
                children: Some(vec![node]),
                ..PageNode::default()
            };
        }
        let chart = Chart {
            kind: ChartKind::Bar,
            title: None,
            unit: None,
            labels: Vec::new(),
            series: Vec::new(),
        };
        let page = page(&[block, PageBlock::Tree(node), PageBlock::Chart(chart)]);
        let deepest = page.walk().map(|entry| entry.depth()).max();
        assert!(
            deepest.is_some_and(|depth| depth <= MAX_DEPTH + 2),
            "{deepest:?}"
        );
        assert_eq!(page.blocks.len(), 3);
    }
}

//! Unit tests for the parser and the document helpers.

use std::time::{Duration, Instant};

use crate::{
    AlertKind, Alignment, Block, BlockKind, Document, Inline, Length, LinkTarget,
    MetadataKind, TextStyle, classify_link, code_info::split_info_string, parse,
    parser, plain_text,
};

fn text(value: &str) -> Inline {
    Inline::Text(value.to_string())
}

fn paragraph(block: &Block) -> &[Inline] {
    match &block.kind {
        BlockKind::Paragraph(inlines) => inlines,
        other => panic!("expected paragraph, got {other:?}"),
    }
}

fn lines(block: &Block) -> (usize, usize) {
    (block.span.start_line, block.span.end_line)
}

/// Checks the structural invariants every parsed document must satisfy.
fn check_invariants(source: &str, document: &Document) {
    fn check(
        source: &str,
        newlines: &[usize],
        blocks: &[Block],
        parent: Option<&Block>,
        depth: usize,
    ) {
        assert!(depth <= parser::MAX_DEPTH, "nesting exceeds the cap");
        for block in blocks {
            let span = block.span;
            assert!(span.start <= span.end, "{span:?}");
            assert!(span.end <= source.len(), "{span:?}");
            assert!(source.is_char_boundary(span.start), "{span:?}");
            assert!(source.is_char_boundary(span.end), "{span:?}");
            assert!(span.start_line <= span.end_line, "{span:?}");
            assert_eq!(
                span.start_line,
                newlines.partition_point(|offset| *offset < span.start),
                "{span:?}"
            );
            if let Some(parent) = parent {
                assert!(
                    matches!(parent.kind, BlockKind::List(_))
                        == matches!(block.kind, BlockKind::ListItem(_)),
                    "list items and only list items live in lists"
                );
            } else {
                assert!(!matches!(block.kind, BlockKind::ListItem(_)));
            }
            check(source, newlines, block.children(), Some(block), depth + 1);
        }
    }
    // Independent of the parser's own line index: offsets of all newlines.
    let newlines: Vec<usize> = source
        .bytes()
        .enumerate()
        .filter(|(_, byte)| *byte == b'\n')
        .map(|(index, _)| index)
        .collect();
    check(source, &newlines, &document.blocks, None, 0);
    let walked = document.walk().count();
    for entry in document.walk() {
        assert!(std::ptr::eq(
            document.block(&entry.path).expect("walk path resolves"),
            entry.block
        ));
    }
    assert!(walked >= document.blocks.len());
}

fn parse_checked(source: &str) -> Document {
    let document = parse(source);
    check_invariants(source, &document);
    document
}

#[test]
fn empty_and_whitespace_input() {
    for source in ["", " ", "\n", "\n\n\n", "   \n\t\n  ", "\r\n\r\n"] {
        let document = parse_checked(source);
        assert!(document.is_empty(), "{source:?}");
        assert!(document.outline().is_empty());
        assert_eq!(document.block_at_line(0), None);
        assert_eq!(document.nearest_block_at_line(0), None);
        assert_eq!(document.walk().count(), 0);
    }
    assert_eq!(parse("").line_count(), 1);
    assert_eq!(parse("a").line_count(), 1);
    assert_eq!(parse("a\n").line_count(), 1);
    assert_eq!(parse("a\nb").line_count(), 2);
    assert_eq!(parse("a\n\n").line_count(), 2);
}

#[test]
fn headings_levels_and_anchors() {
    let source = "# One\n\n## Two *words*\n\n### `code` & more\n\n#### Four\n\n##### Five\n\n###### Six\n\nSetext\n======\n\nSecond\n------\n";
    let document = parse_checked(source);
    let outline = document.outline();
    let summary: Vec<(u8, &str, &str, usize)> = outline
        .iter()
        .map(|entry| {
            (
                entry.level,
                entry.text.as_str(),
                entry.anchor.as_str(),
                entry.line,
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (1, "One", "one", 0),
            (2, "Two words", "two-words", 2),
            (3, "code & more", "code--more", 4),
            (4, "Four", "four", 6),
            (5, "Five", "five", 8),
            (6, "Six", "six", 10),
            (1, "Setext", "setext", 12),
            (2, "Second", "second", 15),
        ]
    );
    // A setext heading spans its text line and its underline.
    assert_eq!(lines(&document.blocks[6]), (12, 13));
    assert_eq!(outline[1].path, vec![1]);
}

#[test]
fn duplicate_and_explicit_heading_anchors() {
    let source = "# Intro\n\n# Intro\n\n# Intro\n\n# Custom {#my-id .wide}\n\n# intro-1\n\n> # Intro\n";
    let document = parse_checked(source);
    let anchors: Vec<String> = document
        .outline()
        .into_iter()
        .map(|entry| entry.anchor)
        .collect();
    assert_eq!(
        anchors,
        vec![
            "intro",
            "intro-1",
            "intro-2",
            "my-id",
            "intro-1-1",
            "intro-3"
        ]
    );
    match &document.blocks[3].kind {
        BlockKind::Heading(heading) => {
            assert_eq!(heading.explicit_id.as_deref(), Some("my-id"));
            assert_eq!(heading.classes, vec!["wide".to_string()]);
            assert_eq!(plain_text(&heading.content), "Custom");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(document.resolve_anchor("intro-2"), Some(vec![2]));
    assert_eq!(document.resolve_anchor("Intro"), Some(vec![0]));
    assert_eq!(document.resolve_anchor("my-id"), Some(vec![3]));
    assert_eq!(document.resolve_anchor("intro-3"), Some(vec![5, 0]));
    assert_eq!(document.resolve_anchor("missing"), None);
}

#[test]
fn paragraph_with_every_inline_kind() {
    let source = "plain *em* **strong** ~~strike~~ `code` [link](https://example.com \"Title\") ![alt *text*](img.png \"Pic\") <span>html</span> $x^2$ foot[^n]  \nhard\nsoft\n\n[^n]: note\n";
    let document = parse_checked(source);
    let inlines = paragraph(&document.blocks[0]);
    assert_eq!(inlines[0], text("plain "));
    assert_eq!(inlines[1], Inline::Emphasis(vec![text("em")]));
    assert_eq!(inlines[3], Inline::Strong(vec![text("strong")]));
    assert_eq!(inlines[5], Inline::Strikethrough(vec![text("strike")]));
    assert_eq!(inlines[7], Inline::Code("code".into()));
    match &inlines[9] {
        Inline::Link(link) => {
            assert_eq!(link.destination, "https://example.com");
            assert_eq!(link.title.as_deref(), Some("Title"));
            assert_eq!(link.content, vec![text("link")]);
            assert!(!link.autolink);
        }
        other => panic!("{other:?}"),
    }
    match &inlines[11] {
        Inline::Image(image) => {
            assert_eq!(image.destination, "img.png");
            assert_eq!(image.title.as_deref(), Some("Pic"));
            assert_eq!(image.alt, "alt text");
        }
        other => panic!("{other:?}"),
    }
    assert!(inlines.contains(&Inline::Math {
        display: false,
        source: "x^2".into()
    }));
    assert!(inlines.contains(&Inline::FootnoteReference("n".into())));
    assert!(inlines.contains(&Inline::HardBreak));
    assert!(inlines.contains(&Inline::SoftBreak));
    assert_eq!(
        plain_text(inlines),
        "plain em strong strike code link alt text html x^2 foot\nhard soft"
    );
    assert_eq!(lines(&document.blocks[0]), (0, 2));
}

#[test]
fn nested_inline_formatting() {
    let document = parse_checked("***both** only em* and [**bold** link](#a)\n");
    let inlines = paragraph(&document.blocks[0]);
    assert_eq!(
        inlines[0],
        Inline::Emphasis(vec![Inline::Strong(vec![text("both")]), text(" only em")])
    );
    match &inlines[2] {
        Inline::Link(link) => {
            assert_eq!(
                link.content,
                vec![Inline::Strong(vec![text("bold")]), text(" link")]
            );
            assert_eq!(
                classify_link(&link.destination),
                LinkTarget::Anchor {
                    fragment: "a".into()
                }
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn adjacent_text_events_are_merged() {
    // Entities and escapes make pulldown-cmark split text into several events.
    let document = parse_checked("a &amp; b \\* c &copy; d\n");
    assert_eq!(paragraph(&document.blocks[0]), &[text("a & b * c © d")]);
}

#[test]
fn reference_links_arrive_resolved() {
    let source = "[full][ref], [collapsed][], [shortcut], [missing][nope] and ![img][ref].\n\n[ref]: https://example.com/ref 'Ref title'\n[collapsed]: ./c.md\n[shortcut]: #top\n";
    let document = parse_checked(source);
    let inlines = paragraph(&document.blocks[0]);
    let links: Vec<(&str, Option<&str>)> = inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Link(link) => {
                Some((link.destination.as_str(), link.title.as_deref()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        vec![
            ("https://example.com/ref", Some("Ref title")),
            ("./c.md", None),
            ("#top", None),
        ]
    );
    // The unresolved reference stays literal text.
    assert!(plain_text(inlines).contains("[missing][nope]"));
    let image = inlines
        .iter()
        .find_map(|inline| match inline {
            Inline::Image(image) => Some(image),
            _ => None,
        })
        .expect("image");
    assert_eq!(image.destination, "https://example.com/ref");
    assert_eq!(image.alt, "img");
    // Reference definitions produce no blocks.
    assert_eq!(document.blocks.len(), 1);
}

#[test]
fn autolinks() {
    let document =
        parse_checked("<https://example.com/x> and <someone@example.com>\n");
    let links: Vec<(&str, bool)> = paragraph(&document.blocks[0])
        .iter()
        .filter_map(|inline| match inline {
            Inline::Link(link) => Some((link.destination.as_str(), link.autolink)),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        vec![
            ("https://example.com/x", true),
            ("mailto:someone@example.com", true)
        ]
    );
}

#[test]
fn tight_and_loose_lists() {
    let tight = parse_checked("- a\n- b\n- c\n");
    let loose = parse_checked("- a\n\n- b\n\n- c\n");
    for (document, expect_tight) in [(&tight, true), (&loose, false)] {
        assert_eq!(document.blocks.len(), 1);
        match &document.blocks[0].kind {
            BlockKind::List(list) => {
                assert_eq!(list.tight, expect_tight);
                assert_eq!(list.start, None);
                assert!(!list.is_ordered());
                assert_eq!(list.items.len(), 3);
                for (item, expected) in list.items.iter().zip(["a", "b", "c"]) {
                    match &item.kind {
                        BlockKind::ListItem(item) => {
                            assert_eq!(item.task, None);
                            assert_eq!(item.blocks.len(), 1);
                            assert_eq!(
                                paragraph(&item.blocks[0]),
                                &[text(expected)]
                            );
                        }
                        other => panic!("{other:?}"),
                    }
                }
            }
            other => panic!("{other:?}"),
        }
    }
    let tight_items = tight.blocks[0].children();
    assert_eq!(lines(&tight_items[0]), (0, 0));
    assert_eq!(lines(&tight_items[1]), (1, 1));
    assert_eq!(lines(&tight_items[2]), (2, 2));
    // The implicit paragraph of a tight item has a real source span.
    let implicit = &tight_items[1].children()[0];
    assert_eq!(&"- a\n- b\n- c\n"[implicit.span.byte_range()], "b");
    let loose_items = loose.blocks[0].children();
    assert_eq!(loose_items[1].span.start_line, 2);
    assert_eq!(loose_items[2].span.start_line, 4);
}

#[test]
fn ordered_list_start_and_nesting() {
    let source = "7. seven\n   - inner a\n   - inner b\n     1. deep\n8. eight\n";
    let document = parse_checked(source);
    let BlockKind::List(list) = &document.blocks[0].kind else {
        panic!("{:?}", document.blocks[0]);
    };
    assert_eq!(list.start, Some(7));
    assert!(list.is_ordered());
    assert!(list.tight);
    assert_eq!(list.items.len(), 2);
    let first = list.items[0].children();
    assert_eq!(paragraph(&first[0]), &[text("seven")]);
    let BlockKind::List(inner) = &first[1].kind else {
        panic!("{:?}", first[1]);
    };
    assert_eq!(inner.start, None);
    assert_eq!(inner.items.len(), 2);
    let inner_b = inner.items[1].children();
    let BlockKind::List(deep) = &inner_b[1].kind else {
        panic!("{:?}", inner_b[1]);
    };
    assert_eq!(deep.start, Some(1));
    assert_eq!(document.block_at_line(3), Some(vec![0, 0, 1, 1, 1, 0, 0]));
    assert_eq!(document.block_at_line(4), Some(vec![0, 1, 0]));
}

#[test]
fn task_lists_tight_and_loose() {
    let source = "- [ ] todo\n- [x] done\n- plain\n\n1. [X] loose done\n\n2. [ ] loose todo\n";
    let document = parse_checked(source);
    let tasks = |block: &Block| -> Vec<Option<bool>> {
        block
            .children()
            .iter()
            .map(|item| match &item.kind {
                BlockKind::ListItem(item) => item.task,
                other => panic!("{other:?}"),
            })
            .collect()
    };
    assert_eq!(
        tasks(&document.blocks[0]),
        vec![Some(false), Some(true), None]
    );
    assert_eq!(tasks(&document.blocks[1]), vec![Some(true), Some(false)]);
    // The marker is not part of the item text.
    let first = &document.blocks[0].children()[0].children()[0];
    assert_eq!(plain_text(paragraph(first)), "todo");
    let loose = &document.blocks[1].children()[0].children()[0];
    assert_eq!(plain_text(paragraph(loose)), "loose done");
}

#[test]
fn table_with_alignment_and_inline_formatting() {
    let source = "| Left | Centre | Right | None |\n|:-----|:------:|------:|------|\n| **b** | `c` | [l](x.md) | ~~s~~ |\n| 2 | | \\| pipe | *e* |\n";
    let document = parse_checked(source);
    let BlockKind::Table(table) = &document.blocks[0].kind else {
        panic!("{:?}", document.blocks[0]);
    };
    assert_eq!(
        table.alignments,
        vec![
            Alignment::Left,
            Alignment::Center,
            Alignment::Right,
            Alignment::None
        ]
    );
    assert_eq!(table.column_count(), 4);
    let header: Vec<String> = table
        .header
        .cells
        .iter()
        .map(|cell| plain_text(&cell.content))
        .collect();
    assert_eq!(header, vec!["Left", "Centre", "Right", "None"]);
    assert_eq!(table.rows.len(), 2);
    let row = &table.rows[0];
    assert_eq!(row.cells[0].content, vec![Inline::Strong(vec![text("b")])]);
    assert_eq!(row.cells[1].content, vec![Inline::Code("c".into())]);
    assert!(
        matches!(&row.cells[2].content[0], Inline::Link(link) if link.destination == "x.md")
    );
    assert_eq!(
        row.cells[3].content,
        vec![Inline::Strikethrough(vec![text("s")])]
    );
    let second = &table.rows[1];
    assert_eq!(second.cells.len(), 4);
    assert!(second.cells[1].content.is_empty());
    assert_eq!(plain_text(&second.cells[2].content), "| pipe");
    assert_eq!(
        (table.header.span.start_line, table.header.span.end_line),
        (0, 0)
    );
    assert_eq!((row.span.start_line, row.span.end_line), (2, 2));
    assert_eq!((second.span.start_line, second.span.end_line), (3, 3));
    assert_eq!(lines(&document.blocks[0]), (0, 3));
    assert_eq!(source[row.cells[1].span.byte_range()].trim(), "`c`");
}

#[test]
fn block_quotes_and_alerts() {
    let source = "> quoted\n> text\n\n> [!NOTE]\n> remember\n\n> [!WARNING]\n> careful\n\n> [!TIP]\n> t\n\n> [!IMPORTANT]\n> i\n\n> [!CAUTION]\n> c\n";
    let document = parse_checked(source);
    let alerts: Vec<Option<AlertKind>> = document
        .blocks
        .iter()
        .map(|block| match &block.kind {
            BlockKind::BlockQuote(quote) => quote.alert,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        alerts,
        vec![
            None,
            Some(AlertKind::Note),
            Some(AlertKind::Warning),
            Some(AlertKind::Tip),
            Some(AlertKind::Important),
            Some(AlertKind::Caution),
        ]
    );
    assert_eq!(AlertKind::Warning.title(), "Warning");
    assert_eq!(lines(&document.blocks[0]), (0, 1));
    assert_eq!(lines(&document.blocks[1]), (3, 4));
    let note = document.blocks[1].children();
    assert_eq!(note.len(), 1);
    assert_eq!(plain_text(paragraph(&note[0])), "remember");
}

#[test]
fn lists_in_quotes_in_lists() {
    let source = "- outer\n  > quote\n  >\n  > - inner one\n  > - inner two\n  >   > deep quote\n  >   >\n  >   > 1. numbered\n- last\n";
    let document = parse_checked(source);
    let kinds: Vec<(usize, &str)> = document
        .walk()
        .map(|entry| {
            let name = match &entry.block.kind {
                BlockKind::List(_) => "list",
                BlockKind::ListItem(_) => "item",
                BlockKind::BlockQuote(_) => "quote",
                BlockKind::Paragraph(_) => "p",
                _ => "other",
            };
            (entry.depth(), name)
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            (0, "list"),
            (1, "item"),
            (2, "p"),
            (2, "quote"),
            (3, "p"),
            (3, "list"),
            (4, "item"),
            (5, "p"),
            (4, "item"),
            (5, "p"),
            (5, "quote"),
            (6, "p"),
            (6, "list"),
            (7, "item"),
            (8, "p"),
            (1, "item"),
            (2, "p"),
        ]
    );
    let deepest = document.block_at_line(7).expect("line 7 has a block");
    assert_eq!(deepest.len(), 9);
    assert_eq!(
        plain_text(paragraph(document.block(&deepest).expect("path resolves"))),
        "numbered"
    );
}

#[test]
fn fenced_code_block_info_string() {
    let source = "```rust,ignore title=\"x\"\nfn main() {}\n\n    indented\n```\n\n~~~\nno lang\n~~~\n\n``` python {.numberLines}\nprint(1)\n```\n";
    let document = parse_checked(source);
    let BlockKind::CodeBlock(first) = &document.blocks[0].kind else {
        panic!("{:?}", document.blocks[0]);
    };
    assert!(first.fenced);
    assert_eq!(first.language.as_deref(), Some("rust"));
    assert_eq!(first.attributes, "ignore title=\"x\"");
    assert_eq!(first.text, "fn main() {}\n\n    indented\n");
    assert_eq!(lines(&document.blocks[0]), (0, 4));
    let BlockKind::CodeBlock(second) = &document.blocks[1].kind else {
        panic!("{:?}", document.blocks[1]);
    };
    assert!(second.fenced);
    assert_eq!(second.language, None);
    assert_eq!(second.text, "no lang\n");
    let BlockKind::CodeBlock(third) = &document.blocks[2].kind else {
        panic!("{:?}", document.blocks[2]);
    };
    assert_eq!(third.language.as_deref(), Some("python"));
    assert_eq!(third.attributes, "{.numberLines}");
}

#[test]
fn indented_code_block() {
    let document =
        parse_checked("para\n\n    code line 1\n    code line 2\n\nafter\n");
    let BlockKind::CodeBlock(code) = &document.blocks[1].kind else {
        panic!("{:?}", document.blocks[1]);
    };
    assert!(!code.fenced);
    assert_eq!(code.language, None);
    assert_eq!(code.text, "code line 1\ncode line 2\n");
    assert_eq!(lines(&document.blocks[1]), (2, 3));
}

#[test]
fn code_block_text_delivered_in_several_events_is_joined() {
    // Inside a block quote pulldown-cmark emits one text event per line.
    let source = "> ```txt\n> line 1\n> line 2\n>\n> line 4\n> ```\n";
    let events = pulldown_cmark::Parser::new_ext(source, parser::parser_options())
        .filter(|event| matches!(event, pulldown_cmark::Event::Text(_)))
        .count();
    assert!(events > 1, "test needs a multi-event code block");
    let document = parse_checked(source);
    let quote = document.blocks[0].children();
    let BlockKind::CodeBlock(code) = &quote[0].kind else {
        panic!("{:?}", quote[0]);
    };
    assert_eq!(code.text, "line 1\nline 2\n\nline 4\n");
    assert_eq!(code.language.as_deref(), Some("txt"));

    let crlf = parse_checked("```\r\na\r\nb\r\n```\r\n");
    let BlockKind::CodeBlock(code) = &crlf.blocks[0].kind else {
        panic!("{:?}", crlf.blocks[0]);
    };
    assert_eq!(code.text.replace("\r\n", "\n"), "a\nb\n");
}

#[test]
fn mermaid_blocks_are_a_distinct_variant() {
    let source = "```mermaid\ngraph TD\n  A --> B\n```\n\n```Mermaid {theme: dark}\nsequenceDiagram\n```\n\n~~~MERMAID,scale=2\npie\n~~~\n\n```mermaidx\nnot mermaid\n```\n\n```\nmermaid\n```\n";
    let document = parse_checked(source);
    let BlockKind::Mermaid(first) = &document.blocks[0].kind else {
        panic!("{:?}", document.blocks[0]);
    };
    assert_eq!(first.source, "graph TD\n  A --> B\n");
    assert_eq!(first.attributes, "");
    let BlockKind::Mermaid(second) = &document.blocks[1].kind else {
        panic!("{:?}", document.blocks[1]);
    };
    assert_eq!(second.source, "sequenceDiagram\n");
    assert_eq!(second.attributes, "{theme: dark}");
    let BlockKind::Mermaid(third) = &document.blocks[2].kind else {
        panic!("{:?}", document.blocks[2]);
    };
    assert_eq!(third.attributes, "scale=2");
    assert!(matches!(
        &document.blocks[3].kind,
        BlockKind::CodeBlock(code) if code.language.as_deref() == Some("mermaidx")
    ));
    assert!(matches!(
        &document.blocks[4].kind,
        BlockKind::CodeBlock(code) if code.language.is_none()
    ));
    assert_eq!(lines(&document.blocks[0]), (0, 3));
    assert_eq!(lines(&document.blocks[1]), (5, 7));
}

#[test]
fn info_string_splitting() {
    assert_eq!(split_info_string(""), (None, ""));
    assert_eq!(split_info_string("  "), (None, ""));
    assert_eq!(split_info_string("rust"), (Some("rust"), ""));
    assert_eq!(split_info_string(" rust "), (Some("rust"), ""));
    assert_eq!(split_info_string("rust,no_run"), (Some("rust"), "no_run"));
    assert_eq!(split_info_string("js\ttitle"), (Some("js"), "title"));
    assert_eq!(split_info_string("{.py}"), (None, "{.py}"));
    assert_eq!(split_info_string("čeština x"), (Some("čeština"), "x"));
}

#[test]
fn thematic_breaks_and_comments() {
    let source = "above\n\n---\n\n<!-- comment -->\n\n***\n\n<!-- another\n\nin <b>two</b> parts -->\n";
    let document = parse_checked(source);
    assert!(matches!(document.blocks[0].kind, BlockKind::Paragraph(_)));
    assert_eq!(document.blocks[1].kind, BlockKind::ThematicBreak);
    assert_eq!(lines(&document.blocks[1]), (2, 2));
    assert_eq!(document.blocks[2].kind, BlockKind::ThematicBreak);
    assert_eq!(lines(&document.blocks[2]), (6, 6));
    assert_eq!(document.blocks.len(), 3);
}

/// The structure of blocks in one line: kinds with their children and text.
fn outline_of(blocks: &[Block]) -> String {
    let text = |inlines: &[Inline]| {
        inlines
            .iter()
            .map(|inline| match inline {
                Inline::Text(text) => text.clone(),
                Inline::HardBreak => "\\".into(),
                Inline::SoftBreak => " ".into(),
                Inline::Code(code) => format!("`{code}`"),
                Inline::Strong(children) => format!("*{}*", plain_text(children)),
                Inline::Emphasis(children) => format!("_{}_", plain_text(children)),
                Inline::Styled(style, children) => {
                    format!("{style:?}<{}>", plain_text(children))
                }
                Inline::Link(link) => {
                    let images = link
                        .content
                        .iter()
                        .filter(|inline| matches!(inline, Inline::Image(_)))
                        .count();
                    let shown = "!".repeat(images) + &plain_text(&link.content);
                    format!("[{shown}]({})", link.destination)
                }
                Inline::Image(image) => format!("!({})", image.destination),
                other => format!("{other:?}"),
            })
            .collect::<String>()
    };
    let parts: Vec<String> = blocks
        .iter()
        .map(|block| {
            let children = || outline_of(block.children());
            match &block.kind {
                BlockKind::Paragraph(inlines) => format!("p({})", text(inlines)),
                BlockKind::Heading(heading) => {
                    format!("h{}({})", heading.level, text(&heading.content))
                }
                BlockKind::Details(details) => {
                    let open = if details.open { " open" } else { "" };
                    format!("details{open}({})", children())
                }
                BlockKind::Summary(_) => format!("summary({})", children()),
                BlockKind::Aligned(aligned) => {
                    format!("{:?}({})", aligned.alignment, children())
                }
                BlockKind::List(list) => match list.start {
                    Some(start) => format!("ol{start}({})", children()),
                    None => format!("ul({})", children()),
                },
                BlockKind::ListItem(_) => format!("li({})", children()),
                BlockKind::BlockQuote(_) => format!("quote({})", children()),
                BlockKind::CodeBlock(code) => {
                    format!("code({:?} {:?})", code.language, code.text)
                }
                BlockKind::Table(table) => {
                    let row = |row: &crate::TableRow| {
                        let cells: Vec<String> = row
                            .cells
                            .iter()
                            .map(|cell| {
                                let shown =
                                    text(&cell.content) + &outline_of(&cell.blocks);
                                match cell.alignment {
                                    Alignment::None => shown,
                                    alignment => format!("{alignment:?}({shown})"),
                                }
                            })
                            .collect();
                        cells.join("|")
                    };
                    let rows: Vec<String> = table.rows.iter().map(row).collect();
                    format!("table({} / {})", row(&table.header), rows.join(" / "))
                }
                BlockKind::ThematicBreak => "hr".to_string(),
                other => format!("{other:?}"),
            }
        })
        .collect();
    parts.join(" ")
}

#[track_caller]
fn assert_html(source: &str, expected: &str) {
    assert_eq!(
        outline_of(&parse_checked(source).blocks),
        expected,
        "{source}"
    );
}

#[test]
fn details_fold_what_is_between_their_tags() {
    assert_html(
        "![](a.png)\n<details><summary>Toggle me!</summary>Peek a boo!</details>\n",
        "p(!(a.png)) details(summary(p(Toggle me!)) p(Peek a boo!))",
    );
    // Markdown in between, as GitHub documents it.
    let source = "<details open>\n<summary>\n  <b>More</b> &amp; more\n</summary>\n\n### Title\n\n- a\n- b\n\n```rust\nx\n```\n\n</details>\n\nafter\n";
    assert_html(
        source,
        "details open(summary(p(*More* & more)) h3(Title) ul(li(p(a)) li(p(b))) code(Some(\"rust\") \"x\\n\")) p(after)",
    );
    let document = parse(source);
    assert_eq!(lines(&document.blocks[0]), (0, 14));
    assert_eq!(lines(&document.blocks[0].children()[0]), (1, 3));
    assert_eq!(document.outline()[0].path, [0, 1]);
    assert_html(
        "<details>\n\n<details><summary>In</summary>\n\nx\n\n</details>\n\ny\n\n</details>\n\nz\n",
        "details(details(summary(p(In)) p(x)) p(y)) p(z)",
    );
    // An element without its closing tag ends with what it is in.
    assert_html(
        "- <details><summary>S</summary>\n\n  x\n- b\n",
        "ul(li(details(summary(p(S)) p(x))) li(p(b)))",
    );
}

#[test]
fn html_aligns_blocks() {
    assert_html(
        "<div align=\"center\">\n  <a href=\"https://ci\"\n     target=\"_blank\">\n    <img src=\"badge.svg\" />\n  </a>\n</div>\n<br/>\n",
        "Center(p([! ](https://ci)))",
    );
    assert_html(
        "<h1 align=\"center\">Aigent</h1>\n\n<p align=right>\n\n**md** text\n\n</p>\n\n<center>c</center>\n",
        "Center(h1(Aigent)) Right(p(*md* text)) Center(p(c))",
    );
    assert_html("<div>a<p>b<p>c</div>d\n", "p(a) p(b) p(c) p(d)");
}

#[test]
fn html_inside_a_line_of_text() {
    assert_html(
        "Press <kbd>Ctrl</kbd>, <b>bold</b> <i>it</i> H<sub>2</sub>O <u>u</u> <mark>m</mark><br>next <span title='x'>plain</span><!-- no -->\n",
        "p(Press `Ctrl`, *bold* _it_ HSmall<2>O Underline<u> Highlight<m>\\next plain)",
    );
    assert_html(
        "A <a href=\"x.md\" title=\"t\">link **b**</a> and <a>no link</a>\n",
        "p(A [link b](x.md) and no link)",
    );
    // Tags that cross or lack the other one.
    assert_html("**a <i>b** c</i> d</b>\n", "p(*a b* c d)");
    // What HTML does not have is text.
    assert_html("a Vec<String> b </T>\n", "p(a Vec<String> b </T>)");
    assert_html("<Foo>\n\nx\n", "p(<Foo>) p(x)");
    assert_html("a <script>b</script> c\n", "p(a  c)");
    assert_html("<style>\nb { }\n\n</style>\nc\n", "p(c)");
    assert_html(
        "| a |\n|---|\n| x<br>y<ul><li>1</li><li>2</li></ul> |\n",
        "table(a / x\\y\\\u{2022} 1\\\u{2022} 2\\)",
    );
    let document = parse_checked(
        "<img src='a.png' width=\"50%\" height=20px alt='A &gt; B'>\n",
    );
    let [Inline::Image(image)] = paragraph(&document.blocks[0]) else {
        panic!("{:?}", document.blocks);
    };
    assert_eq!(image.width, Some(Length::Percent(50.0)));
    assert_eq!(image.height, Some(Length::Pixels(20.0)));
    assert_eq!(image.alt, "A > B");
    let inserted = parse_checked("<ins>x</ins> y\n");
    assert_eq!(
        paragraph(&inserted.blocks[0])[0],
        Inline::Styled(TextStyle::Underline, vec![text("x")])
    );
}

#[test]
fn html_lists_quotes_and_code() {
    assert_html(
        "<ul>\n  <li>a\n    <ol start=3><li>b</li></ol>\n  <li><p>c</p></li>\n</ul>\n<hr>\n<blockquote>q</blockquote>\n",
        "ul(li(p(a) ol3(li(p(b)))) li(p(c))) hr quote(p(q))",
    );
    assert_html(
        "<pre lang=\"rust\"><code>\nif a &lt; b {\n\n    <b>x</b>\n}\n</code></pre>\n",
        "code(Some(\"rust\") \"if a < b {\\n\\n    x\\n}\\n\")",
    );
    assert_html(
        "<pre><code class=\"x language-js\">a</code></pre>\n",
        "code(Some(\"js\") \"a\")",
    );
    assert_html(
        "<dl><dt>Term</dt><dd>What it is</dd></dl>\n",
        "p(*Term*) p(What it is)",
    );
    // Content that is put directly into a list still shows.
    assert_html("<ul>\n\ntext\n\n</ul>\n", "ul(li(p(text)))");
}

#[test]
fn html_tables() {
    assert_html(
        "<table>\n<caption>C</caption>\n<thead><tr><th>A</th><th>B</th></tr></thead>\n<tbody>\n<tr><td>1<td>2\n<tr><td>3</td></tr>\n</tbody></table>\nafter\n",
        "p(C) table(A|B / 1|2 / 3) p(after)",
    );
    // Without a header, with Markdown and pictures in the cells.
    assert_html(
        "<table><tr>\n<td>\n\n**md**\n\n- a\n\n</td>\n<td align=center><img src=x.png></td>\n</tr></table>\n",
        "table( / p(*md*) ul(li(p(a)))|Center(p(!(x.png))))",
    );
    assert_html(
        "<table><tr><th align=right>a</th></tr></table>\n",
        "table(Right(a) / )",
    );
    assert_html("<table></table>\n\n<td>x</td>\n", "p(x)");
}

#[test]
fn html_closes_from_inside_a_markdown_list() {
    // The indented closing tag belongs to the last item of the list.
    assert_html(
        "<table><tr>\n<td>\n\n- one\n- two\n\n    </td>\n    <td>b</td>\n    </tr>\n</table>\n\nafter\n",
        "table( / ul(li(p(one)) li(p(two)))|b) p(after)",
    );
    assert_html(
        "<details>\n\n> - a\n>\n>   </details>\n>\n> - b\n\nc\n",
        "details(quote(ul(li(p(a))))) p(b) p(c)",
    );
    // Not from a line of text.
    assert_html(
        "<div align=center>\n\na </div> b\n\nc\n",
        "Center(p(a  b) p(c))",
    );
}

#[test]
fn anchors_of_html_elements_resolve() {
    let document = parse_checked(
        "# One\n\ntext\n\n<a name=\"There\"></a>\n\n## Two\n\n<h2 id=\"three\">3</h2>\n",
    );
    assert_eq!(document.resolve_anchor("There"), Some(vec![2]));
    assert_eq!(document.resolve_anchor("three"), Some(vec![3]));
    assert_eq!(document.resolve_anchor("one"), Some(vec![0]));
    assert_eq!(document.resolve_anchor("nope"), None);
}

#[test]
fn footnotes() {
    let source = "Claim[^1] and another[^long-label].\n\n[^1]: First note.\n\n[^long-label]: Second note\n    with a continuation.\n\n    And a second paragraph.\n";
    let document = parse_checked(source);
    let references: Vec<&str> = paragraph(&document.blocks[0])
        .iter()
        .filter_map(|inline| match inline {
            Inline::FootnoteReference(label) => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(references, vec!["1", "long-label"]);
    let BlockKind::FootnoteDefinition(first) = &document.blocks[1].kind else {
        panic!("{:?}", document.blocks[1]);
    };
    assert_eq!(first.label, "1");
    assert_eq!(plain_text(paragraph(&first.blocks[0])), "First note.");
    let BlockKind::FootnoteDefinition(second) = &document.blocks[2].kind else {
        panic!("{:?}", document.blocks[2]);
    };
    assert_eq!(second.label, "long-label");
    assert_eq!(second.blocks.len(), 2);
    assert_eq!(document.footnote_definition("long-label"), Some(vec![2]));
    assert_eq!(document.footnote_definition("1"), Some(vec![1]));
    assert_eq!(document.footnote_definition("nope"), None);
}

#[test]
fn math_inline_and_block() {
    let source = "Inline $a+b$ and price $5 and $10.\n\n$$\n\\int_0^1 x\\,dx\n$$\n\nMixed $$y$$ in text.\n";
    let document = parse_checked(source);
    let first = paragraph(&document.blocks[0]);
    assert!(first.contains(&Inline::Math {
        display: false,
        source: "a+b".into()
    }));
    assert!(plain_text(first).contains("price $5 and $10."));
    match &document.blocks[1].kind {
        BlockKind::Math(source) => assert_eq!(source.trim(), "\\int_0^1 x\\,dx"),
        other => panic!("{other:?}"),
    }
    assert_eq!(lines(&document.blocks[1]), (2, 4));
    assert!(paragraph(&document.blocks[2]).contains(&Inline::Math {
        display: true,
        source: "y".into()
    }));
}

#[test]
fn front_matter() {
    let yaml = parse_checked("---\ntitle: Doc\ntags: [a, b]\n---\n\n# Body\n");
    match &yaml.blocks[0].kind {
        BlockKind::Metadata(metadata) => {
            assert_eq!(metadata.kind, MetadataKind::Yaml);
            assert_eq!(metadata.text.trim(), "title: Doc\ntags: [a, b]");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(lines(&yaml.blocks[0]), (0, 3));
    assert!(matches!(yaml.blocks[1].kind, BlockKind::Heading(_)));
    let toml = parse_checked("+++\ntitle = \"Doc\"\n+++\n");
    assert!(matches!(
        &toml.blocks[0].kind,
        BlockKind::Metadata(metadata) if metadata.kind == MetadataKind::Toml
    ));
}

#[test]
fn crlf_line_endings() {
    let source = "# Title\r\n\r\nFirst\r\nsecond\r\n\r\n- a\r\n- b\r\n\r\n| h |\r\n|---|\r\n| c |\r\n";
    let document = parse_checked(source);
    let kinds: Vec<(usize, usize)> = document.blocks.iter().map(lines).collect();
    assert_eq!(kinds, vec![(0, 0), (2, 3), (5, 6), (8, 10)]);
    assert_eq!(document.line_count(), 11);
    assert_eq!(document.outline()[0].text, "Title");
    let inlines = paragraph(&document.blocks[1]);
    assert_eq!(inlines, &[text("First"), Inline::SoftBreak, text("second")]);
    // CRLF and LF sources yield the same structure.
    let lf = parse_checked(&source.replace("\r\n", "\n"));
    let lf_kinds: Vec<(usize, usize)> = lf.blocks.iter().map(lines).collect();
    assert_eq!(kinds, lf_kinds);
}

#[test]
fn non_ascii_text_keeps_ranges_valid() {
    let source = "# Žluťoučký kůň 🐎\n\nPříliš *žluťoučký* kůň úpěl ďábelské ódy — 日本語 `kód`.\n\n- položka č. 1 😀\n- [odkaz](soubor%20č.md#část)\n\n| Sloupec | Další |\n|---|---|\n| buňka é | 🎉 |\n";
    let document = parse_checked(source);
    let outline = document.outline();
    assert_eq!(outline[0].text, "Žluťoučký kůň 🐎");
    assert_eq!(outline[0].anchor, "žluťoučký-kůň-");
    assert_eq!(
        source[document.blocks[0].span.byte_range()].trim_end(),
        "# Žluťoučký kůň 🐎"
    );
    assert_eq!(lines(&document.blocks[1]), (2, 2));
    assert_eq!(lines(&document.blocks[2]), (4, 5));
    assert_eq!(lines(&document.blocks[3]), (7, 9));
    let BlockKind::Table(table) = &document.blocks[3].kind else {
        panic!("{:?}", document.blocks[3]);
    };
    assert_eq!(plain_text(&table.rows[0].cells[0].content), "buňka é");
    assert_eq!(
        source[table.rows[0].cells[1].span.byte_range()].trim(),
        "🎉"
    );
    let item = &document.blocks[2].children()[1].children()[0];
    let Inline::Link(link) = &paragraph(item)[0] else {
        panic!("{item:?}");
    };
    assert_eq!(
        classify_link(&link.destination),
        LinkTarget::File {
            path: "soubor č.md".into(),
            fragment: Some("část".into())
        }
    );
    assert_eq!(document.resolve_anchor("žluťoučký-kůň-"), Some(vec![0]));
}

#[test]
fn line_ranges_and_line_lookup() {
    let source = "# Title\n\nPara line 1\npara line 2\n\n\n- item one\n- item two\n  continued\n\n```\ncode\n```\n\nlast";
    let document = parse_checked(source);
    let ranges: Vec<(usize, usize)> = document.blocks.iter().map(lines).collect();
    assert_eq!(ranges, vec![(0, 0), (2, 3), (6, 8), (10, 12), (14, 14)]);
    assert_eq!(document.line_count(), 15);

    assert_eq!(document.block_at_line(0), Some(vec![0]));
    assert_eq!(document.block_at_line(1), None);
    assert_eq!(document.block_at_line(3), Some(vec![1]));
    assert_eq!(document.block_at_line(5), None);
    assert_eq!(document.block_at_line(6), Some(vec![2, 0, 0]));
    assert_eq!(document.block_at_line(8), Some(vec![2, 1, 0]));
    assert_eq!(document.block_at_line(11), Some(vec![3]));
    assert_eq!(document.block_at_line(14), Some(vec![4]));
    assert_eq!(document.block_at_line(15), None);
    assert_eq!(document.block_at_line(usize::MAX), None);

    assert_eq!(document.nearest_block_at_line(1), Some(vec![0]));
    assert_eq!(document.nearest_block_at_line(5), Some(vec![1]));
    assert_eq!(document.nearest_block_at_line(8), Some(vec![2, 1, 0]));
    assert_eq!(document.nearest_block_at_line(9), Some(vec![2]));
    assert_eq!(document.nearest_block_at_line(1000), Some(vec![4]));
    let leading = parse_checked("\n\n\npara\n");
    assert_eq!(leading.block_at_line(0), None);
    assert_eq!(leading.nearest_block_at_line(0), Some(vec![0]));
    assert_eq!(lines(&leading.blocks[0]), (3, 3));

    // Every line inside a block maps back to a block on the same branch, and
    // walk() reports the same ranges as the blocks carry.
    for entry in document.walk() {
        let (start, end) = entry.line_range();
        assert_eq!((start, end), lines(entry.block));
        for line in start..=end {
            let path = document.block_at_line(line).expect("line is covered");
            assert!(path.starts_with(&entry.path) || entry.path.starts_with(&path));
        }
    }
    assert_eq!(document.block(&[]), None);
    assert_eq!(document.block(&[99]), None);
    assert_eq!(document.block(&[0, 0]), None);
}

#[test]
fn walk_is_depth_first_in_document_order() {
    let document = parse_checked("# h\n\n> a\n>\n> - b\n>   - c\n\nend\n");
    let paths: Vec<Vec<usize>> = document.walk().map(|entry| entry.path).collect();
    assert_eq!(
        paths,
        vec![
            vec![0],
            vec![1],
            vec![1, 0],
            vec![1, 1],
            vec![1, 1, 0],
            vec![1, 1, 0, 0],
            vec![1, 1, 0, 1],
            vec![1, 1, 0, 1, 0],
            vec![1, 1, 0, 1, 0, 0],
            vec![2],
        ]
    );
    let starts: Vec<usize> = document
        .walk()
        .map(|entry| entry.block.span.start)
        .collect();
    assert!(starts.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn link_classification_from_parsed_links() {
    let source = "[a](https://example.com) [b](#sec) [c](./other.md#sec) [d](mailto:x@y.z) [e](ftp://host/f) [f]()\n";
    let document = parse_checked(source);
    let kinds: Vec<LinkTarget> = paragraph(&document.blocks[0])
        .iter()
        .filter_map(|inline| match inline {
            Inline::Link(link) => Some(classify_link(&link.destination)),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            LinkTarget::External {
                url: "https://example.com".into()
            },
            LinkTarget::Anchor {
                fragment: "sec".into()
            },
            LinkTarget::File {
                path: "./other.md".into(),
                fragment: Some("sec".into())
            },
            LinkTarget::External {
                url: "mailto:x@y.z".into()
            },
            LinkTarget::Other {
                scheme: "ftp".into(),
                url: "ftp://host/f".into()
            },
            LinkTarget::Empty,
        ]
    );
}

#[test]
fn deep_nesting_is_capped_without_losing_content() {
    let depth = 3_000;
    let started = Instant::now();
    // Deeply nested block quotes.
    let quotes = format!("{} innermost\n", ">".repeat(depth));
    let document = parse_checked(&quotes);
    let deepest = document
        .walk()
        .map(|entry| entry.depth())
        .max()
        .expect("has blocks");
    assert!(deepest < parser::MAX_DEPTH);
    let found = document.walk().any(|entry| {
        matches!(
            &entry.block.kind,
            BlockKind::Paragraph(inlines) if plain_text(inlines) == "innermost"
        )
    });
    assert!(found, "content of flattened containers is kept");

    // Deeply nested lists.
    let mut lists = String::new();
    for level in 0..400 {
        lists.push_str(&" ".repeat(level * 2));
        lists.push_str(&format!("- level {level}\n"));
    }
    let document = parse_checked(&lists);
    let texts: Vec<String> = document
        .walk()
        .filter_map(|entry| match &entry.block.kind {
            BlockKind::Paragraph(inlines) => Some(plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|text| text.contains("level 0")));
    assert!(texts.iter().any(|text| text.contains("level 399")));

    // Deeply nested emphasis.
    let emphasis =
        format!("{}core{}\n", "*_".repeat(depth / 2), "_*".repeat(depth / 2));
    let document = parse_checked(&emphasis);
    assert!(plain_text(paragraph(&document.blocks[0])).contains("core"));

    // Deeply nested HTML.
    let html = format!(
        "{}<b>core</b>{}\n",
        "<div align=center><table><tr><td><ul><li>".repeat(depth),
        "</li></ul></td></tr></table></div>".repeat(depth)
    );
    let started_html = Instant::now();
    drop(parse_checked(&html));
    assert!(started_html.elapsed() < Duration::from_secs(5));

    // Clone, compare and drop must not overflow the stack either.
    let copy = document.clone();
    assert_eq!(copy, document);
    drop(copy);
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn large_document_parses_quickly() {
    let mut source = String::new();
    for index in 0..1_000 {
        source.push_str(&format!(
            "## Section {index}\n\nParagraph with *emphasis*, `code` and a [link](#section-{index}).\n\n- item a\n- item b\n  - nested\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn f{index}() {{}}\n```\n\n"
        ));
    }
    assert!(source.lines().count() >= 10_000);
    let started = Instant::now();
    let document = parse(&source);
    let elapsed = started.elapsed();
    check_invariants(&source, &document);
    assert_eq!(document.outline().len(), 1_000);
    assert_eq!(document.blocks.len(), 5_000);
    assert_eq!(document.resolve_anchor("section-999"), Some(vec![4_995]));
    let last_line = document.line_count() - 1;
    assert!(document.nearest_block_at_line(last_line).is_some());
    // Generous bound for unoptimised test builds on slow CI machines; the
    // point is to catch quadratic behaviour, not to benchmark.
    assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
}

/// Small deterministic pseudo-random generator (xorshift64*), so the
/// property test needs no extra dependency and is reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

#[test]
fn arbitrary_input_never_panics() {
    const FRAGMENTS: &[&str] = &[
        "#",
        "##",
        " ",
        "\n",
        "\r\n",
        "\t",
        "    ",
        ">",
        "> ",
        "- ",
        "* ",
        "+ ",
        "1. ",
        "10) ",
        "[",
        "]",
        "(",
        ")",
        "![",
        "](",
        "[^",
        "]:",
        "<",
        "</",
        "<!--",
        "-->",
        "`",
        "``",
        "```",
        "~~~",
        "~~",
        "*",
        "**",
        "_",
        "__",
        "|",
        "|-",
        ":-:",
        "---",
        "===",
        "+++",
        "$",
        "$$",
        "\\",
        "&amp;",
        "&#x",
        ";",
        "[!NOTE]",
        "[ ]",
        "[x]",
        "{#",
        "}",
        ".",
        "http://",
        "mermaid",
        "é",
        "🐎",
        "\u{0}",
        "\u{feff}",
        "\u{2028}",
        "a",
        "word",
        "<div>",
        "</div>",
        "<a@b.c>",
        "<details>",
        "</details>",
        "<summary>",
        "</summary>",
        "<table>",
        "<tr>",
        "<td>",
        "</td>",
        "</table>",
        "<ul>",
        "<li>",
        "</ul>",
        "<pre>",
        "</pre>",
        "<p align=center>",
        "</p>",
        "<b>",
        "</b>",
        "<a href=x>",
        "</a>",
        "<h1>",
        "</h1>",
        "<svg>",
        "      </td>",
        "  </div>",
        "- ",
        "<thead>",
        "<img src=x>",
        "<br>",
        "<X>",
        "\n\n",
        "\u{b}",
        "\u{c}",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3_000 {
        // Structured noise: Markdown fragments in random order.
        let mut source = String::new();
        for _ in 0..rng.below(60) {
            source.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        }
        parse_checked(&source);

        // Raw noise: arbitrary bytes, decoded lossily.
        let bytes: Vec<u8> = (0..rng.below(200)).map(|_| rng.next() as u8).collect();
        parse_checked(&String::from_utf8_lossy(&bytes));
    }
}

#[test]
fn code_blocks_have_a_file_name_and_highlighted_lines() {
    let code = |source: &str| match parse_checked(source).blocks.remove(0).kind {
        BlockKind::CodeBlock(code) => code,
        BlockKind::BlockQuote(mut quote) => match quote.blocks.remove(0).kind {
            BlockKind::CodeBlock(code) => code,
            other => panic!("expected code, got {other:?}"),
        },
        other => panic!("expected code, got {other:?}"),
    };
    let block = code("```mdx [tasks/[key\\].mdx] {1,3-4}\na\n```\n");
    assert_eq!(block.language.as_deref(), Some("mdx"));
    assert_eq!(block.file_name.as_deref(), Some("tasks/[key].mdx"));
    assert_eq!(block.highlighted, [1..=1, 3..=4]);
    assert_eq!(block.text, "a\n", "metadata is no code");

    let block = code("> ~~~~ [src/main.ts]\n> a\n> ~~~~\n");
    assert_eq!(block.language.as_deref(), Some("ts"));
    assert_eq!(block.file_name.as_deref(), Some("src/main.ts"));

    // Escapes in the language are read as CommonMark says.
    let block = code("``` c\\+\\+\na\n```\n");
    assert_eq!(block.language.as_deref(), Some("c++"));
    assert!(block.file_name.is_none() && block.highlighted.is_empty());
}

#[test]
fn html_cells_span_columns_and_rows() {
    let document = parse_checked(
        "<table><thead><tr><th rowspan=2>a</th><th colspan=2>b</th></tr><tr><th>c</th><th>d</th></tr></thead><tr><td>1</td><td colspan=0>2</td><td>3</td></tr></table>\n",
    );
    let BlockKind::Table(table) = &document.blocks[0].kind else {
        panic!("expected a table");
    };
    assert_eq!(table.column_count(), 3);
    assert_eq!(table.rows.len(), 2);
    let places: Vec<_> =
        crate::place_cells(std::iter::once(&table.header).chain(&table.rows))
            .iter()
            .map(|placed| (placed.row, placed.column, placed.col_span))
            .collect();
    assert_eq!(
        places,
        [
            (0, 0, 1),
            (0, 1, 2),
            (1, 1, 1),
            (1, 2, 1),
            (2, 0, 1),
            (2, 1, 1),
            (2, 2, 1)
        ]
    );
    assert!(table.rows[0].cells.iter().all(|cell| cell.header));
    assert!(table.rows[1].cells.iter().all(|cell| !cell.header));

    // Wide cells do not make columns of their own, nor overlap one from above.
    let document = parse_checked(
        "<table><tr><td>a</td><td rowspan=9>b</td><td>c</td></tr><tr><td colspan=1000>d</td></tr></table>\n",
    );
    let BlockKind::Table(table) = &document.blocks[0].kind else {
        panic!("expected a table");
    };
    assert_eq!(table.column_count(), 3);
    let placed = crate::place_cells(&table.rows);
    assert_eq!((placed[3].column, placed[3].col_span), (0, 1));
}

#[test]
fn front_matter_has_entries() {
    let document = parse_checked("---\ntitle: A page\ntags:\n  - x\n---\n\ntext\n");
    let BlockKind::Metadata(metadata) = &document.blocks[0].kind else {
        panic!("expected front matter");
    };
    assert_eq!(metadata.entries.len(), 2);
    assert_eq!(metadata.entries[0].key, "title");
}

/// The parser never came back from it, and the preview with it. Found by [`properties`].
#[test]
fn a_rule_with_a_space_before_it_is_not_parsed_forever() {
    for source in [
        " ---\nword\n---",
        " ---\na: 1\n---\ntext",
        "- a\n\n ---\n$\n---",
    ] {
        let (done, is_done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            parse_checked(source);
            let _ = done.send(());
        });
        let waited = is_done.recv_timeout(Duration::from_secs(10));
        assert!(waited.is_ok(), "{source:?} is parsed forever");
    }
}

/// What holds for any document, tried on random ones. `task test:property` tries more of them.
mod properties {
    use proptest::{collection::vec, prelude::*, sample::select};

    use super::parse_checked;

    /// What Markdown is made of: the pieces meet in ways nobody would write down.
    const PIECES: &[&str] = &[
        "# ",
        "## ",
        "- ",
        "1. ",
        "> ",
        "> [!NOTE]\n",
        "```rust\n",
        "```\n",
        "~~~\n",
        "| a | b |\n",
        "|---|:-:|\n",
        "[link](",
        "https://a.b/",
        ")",
        "![",
        "]",
        "[^1]",
        "[^1]: ",
        "**",
        "*",
        "_",
        "`",
        "~~",
        "$",
        "$$\n",
        "<details>\n",
        "<summary>",
        "</summary>\n",
        "</details>\n",
        "<br>",
        "<!-- ",
        " -->",
        "---\n",
        "    ",
        "\t",
        " ",
        "\n",
        "\n\n",
        "\r\n",
        "\\",
        "&amp;",
        "&",
        "word",
        "č",
        "🦀",
        "\u{0}",
        "\u{200d}",
    ];

    proptest! {
        #[test]
        fn a_document_of_random_pieces_is_whole(pieces in vec(select(PIECES), 0..60)) {
            parse_checked(&pieces.concat());
        }

        #[test]
        fn a_document_of_random_text_is_whole(text in any::<String>()) {
            parse_checked(&text);
        }
    }
}

/// Whole results, kept in `snapshots/`. After a change that is meant: `task test:snapshot:review`.
mod snapshots {
    use super::parse_checked;

    #[test]
    fn the_blocks_of_a_document() {
        let source = "\
# Title

Some *text* with `code` and a [link](other.md#part).

- [x] done
- [ ] to do

```ts [src/main.ts] {2,4-5}
let a = 1;
```

> [!WARNING]
> Mind the gap.
";
        insta::assert_debug_snapshot!(parse_checked(source).blocks);
    }
}

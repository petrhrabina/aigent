//! Unit tests of the pure parts and headless tests of the views.

use std::{cell::RefCell, rc::Rc, time::Instant};

use floem::{
    HasViewId, IntoView, ParentView, ViewId,
    headless::{HeadlessHarness, TestRoot},
    kurbo::Point,
    peniko::Color,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    ui_events::keyboard::{Code, Key, Modifiers},
    views::Decorators,
};
use markdown::{
    Action, Alignment, BlockKind, Chart, ChartKind, ChartSeries, Document,
    LinkTarget, PageBlock, PageCell, PageItem, PageNode, PageTable,
};

use crate::{
    ctx::{Resolved, Tone},
    key::{content_hash, diff_keys},
    layout::{
        ImageFormat, ListMarker, line_at_offset, lines_of, list_markers,
        sniff_image_format, table_grid,
    },
    styled::{TextKind, build_spec},
    *,
};

const SANS: &[u8] = include_bytes!("../../../extra/fonts/DejaVu/DejaVuSans.ttf");
const MONO: &[u8] = include_bytes!("../../../extra/fonts/DejaVu/DejaVuSansMono.ttf");
const SHOWCASE: &str = include_str!("../examples/showcase.md");
const EXAMPLE: &str = include_str!("../../../extra/markdown-example.md");

// ---------------------------------------------------------------------------
// Pure parts
// ---------------------------------------------------------------------------

fn keys_of(source: &str) -> Vec<BlockKey> {
    let document = markdown::parse(source);
    block_keys(&document.blocks, &FootnoteNumbers::collect(&document))
}

#[test]
fn unchanged_blocks_keep_their_keys_when_text_is_inserted_elsewhere() {
    let before =
        keys_of("# Title\n\nFirst paragraph.\n\n- a\n- b\n\nLast paragraph.\n");
    let after = keys_of(
        "# Title\n\nFirst paragraph.\n\nA new paragraph.\n\nAnd more\nlines.\n\n- a\n- b\n\nLast paragraph.\n",
    );
    assert_eq!(before.len(), 4);
    assert_eq!(after.len(), 6);
    assert_eq!(before[0], after[0]);
    assert_eq!(before[1], after[1]);
    assert_eq!(before[2], after[4], "the list moved down but is the same");
    assert_eq!(before[3], after[5]);

    let diff = diff_keys(&before, &after);
    assert_eq!(diff.kept, [0, 1, 4, 5]);
    assert_eq!(diff.added, [2, 3]);
    assert!(diff.removed.is_empty());
}

#[test]
fn editing_one_block_changes_only_its_key() {
    let before = keys_of("One.\n\nTwo.\n\nThree.\n");
    let after = keys_of("One.\n\nTwo!\n\nThree.\n");
    let diff = diff_keys(&before, &after);
    assert_eq!(diff.kept, [0, 2]);
    assert_eq!(diff.added, [1]);
    assert_eq!(diff.removed, [1]);
}

#[test]
fn identical_blocks_are_told_apart_by_occurrence() {
    let keys = keys_of("Same.\n\nSame.\n\nOther.\n\nSame.\n");
    assert_eq!(keys[0].content, keys[1].content);
    assert_eq!(keys[0].content, keys[3].content);
    assert_ne!(keys[0].content, keys[2].content);
    assert_eq!(
        keys.iter().map(|key| key.occurrence).collect::<Vec<_>>(),
        [0, 1, 0, 2]
    );
    let unique: std::collections::HashSet<_> = keys.iter().collect();
    assert_eq!(unique.len(), keys.len(), "keys are unique among siblings");

    // Removing the first duplicate keeps two of the three views.
    let after = keys_of("Same.\n\nOther.\n\nSame.\n");
    let diff = diff_keys(&keys, &after);
    assert_eq!(diff.kept, [0, 1, 2]);
    assert_eq!(diff.removed, [3]);
}

#[test]
fn keys_depend_on_kind_and_nested_content() {
    let footnotes = FootnoteNumbers::default();
    let hash = |source: &str| {
        let document = markdown::parse(source);
        content_hash(&document.blocks[0], &footnotes)
    };
    assert_ne!(hash("text\n"), hash("# text\n"));
    assert_ne!(hash("# text\n"), hash("## text\n"));
    assert_ne!(hash("- a\n- b\n"), hash("- a\n- c\n"));
    assert_ne!(hash("- a\n"), hash("1. a\n"));
    assert_ne!(hash("- [ ] a\n"), hash("- [x] a\n"));
    assert_ne!(hash("*a*\n"), hash("**a**\n"));
    assert_ne!(hash("[a](x)\n"), hash("[a](y)\n"));
    assert_ne!(hash("```rust\na\n```\n"), hash("```ts\na\n```\n"));
    assert_ne!(hash("| a |\n|---|\n| 1 |\n"), hash("| a |\n|--:|\n| 1 |\n"));
    assert_ne!(hash("> a\n"), hash("> [!NOTE]\n> a\n"));
    assert_ne!(hash("<u>a</u> b\n"), hash("<mark>a</mark> b\n"));
    assert_ne!(hash("<img src=a>\n"), hash("<img src=a width=9>\n"));
    assert_ne!(
        hash("<div align=center>a</div>\n"),
        hash("<div align=right>a</div>\n")
    );
    assert_ne!(
        hash("<details>a</details>\n"),
        hash("<details open>a</details>\n")
    );
    assert_eq!(
        hash("text\n"),
        hash("\n\n\ntext\n"),
        "position does not count"
    );
}

#[test]
fn footnotes_are_numbered_in_order_of_first_reference() {
    let document = markdown::parse(
        "Second[^b] then first[^a] and again[^b], and a ghost[^ghost].\n\n[^a]: A.\n[^b]: B.\n[^unused]: U.\n",
    );
    let numbers = FootnoteNumbers::collect(&document);
    assert_eq!(numbers.number("b"), Some(1));
    assert_eq!(numbers.number("a"), Some(2));
    assert_eq!(
        numbers.number("unused"),
        Some(3),
        "unreferenced ones come last"
    );
    assert_eq!(numbers.number("ghost"), None, "no definition, no number");
    assert_eq!(numbers.len(), 3);
    assert!(!numbers.is_empty());
}

#[test]
fn renumbering_a_footnote_changes_the_key_of_blocks_that_show_it() {
    let before = keys_of("Text[^a].\n\nOther.\n\n[^a]: A.\n[^b]: B.\n");
    let after = keys_of("New[^b].\n\nText[^a].\n\nOther.\n\n[^a]: A.\n[^b]: B.\n");
    // "Text[^a]." now shows [2] instead of [1].
    assert_ne!(before[0], after[1]);
    assert_eq!(
        before[1], after[2],
        "a block without footnotes is unaffected"
    );
}

fn first_list(source: &str) -> markdown::List {
    match markdown::parse(source).blocks.remove(0).kind {
        BlockKind::List(list) => list,
        other => panic!("expected a list, got {other:?}"),
    }
}

#[test]
fn ordered_lists_count_from_their_start() {
    let list = first_list("7. a\n8. b\n9. c\n");
    assert_eq!(
        list_markers(&list, 0),
        [
            ListMarker::Number(7),
            ListMarker::Number(8),
            ListMarker::Number(9)
        ]
    );
    assert_eq!(ListMarker::Number(7).text(), "7.");
    // The numbers written in the source after the first do not matter.
    let list = first_list("3. a\n3. b\n1. c\n");
    assert_eq!(
        list_markers(&list, 0)
            .iter()
            .map(ListMarker::text)
            .collect::<Vec<_>>(),
        ["3.", "4.", "5."]
    );
    let list = first_list("0. a\n1. b\n");
    assert_eq!(list_markers(&list, 0)[0], ListMarker::Number(0));
}

#[test]
fn bullets_change_with_depth_and_tasks_show_checkboxes() {
    let list = first_list("- a\n- b\n");
    assert_eq!(list_markers(&list, 0), [ListMarker::Bullet { depth: 0 }; 2]);
    let texts: Vec<String> = (0..4)
        .map(|depth| ListMarker::Bullet { depth }.text())
        .collect();
    assert_ne!(texts[0], texts[1]);
    assert_ne!(texts[1], texts[2]);
    assert_eq!(texts[0], texts[3], "the glyphs repeat");

    let list = first_list("- [x] done\n- [ ] open\n- plain\n");
    assert_eq!(
        list_markers(&list, 1),
        [
            ListMarker::Task(true),
            ListMarker::Task(false),
            ListMarker::Bullet { depth: 1 }
        ]
    );
    let list = first_list("1. [x] done\n2. plain\n");
    assert_eq!(
        list_markers(&list, 0),
        [ListMarker::Task(true), ListMarker::Number(2)]
    );
}

fn first_table(source: &str) -> markdown::Table {
    match markdown::parse(source).blocks.remove(0).kind {
        BlockKind::Table(table) => table,
        other => panic!("expected a table, got {other:?}"),
    }
}

#[test]
fn a_table_grid_has_one_column_per_alignment() {
    let table =
        first_table("| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n");
    let grid = table_grid(&table);
    assert_eq!(grid.columns(), 3);
    assert_eq!(
        grid.alignments,
        [Alignment::Left, Alignment::Center, Alignment::Right]
    );
    let places: Vec<_> = grid
        .cells
        .iter()
        .map(|cell| (cell.row, cell.column, cell.header))
        .collect();
    let expected: Vec<_> = (0..3)
        .flat_map(|row| (0..3).map(move |column| (row, column, row == 0)))
        .collect();
    assert_eq!(places, expected);
    assert!(grid.cells.iter().all(|cell| cell.cell.is_some()));
}

#[test]
fn table_rows_are_padded_and_cut_to_the_column_count() {
    let mut table = first_table("| a | b |\n|---|---|\n| 1 | 2 |\n");
    // Rows of other lengths, as a lenient parser could deliver them.
    let cell = table.rows[0].cells[0].clone();
    table.rows.push(markdown::TableRow {
        cells: vec![cell.clone()],
        ..Default::default()
    });
    table.rows.push(markdown::TableRow {
        cells: vec![cell.clone(), cell.clone(), cell],
        ..Default::default()
    });
    let grid = table_grid(&table);
    assert_eq!(grid.columns(), 2);
    let row = |row: usize| -> Vec<bool> {
        let cells = grid.cells.iter().filter(|cell| cell.row == row);
        cells.map(|cell| cell.cell.is_some()).collect()
    };
    assert_eq!(row(2), [true, false], "the missing cell is empty");
    assert_eq!(row(3), [true, true], "the surplus cell is dropped");

    table.alignments.clear();
    let grid = table_grid(&table);
    assert_eq!(grid.columns(), 2, "falls back to the header");
    assert_eq!(grid.alignments, [Alignment::None; 2]);
}

#[test]
fn wide_and_tall_cells_cover_the_grid_once() {
    let table = first_table(
        "<table><tr><th rowspan=2>a</th><th colspan=9>b</th></tr><tr><td>c</td><td rowspan=0>d</td></tr><tr><td>e</td></tr><tr></tr><tr><td colspan=2>f</td></tr></table>\n",
    );
    let grid = table_grid(&table);
    assert_eq!(grid.columns(), 3);
    let places: Vec<_> = grid
        .cells
        .iter()
        .map(|cell| (cell.row, cell.column, cell.row_span, cell.col_span))
        .collect();
    assert_eq!(
        places,
        [
            (0, 0, 2, 1),
            (0, 1, 1, 2),
            (1, 1, 1, 1),
            (1, 2, 3, 1),
            (2, 0, 1, 1),
            (2, 1, 1, 1),
            (3, 0, 1, 2),
        ],
        "a row without cells is no row"
    );
    assert!(grid.cells[5].cell.is_none(), "the place next to e is empty");
}

#[test]
fn highlighted_lines_are_ranges_of_the_code() {
    let code = "one\n\nthree\r\nfour";
    assert_eq!(lines_of(code, &[2..=3, 3..=3, 9..=12]), [4..4, 5..11]);
    let last = lines_of(code, &[3..=3, 4..=usize::MAX]);
    assert_eq!(last, [5..11, 12..16]);
    assert!(lines_of(code, &[]).is_empty());
}

fn paragraph_text(source: &str) -> InlineText {
    let document = markdown::parse(source);
    let footnotes = FootnoteNumbers::collect(&document);
    match &document.blocks[0].kind {
        BlockKind::Paragraph(inlines) => {
            match flatten(inlines, &footnotes).remove(0) {
                Segment::Text(text) => text,
                Segment::Images(_) => panic!("expected text first"),
            }
        }
        other => panic!("expected a paragraph, got {other:?}"),
    }
}

#[test]
fn links_have_the_byte_ranges_of_their_text() {
    let text = paragraph_text(
        "Go to [the **bold** site](https://a.example) or [b](#frag), ok.\n",
    );
    assert_eq!(text.text, "Go to the bold site or b, ok.");
    assert_eq!(text.links.len(), 2);
    assert_eq!(text.link_text(0), "the bold site");
    assert_eq!(text.link_text(1), "b");
    assert_eq!(text.links[0].range, 6..19);
    assert_eq!(text.links[1].range, 23..24);

    assert_eq!(text.link_at(0), None);
    assert_eq!(text.link_at(5), None);
    assert_eq!(text.link_at(6), Some(0));
    assert_eq!(
        text.link_at(12),
        Some(0),
        "the bold part belongs to the link"
    );
    assert_eq!(text.link_at(18), Some(0));
    assert_eq!(text.link_at(19), None, "the end is exclusive");
    assert_eq!(text.link_at(23), Some(1));
    assert_eq!(text.link_at(24), None);

    match &text.links[0].action {
        LinkAction::Link(link) => assert_eq!(link.destination, "https://a.example"),
        other => panic!("unexpected action {other:?}"),
    }
    // Every run inside a link refers to it.
    for run in &text.runs {
        let expected = text.link_at(run.range.start);
        assert_eq!(run.style.link, expected, "run {run:?}");
    }
}

#[test]
fn runs_cover_the_text_without_overlap() {
    let text = paragraph_text("a *b **c** d* `e` ~~f~~ <i>g</i> $h$ i\n");
    let mut at = 0;
    for run in &text.runs {
        assert_eq!(run.range.start, at, "runs are contiguous");
        assert!(run.range.end > run.range.start);
        at = run.range.end;
    }
    assert_eq!(at, text.text.len());

    let style_of = |needle: &str| {
        let index = text.text.find(needle).unwrap();
        text.runs
            .iter()
            .find(|run| run.range.contains(&index))
            .unwrap()
            .style
    };
    assert!(style_of("b").italic && !style_of("b").bold);
    assert!(style_of("c").italic && style_of("c").bold);
    assert!(style_of("e").code);
    assert!(style_of("f").strikethrough);
    assert!(style_of("g").italic);
    assert!(style_of("h").math);
    assert_eq!(style_of("a"), InlineStyle::default());
}

#[test]
fn breaks_become_spaces_and_newlines() {
    let text = paragraph_text("one\ntwo\\\nthree\n");
    assert_eq!(text.text, "one two\nthree");
}

#[test]
fn footnote_references_become_numbered_links() {
    let text = paragraph_text("A[^x] and B[^nope].\n\n[^x]: Note.\n");
    assert_eq!(text.text, "A[1] and B[^nope].");
    assert_eq!(text.links.len(), 1);
    assert_eq!(text.link_text(0), "[1]");
    assert_eq!(text.links[0].action, LinkAction::Footnote("x".to_string()));
    let run = text
        .runs
        .iter()
        .find(|run| run.style.footnote)
        .expect("a footnote run");
    assert_eq!(&text.text[run.range.clone()], "[1]");
}

#[test]
fn images_split_inline_content_into_segments() {
    let document = markdown::parse(
        "Before ![one](1.png) ![two](2.png)\n[![three](3.png) text](https://l.example) after\n",
    );
    let BlockKind::Paragraph(inlines) = &document.blocks[0].kind else {
        panic!("expected a paragraph");
    };
    let segments = flatten(inlines, &FootnoteNumbers::default());
    assert_eq!(segments.len(), 3, "{segments:#?}");
    let Segment::Text(before) = &segments[0] else {
        panic!("text first");
    };
    assert_eq!(before.text, "Before");
    let Segment::Images(images) = &segments[1] else {
        panic!("images second");
    };
    assert_eq!(
        images
            .iter()
            .map(|image| image.image.alt.as_str())
            .collect::<Vec<_>>(),
        ["one", "two", "three"],
        "images separated by whitespace only share a row"
    );
    assert!(images[0].link.is_none());
    assert_eq!(
        images[2]
            .link
            .as_ref()
            .map(|link| link.destination.as_str()),
        Some("https://l.example")
    );
    let Segment::Text(after) = &segments[2] else {
        panic!("text third");
    };
    assert_eq!(after.text.trim(), "text after");
    assert_eq!(after.links.len(), 1, "the link continues after the image");
    assert_eq!(after.link_text(0).trim(), "text");
}

#[test]
fn a_line_break_after_images_ends_their_row() {
    let document = markdown::parse(
        "![a](a.png) ![b](b.png)<br>![c](c.png)<br>\ntext<br>more\n",
    );
    let BlockKind::Paragraph(inlines) = &document.blocks[0].kind else {
        panic!("{:?}", document.blocks);
    };
    let shown: Vec<String> = flatten(inlines, &FootnoteNumbers::default())
        .into_iter()
        .map(|segment| match segment {
            Segment::Text(text) => text.text,
            Segment::Images(images) => format!("{} images", images.len()),
        })
        .collect();
    assert_eq!(shown, ["2 images", "1 images", "text\nmore"]);
}

#[test]
fn flatten_text_keeps_alt_text_and_link_ranges() {
    let document = markdown::parse("| a ![pic](p.png) [l](x) |\n|---|\n| 1 |\n");
    let BlockKind::Table(table) = &document.blocks[0].kind else {
        panic!("expected a table");
    };
    let text =
        flatten_text(&table.header.cells[0].content, &FootnoteNumbers::default());
    assert_eq!(text.text, "a pic l");
    assert_eq!(text.links.len(), 1);
    assert_eq!(text.link_text(0), "l");
    assert_eq!(text.link_at(text.text.len() - 1), Some(0));
    for run in &text.runs {
        assert_eq!(run.style.link, text.link_at(run.range.start));
    }
}

#[test]
fn the_theme_maps_to_mermaid_options() {
    let theme = MarkdownTheme {
        background: Color::from_rgb8(1, 2, 3),
        text: Color::from_rgb8(10, 20, 30),
        dim_text: Color::from_rgb8(40, 50, 60),
        code_block_background: Color::from_rgb8(70, 80, 90),
        link: Color::from_rgba8(100, 110, 120, 200),
        font_size: 17.0,
        ..MarkdownTheme::dark()
    };
    let options = theme.mermaid_options();
    assert!(options.dark);
    assert!(!options.paint_background, "the host paints the background");
    assert_eq!(options.background, mermaid::Color::rgb(1, 2, 3));
    assert_eq!(options.foreground, mermaid::Color::rgb(10, 20, 30));
    assert_eq!(options.line, mermaid::Color::rgb(40, 50, 60));
    assert_eq!(options.node_fill, mermaid::Color::rgb(70, 80, 90));
    assert_eq!(options.accent, mermaid::Color::rgba(100, 110, 120, 200));
    assert_eq!(options.font_size, 17.0);
    assert_eq!(options.max_width, mermaid::RenderOptions::dark().max_width);
    assert_eq!(
        options.time_limit,
        mermaid::RenderOptions::dark().time_limit
    );

    // The renderer rejects font sizes outside 10 to 24 pixels.
    for (size, expected) in [(4.0, 10.0), (40.0, 24.0), (f32::NAN, 14.0)] {
        let theme = MarkdownTheme {
            font_size: size,
            ..MarkdownTheme::dark()
        };
        assert_eq!(theme.mermaid_options().font_size, expected);
        if size.is_finite() {
            mermaid::render("graph TD; A-->B;", &theme.mermaid_options())
                .expect("renders at a clamped font size");
        }
    }

    assert!(!MarkdownTheme::light().mermaid_options().dark);
    assert_ne!(
        MarkdownTheme::light().mermaid_options(),
        MarkdownTheme::dark().mermaid_options()
    );
    // Fields diagrams do not use leave the options, and so the cache key, alone.
    let other = MarkdownTheme {
        heading: Color::from_rgb8(9, 9, 9),
        block_spacing: 99.0,
        ..theme.clone()
    };
    assert_eq!(other.mermaid_options(), options);
}

#[test]
fn headings_scale_with_their_level() {
    let theme = MarkdownTheme {
        font_size: 10.0,
        heading_scale: [2.0, 1.5, 1.25, 1.0, 0.9, 0.8],
        ..MarkdownTheme::light()
    };
    assert_eq!(theme.heading_font_size(1), 20.0);
    assert_eq!(theme.heading_font_size(2), 15.0);
    assert_eq!(theme.heading_font_size(3), 12.5);
    assert_eq!(theme.heading_font_size(6), 8.0);
    assert_eq!(theme.heading_font_size(0), 20.0, "clamped to level 1");
    assert_eq!(theme.heading_font_size(9), 8.0, "clamped to level 6");
    let broken = MarkdownTheme {
        heading_scale: [0.0, f32::NAN, -1.0, 1.0, 1.0, 1.0],
        ..theme
    };
    assert_eq!(broken.heading_font_size(1), 10.0);
    assert_eq!(broken.heading_font_size(2), 10.0);
    assert_eq!(broken.heading_font_size(3), 10.0);

    for theme in [MarkdownTheme::dark(), MarkdownTheme::light()] {
        let sizes: Vec<f32> = (1..=6)
            .map(|level| theme.heading_font_size(level))
            .collect();
        assert!(sizes.windows(2).all(|pair| pair[0] >= pair[1]), "{sizes:?}");
        assert!(sizes[0] > theme.font_size);
        assert_ne!(theme.text, Color::TRANSPARENT);
        assert_ne!(
            theme.alerts.color(markdown::AlertKind::Warning),
            Color::TRANSPARENT
        );
    }
    assert_eq!(MarkdownTheme::default(), MarkdownTheme::dark());
}

#[test]
fn lines_and_offsets_map_to_each_other() {
    let extents = [
        BlockExtent {
            start_line: 0,
            end_line: 0,
            top: 10.0,
            bottom: 40.0,
        },
        BlockExtent {
            start_line: 2,
            end_line: 11,
            top: 50.0,
            bottom: 250.0,
        },
        BlockExtent {
            start_line: 14,
            end_line: 14,
            top: 260.0,
            bottom: 280.0,
        },
    ];
    assert_eq!(offset_of_line(&extents, 0), Some(10.0));
    assert_eq!(
        offset_of_line(&extents, 1),
        Some(40.0),
        "blank line: end of the block before"
    );
    assert_eq!(offset_of_line(&extents, 2), Some(50.0));
    assert_eq!(
        offset_of_line(&extents, 7),
        Some(150.0),
        "interpolated inside the block"
    );
    assert_eq!(offset_of_line(&extents, 14), Some(260.0));
    assert_eq!(offset_of_line(&extents, 99), Some(280.0));
    assert_eq!(offset_of_line(&[], 3), None);

    assert_eq!(line_at_offset(&extents, 0.0), Some(0));
    assert_eq!(line_at_offset(&extents, 10.0), Some(0));
    assert_eq!(
        line_at_offset(&extents, 45.0),
        Some(2),
        "in the gap: the next block"
    );
    assert_eq!(line_at_offset(&extents, 150.0), Some(7));
    assert_eq!(line_at_offset(&extents, 249.9), Some(11));
    assert_eq!(line_at_offset(&extents, 270.0), Some(14));
    assert_eq!(line_at_offset(&extents, 5000.0), Some(14));
    assert_eq!(line_at_offset(&[], 0.0), None);

    for line in [0, 2, 3, 7, 11, 14] {
        let offset = offset_of_line(&extents, line).unwrap();
        assert_eq!(line_at_offset(&extents, offset + 0.01), Some(line));
    }
}

#[test]
fn svg_images_are_told_from_raster_images() {
    assert_eq!(
        sniff_image_format(b"<svg xmlns=\"x\"></svg>"),
        ImageFormat::Svg
    );
    assert_eq!(
        sniff_image_format(
            b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n<!-- c -->\n<svg></svg>"
        ),
        ImageFormat::Svg
    );
    assert_eq!(
        sniff_image_format(b"\x89PNG\r\n\x1a\n...."),
        ImageFormat::Raster
    );
    assert_eq!(
        sniff_image_format(b"<?xml version=\"1.0\"?><plist/>"),
        ImageFormat::Raster
    );
    assert_eq!(sniff_image_format(b""), ImageFormat::Raster);
}

fn resolved() -> Resolved {
    Resolved::new(test_theme())
}

#[test]
fn a_text_spec_carries_decorations_links_and_highlights() {
    let theme = resolved();
    let text = paragraph_text("plain `code` ~~gone~~ [link](x)\n");
    let spec = build_spec(&theme, &text, TextKind::Body(Tone::Body), None, &[]);
    assert_eq!(spec.text, "plain code gone link");
    assert_eq!(spec.wrap, crate::text::Wrap::Anywhere);
    assert_eq!(spec.selection, theme.theme.selection);
    assert_eq!(
        spec.backgrounds,
        [(6..10, theme.theme.inline_code_background)]
    );
    assert_eq!(spec.strikes.len(), 1);
    assert_eq!(spec.strikes[0].range, 11..15);
    assert_eq!(spec.strikes[0].color, theme.theme.text);
    assert_eq!(spec.links.len(), 1);
    assert_eq!(spec.links[0], 16..20);
    assert_eq!(
        spec.attrs.get_span(17).get_color(),
        Some(theme.theme.link),
        "links are coloured"
    );
    assert_eq!(spec.attrs.get_span(0).get_color(), Some(theme.theme.text));
    assert_eq!(
        spec.attrs.get_span(7).get_color(),
        Some(theme.theme.code_text)
    );

    // Code does not wrap; highlight ranges colour it, bad ranges are ignored.
    let code = InlineText::plain("let é = 1;");
    let red = Color::from_rgb8(255, 0, 0);
    let spec = build_spec(
        &theme,
        &code,
        TextKind::Code,
        None,
        &[(0..3, red), (4..5, red), (8..400, red), (3..3, red)],
    );
    assert_eq!(spec.wrap, crate::text::Wrap::None);
    assert_eq!(spec.attrs.get_span(1).get_color(), Some(red));
    assert_eq!(
        spec.attrs.get_span(4).get_color(),
        Some(theme.theme.code_text),
        "a range that splits a character is ignored"
    );
    assert_eq!(
        spec.attrs.get_span(9).get_color(),
        Some(theme.theme.code_text)
    );

    let heading = build_spec(
        &theme,
        &InlineText::plain("Title"),
        TextKind::Heading(1),
        None,
        &[],
    );
    assert_eq!(
        heading.attrs.defaults().get_color(),
        Some(theme.theme.heading)
    );
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

fn register_fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut fonts = floem::text::FONT_CONTEXT.lock();
        fonts.collection.register_fonts(SANS.to_vec().into(), None);
        fonts.collection.register_fonts(MONO.to_vec().into(), None);
    });
}

fn test_theme() -> MarkdownTheme {
    MarkdownTheme {
        prose_font_family: "DejaVu Sans".to_string(),
        monospace_font_family: "DejaVu Sans Mono".to_string(),
        ..MarkdownTheme::dark()
    }
}

type Clicks = Rc<RefCell<Vec<(LinkTarget, String)>>>;

/// A Markdown view in a headless window.
struct Fixture {
    harness: HeadlessHarness,
    view: ViewId,
    document: RwSignal<Rc<Document>>,
    theme: RwSignal<MarkdownTheme>,
    scroll: MarkdownScroll,
    clicks: Clicks,
    copied: Rc<RefCell<Vec<String>>>,
}

impl Fixture {
    fn new(source: &str, width: f64, height: f64) -> Self {
        Self::with(source, width, height, |callbacks| callbacks)
    }

    fn with(
        source: &str,
        width: f64,
        height: f64,
        configure: impl FnOnce(MarkdownCallbacks) -> MarkdownCallbacks,
    ) -> Self {
        register_fonts();
        let root = TestRoot::new();
        let document = RwSignal::new(Rc::new(markdown::parse(source)));
        let theme = RwSignal::new(test_theme());
        let scroll = MarkdownScroll::new();
        let clicks: Clicks = Rc::default();
        let copied: Rc<RefCell<Vec<String>>> = Rc::default();
        let callbacks = {
            let clicks = clicks.clone();
            let copied = copied.clone();
            configure(
                MarkdownCallbacks::new()
                    .on_link(move |target, link| {
                        clicks.borrow_mut().push((target, link.destination.clone()));
                    })
                    .copy_text(move |text| copied.borrow_mut().push(text))
                    .diagram_cache(std::sync::Arc::new(mermaid::DiagramCache::new(
                        16,
                    ))),
            )
        };
        let view = markdown_view_with_scroll(
            move || document.get(),
            move || theme.get(),
            callbacks,
            scroll.clone(),
        )
        .into_view();
        let id = view.view_id();
        let harness = HeadlessHarness::new_with_size(root, view, width, height);
        let mut fixture = Self {
            harness,
            view: id,
            document,
            theme,
            scroll,
            clicks,
            copied,
        };
        fixture.pump();
        fixture
    }

    /// Runs updates and layout until nothing is left to do, including the
    /// diagrams rendered on other threads.
    fn pump(&mut self) {
        self.harness.rebuild();
        self.harness.settle().expect("the view settles");
        self.harness.rebuild();
    }

    fn set_source(&mut self, source: &str) {
        self.document.set(Rc::new(markdown::parse(source)));
        self.pump();
    }

    fn all(&self) -> Vec<ViewId> {
        fn collect(id: ViewId, out: &mut Vec<ViewId>) {
            out.push(id);
            for child in id.children() {
                collect(child, out);
            }
        }
        let mut out = Vec::new();
        collect(self.view, &mut out);
        out
    }

    /// Views whose debug name starts with `prefix`, in document order.
    fn named(&self, prefix: &str) -> Vec<ViewId> {
        self.all()
            .into_iter()
            .filter(|id| id.debug_name().starts_with(prefix))
            .collect()
    }

    /// The text view showing exactly `text`.
    fn text(&self, text: &str) -> ViewId {
        let name = format!("MdText: {text:?}");
        let found = self.named(&name);
        assert_eq!(
            found.len(),
            1,
            "one text view showing {text:?}: {}",
            self.dump()
        );
        found[0]
    }

    /// How far the document can be scrolled, in each direction.
    fn overflow(&self) -> (f32, f32) {
        let layout = self
            .view
            .taffy_layout(self.view.taffy_node())
            .expect("the view is laid out");
        (layout.scroll_width(), layout.scroll_height())
    }

    fn center(&self, id: ViewId) -> Point {
        id.visual_rect_no_clip().center()
    }

    fn click(&mut self, id: ViewId) {
        let point = self.center(id);
        self.harness.click(point.x, point.y);
        self.pump();
    }

    fn dump(&self) -> String {
        fn walk(id: ViewId, depth: usize, out: &mut String) {
            let rect = id.layout_rect_in_parent();
            out.push_str(&format!(
                "{}{} [{:.0},{:.0} {:.0}x{:.0}]\n",
                "  ".repeat(depth),
                id.debug_name(),
                rect.x0,
                rect.y0,
                rect.width(),
                rect.height()
            ));
            for child in id.children() {
                walk(child, depth + 1, out);
            }
        }
        let mut out = String::from("\n");
        walk(self.view, 0, &mut out);
        out
    }

    /// The accessibility tree as lines of `role "label" = "value"`, indented.
    fn accessibility(&self) -> String {
        let update = floem::accessibility::tree_update(self.harness.root_id());
        let nodes: std::collections::HashMap<_, _> =
            update.nodes.iter().cloned().collect();
        fn walk(
            id: floem::accesskit::NodeId,
            nodes: &std::collections::HashMap<
                floem::accesskit::NodeId,
                floem::accesskit::Node,
            >,
            depth: usize,
            out: &mut String,
        ) {
            let Some(node) = nodes.get(&id) else {
                return;
            };
            out.push_str(&"  ".repeat(depth));
            out.push_str(&format!("{:?}", node.role()));
            if let Some(label) = node.label() {
                out.push_str(&format!(" {label:?}"));
            }
            if let Some(value) = node.value() {
                out.push_str(&format!(" = {value:?}"));
            }
            if let Some(level) = node.level() {
                out.push_str(&format!(" level={level}"));
            }
            if let Some(url) = node.url() {
                out.push_str(&format!(" url={url:?}"));
            }
            out.push('\n');
            for child in node.children() {
                walk(*child, nodes, depth + 1, out);
            }
        }
        let mut out = String::new();
        walk(
            update.tree.as_ref().map_or(update.focus, |tree| tree.root),
            &nodes,
            0,
            &mut out,
        );
        out
    }
}

#[test]
fn every_kind_of_block_is_built_and_painted() {
    let mut fixture = Fixture::new(SHOWCASE, 800.0, 600.0);
    fixture.harness.paint();
    let dump = fixture.dump();
    for name in [
        "MarkdownMetadata",
        "MarkdownHeading",
        "MarkdownList",
        "MarkdownTaskMarker",
        "MarkdownTableScroll",
        "MarkdownTable ",
        "MarkdownTableCell",
        "MarkdownBlockQuote",
        "MarkdownAlert",
        "MarkdownCodeBlock",
        "MarkdownCopyButton",
        "MermaidDiagram",
        "MermaidError",
        "MarkdownImage",
        "MarkdownMath",
        "MarkdownRule",
        "MarkdownFootnote",
        "MarkdownLink",
        "MarkdownAligned",
        "MarkdownDetails",
        "MarkdownSummary",
        "floem::views::svg::Svg",
    ] {
        assert!(dump.contains(name), "no {name} in {dump}");
    }
    assert_eq!(fixture.named("MarkdownAlert").len(), 5);
    assert_eq!(fixture.named("MarkdownTaskMarker").len(), 3);
    assert_eq!(fixture.named("MermaidDiagram").len(), 3);
    assert_eq!(fixture.named("MermaidError").len(), 1);
    assert_eq!(fixture.named("MarkdownFootnote").len(), 2);
    // Texts of the special blocks.
    fixture.text("Markdown showcase");
    fixture.text("author");
    fixture.text("markdown_view");
    assert_eq!(fixture.named("MarkdownFormula").len(), 1);
    fixture.text("Centred HTML block");
    fixture.text("Folded away");
    fixture.text("An indented code block\nwith two lines.");
    fixture.text("A missing image");
    fixture.text("Warning");
    fixture.text("5.");
    fixture.text("7.");
    // Footnote references show their numbers.
    assert!(dump.contains("footnote[1] and another one[2]."), "{dump}");
    // No block is wider than the window.
    for id in fixture.named("Markdown") {
        let rect = id.layout_rect_in_parent();
        assert!(
            rect.width() <= 800.0,
            "{} is {} wide",
            id.debug_name(),
            rect.width()
        );
    }
}

/// The example in `extra` is there to see by eye what the preview renders: every kind of block
/// and formatting has to be in it.
#[test]
fn the_example_document_has_everything_and_is_painted() {
    let document = markdown::parse(EXAMPLE);
    let kinds: std::collections::HashSet<_> = document
        .walk()
        .map(|entry| std::mem::discriminant(&entry.block.kind))
        .collect();
    assert_eq!(kinds.len(), 15, "a kind of block is missing");
    for anchor in [
        "2-blocks",
        "own-id",
        "html-anchor",
        "6-what-is-not-rendered",
    ] {
        assert!(document.resolve_anchor(anchor).is_some(), "{anchor}");
    }
    let mut fixture = Fixture::new(EXAMPLE, 900.0, 700.0);
    fixture.harness.paint();
    assert_eq!(fixture.named("MarkdownAlert").len(), 5);
    assert_eq!(fixture.named("MarkdownDetails ").len(), 3);
    assert_eq!(fixture.named("MermaidDiagram").len(), 4);
    assert_eq!(fixture.named("MermaidError").len(), 1);
    assert_eq!(fixture.overflow().0, 0.0, "nothing is wider than the view");
}

#[test]
fn a_table_lays_its_columns_out_left_to_right() {
    let fixture = Fixture::new(
        "| Name | Count | Note |\n|:-----|------:|:----:|\n| apple | 1 | red |\n| kiwi | 22 | green and hairy |\n",
        800.0,
        600.0,
    );
    let cells = fixture.named("MarkdownTableCell");
    assert_eq!(cells.len(), 9, "3 columns x (header + 2 rows)");
    let rects: Vec<_> = cells.iter().map(|id| id.layout_rect_in_parent()).collect();
    for row in rects.chunks(3) {
        assert_eq!(row[0].y0, row[1].y0, "cells of a row share their top");
        assert_eq!(row[1].y0, row[2].y0);
        assert!(
            row[0].x1 <= row[1].x0 + 0.5,
            "columns go left to right: {row:?}"
        );
        assert!(row[1].x1 <= row[2].x0 + 0.5);
        assert_eq!(
            row[0].height(),
            row[1].height(),
            "cells of a row are equally tall"
        );
    }
    for column in 0..3 {
        assert_eq!(rects[column].x0, rects[column + 3].x0, "columns line up");
        assert_eq!(rects[column].width(), rects[column + 6].width());
    }
    assert!(rects[0].y1 <= rects[3].y0 + 0.5, "rows go top to bottom");
    assert!(rects[3].y1 <= rects[6].y0 + 0.5);

    // Alignment: the left-aligned names start at the same place, the
    // right-aligned numbers end at the same place (the digits of the test
    // font are equally wide), the centred notes share their middle.
    let mut fixture = fixture;
    let record = fixture.harness.paint_record();
    let glyph_xs = |text: &str| -> Vec<f64> {
        record
            .draws_of(fixture.text(text))
            .filter_map(|draw| match draw {
                floem::paint::PaintEntry::Glyphs { glyphs, .. } => {
                    Some(glyphs.clone())
                }
                _ => None,
            })
            .flatten()
            .map(|glyph| glyph.baseline.x)
            .collect()
    };
    let first = |text: &str| glyph_xs(text)[0];
    let last = |text: &str| *glyph_xs(text).last().unwrap();
    assert_eq!(first("apple"), first("kiwi"));
    assert_eq!(first("apple"), first("Name"));
    assert!(
        (last("1") - last("22")).abs() < 0.01,
        "{} {}",
        last("1"),
        last("22")
    );
    assert!(first("1") > first("22") + 5.0);
    let cell = |text: &str| fixture.text(text).visual_rect_no_clip();
    let slack_left = first("red") - cell("red").x0;
    let slack_right = cell("red").x1 - last("red");
    assert!(slack_left > 20.0, "centred, not left aligned: {slack_left}");
    assert!(
        (slack_left - slack_right).abs() < 12.0,
        "{slack_left} {slack_right}"
    );
}

#[test]
fn a_wide_table_scrolls_instead_of_widening_the_document() {
    let cell = "a fairly long table cell";
    let header = (0..12).map(|_| cell).collect::<Vec<_>>().join(" | ");
    let rule = (0..12).map(|_| "---").collect::<Vec<_>>().join(" | ");
    let fixture = Fixture::new(
        &format!("| {header} |\n| {rule} |\n| {header} |\n"),
        500.0,
        400.0,
    );
    let scroll = fixture.named("MarkdownTableScroll")[0];
    let table = fixture.named("MarkdownTable ")[0];
    let viewport = scroll.layout_rect_in_parent().width();
    let content = table.layout_rect_in_parent().width();
    assert!(
        viewport <= 500.0,
        "the scroll view fits the window: {viewport}"
    );
    assert!(
        content > viewport,
        "the table is wider than its viewport: {content} > {viewport}"
    );
    // Columns shrink to their longest word, not to single letters.
    let word = fixture.named("MdText: \"a fairly long table cell\"")[0]
        .layout_rect_in_parent();
    assert!(
        word.width() >= 35.0,
        "a column keeps its words whole: {word:?}"
    );
    assert!(word.height() > 40.0, "the cell text wraps: {word:?}");
}

#[test]
fn a_diagram_keeps_its_aspect_ratio_and_is_never_scaled_up() {
    let diagram = "flowchart LR\n    A[One] --> B[Two] --> C[Three] --> D[Four]\n";
    let source = format!("```mermaid\n{diagram}```\n");
    let source = source.as_str();
    let natural = mermaid::render(diagram, &test_theme().mermaid_options())
        .expect("the diagram renders");
    let ratio = f64::from(natural.width / natural.height);
    assert!(
        natural.width > 300.0 && natural.width < 900.0,
        "wider than the narrow window, narrower than the wide one: {}",
        natural.width
    );

    // Wide window: natural size.
    let fixture = Fixture::new(source, 1200.0, 600.0);
    let svg = fixture.named("floem::views::svg::Svg")[0];
    let rect = svg.layout_rect_in_parent();
    assert!(
        (rect.width() - f64::from(natural.width)).abs() < 1.0,
        "{rect:?}"
    );
    assert!(
        (rect.height() - f64::from(natural.height)).abs() < 1.0,
        "{rect:?}"
    );
    drop(fixture);

    // Narrow window: scaled down with the same aspect ratio.
    let fixture = Fixture::new(source, 300.0, 600.0);
    let svg = fixture.named("floem::views::svg::Svg")[0];
    let rect = svg.layout_rect_in_parent();
    let available = 300.0 - 2.0 * f64::from(test_theme().document_padding);
    assert!(
        (rect.width() - available).abs() < 1.0,
        "fills the width: {rect:?}"
    );
    assert!(
        (rect.width() / rect.height() - ratio).abs() < 0.02,
        "aspect ratio {} is not {ratio}",
        rect.width() / rect.height()
    );
    assert_eq!(
        fixture.overflow(),
        (0.0, 0.0),
        "the document scrolls no further than the scaled diagram"
    );
}

#[test]
fn a_failed_diagram_shows_the_error_and_its_source() {
    let fixture =
        Fixture::new("```mermaid\nthis is not a diagram\n```\n", 600.0, 400.0);
    assert_eq!(fixture.named("MermaidError").len(), 1, "{}", fixture.dump());
    fixture.text("Mermaid diagram could not be rendered");
    fixture.text("this is not a diagram");
    let message =
        mermaid::render("this is not a diagram\n", &test_theme().mermaid_options())
            .expect_err("not a diagram")
            .to_string();
    fixture.text(&message);
    assert!(fixture.named("floem::views::svg::Svg").is_empty());
}

#[test]
fn clicking_a_link_reports_its_target() {
    let mut fixture = Fixture::new(
        "Start [web](https://example.com/a) and [file](docs/guide.md#install) and [mail](mailto:a@example.com).\n",
        700.0,
        300.0,
    );
    // The link nodes know where the links are after layout, before any paint.
    let links = fixture.named("MarkdownLink");
    assert_eq!(links.len(), 3);
    for link in &links {
        let rect = link.layout_rect_in_parent();
        assert!(
            rect.width() > 5.0 && rect.height() > 5.0,
            "placed: {rect:?}"
        );
    }
    assert!(
        links[0].layout_rect_in_parent().x1 <= links[1].layout_rect_in_parent().x0
    );

    fixture.click(links[1]);
    fixture.click(links[0]);
    assert_eq!(
        *fixture.clicks.borrow(),
        [
            (
                LinkTarget::File {
                    path: "docs/guide.md".to_string(),
                    fragment: Some("install".to_string()),
                },
                "docs/guide.md#install".to_string()
            ),
            (
                LinkTarget::External {
                    url: "https://example.com/a".to_string()
                },
                "https://example.com/a".to_string()
            ),
        ]
    );

    // A click on plain text of the same paragraph is no link click.
    let text = fixture.text("Start web and file and mail.");
    let origin = text.visual_rect_no_clip();
    fixture.harness.click(origin.x0 + 4.0, origin.center().y);
    fixture.pump();
    assert_eq!(fixture.clicks.borrow().len(), 2);
}

#[test]
fn each_line_of_a_wrapped_link_is_clickable() {
    let mut fixture = Fixture::new(
        "Some words before [a link whose text is long enough to wrap onto a second line of the paragraph](https://example.com/long) after.\n",
        260.0,
        400.0,
    );
    fixture.harness.paint();
    fixture.pump();
    let text = fixture.named("MdText: \"Some words before")[0];
    let rect = text.visual_rect_no_clip();
    assert!(rect.height() > 60.0, "the paragraph wraps: {rect:?}");
    // The middle of the second and third lines is inside the link.
    let line = rect.height() / (rect.height() / 21.0).round();
    for index in [1.5, 2.5] {
        fixture
            .harness
            .click(rect.center().x, rect.y0 + line * index);
        fixture.pump();
    }
    assert_eq!(fixture.clicks.borrow().len(), 2, "{}", fixture.dump());
    // The first words are not.
    fixture.harness.click(rect.x0 + 10.0, rect.y0 + line * 0.5);
    fixture.pump();
    assert_eq!(fixture.clicks.borrow().len(), 2);
}

#[test]
fn unchanged_blocks_keep_their_views_when_the_document_changes() {
    let before = "# Title\n\nFirst paragraph.\n\n```mermaid\ngraph TD; A-->B;\n```\n\nLast paragraph.\n";
    let mut fixture = Fixture::new(before, 600.0, 400.0);
    let keys = fixture.scroll.keys();
    assert_eq!(keys.len(), 4);
    let views: Vec<ViewId> = keys
        .iter()
        .map(|key| fixture.scroll.view_of(*key).expect("a view per block"))
        .collect();
    let svg = fixture.named("floem::views::svg::Svg")[0];

    // Type a new paragraph in the middle and change the last one.
    let after = "# Title\n\nFirst paragraph.\n\nTyping here.\n\n```mermaid\ngraph TD; A-->B;\n```\n\nLast paragraph!\n";
    fixture.set_source(after);
    let new_keys = fixture.scroll.keys();
    assert_eq!(new_keys.len(), 5);
    let new_views: Vec<ViewId> = new_keys
        .iter()
        .map(|key| fixture.scroll.view_of(*key).expect("a view per block"))
        .collect();
    assert_eq!(new_views[0], views[0], "the heading kept its view");
    assert_eq!(new_views[1], views[1], "the first paragraph kept its view");
    assert_eq!(new_views[3], views[2], "the diagram kept its view");
    assert_eq!(
        fixture.named("floem::views::svg::Svg"),
        [svg],
        "the diagram was not rendered again"
    );
    assert!(!views.contains(&new_views[2]), "the new paragraph is new");
    assert!(
        !views.contains(&new_views[4]),
        "the edited paragraph is new"
    );
    assert!(!views[3].is_valid(), "the view of the old text is gone");
    fixture.text("Typing here.");
    fixture.text("Last paragraph!");

    // The views are in document order.
    let tops: Vec<f64> = new_views
        .iter()
        .map(|id| id.layout_rect_in_parent().y0)
        .collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "{tops:?}");
}

#[test]
fn a_theme_change_restyles_without_rebuilding_blocks() {
    let mut fixture = Fixture::new(
        "# Title\n\nSome text.\n\n```mermaid\ngraph TD; A-->B;\n```\n",
        600.0,
        400.0,
    );
    let before = fixture.all();
    let heading = fixture.text("Title");
    let height = heading.layout_rect_in_parent().height();
    let svg_before = fixture.named("floem::views::svg::Svg");

    fixture.theme.set(MarkdownTheme {
        font_size: 28.0,
        prose_font_family: "DejaVu Sans".to_string(),
        monospace_font_family: "DejaVu Sans Mono".to_string(),
        ..MarkdownTheme::light()
    });
    fixture.pump();
    fixture.harness.paint();
    assert_eq!(fixture.text("Title"), heading, "the same view");
    assert!(
        heading.layout_rect_in_parent().height() > height * 1.5,
        "the heading grew with the font size"
    );
    // Everything but the diagram picture is the same view as before.
    let after = fixture.all();
    let kept = before.iter().filter(|id| after.contains(id)).count();
    assert!(
        kept >= before.len() - 1,
        "{kept} of {} views kept",
        before.len()
    );
    let svg_after = fixture.named("floem::views::svg::Svg");
    assert_eq!(svg_after.len(), 1, "{}", fixture.dump());
    assert_ne!(
        svg_after, svg_before,
        "the diagram was rendered in the new colours"
    );
}

fn long_document() -> String {
    let mut source = String::from(
        "# Top\n\nJump to the [target](#target-heading) or the note[^n].\n\n",
    );
    for index in 0..40 {
        source
            .push_str(&format!("Paragraph number {index} of the filler text.\n\n"));
    }
    source.push_str("## Target heading\n\nBelow the target.\n\n");
    for index in 0..40 {
        source.push_str(&format!("More filler, paragraph {index}.\n\n"));
    }
    source.push_str("[^n]: The note.\n");
    source
}

#[test]
fn the_scroll_handle_scrolls_to_lines_and_reports_the_first_visible_line() {
    let source = long_document();
    let mut fixture = Fixture::new(&source, 600.0, 300.0);
    assert_eq!(fixture.scroll.first_visible_line(), 0);
    assert_eq!(fixture.scroll.user_scrolled_line(), None);

    let target_line = source
        .lines()
        .position(|line| line == "## Target heading")
        .unwrap();
    assert!(fixture.scroll.scroll_to_line(target_line));
    fixture.pump();
    assert_eq!(fixture.scroll.first_visible_line(), target_line);
    assert_eq!(
        fixture.scroll.user_scrolled_line(),
        None,
        "a requested scroll is not the user's"
    );
    let heading = fixture.text("Target heading");
    let top = heading.visual_rect_no_clip().y0;
    assert!(
        (0.0..40.0).contains(&top),
        "the heading is at the top: {top}"
    );

    // A line between two blocks goes to the block before it.
    let offset = fixture.scroll.offset_of_line(target_line).unwrap();
    assert_eq!(
        fixture.scroll.line_at_offset(offset + 1.0),
        Some(target_line)
    );
    assert!(fixture.scroll.offset_of_line(target_line + 2).unwrap() > offset);

    // Back to the top.
    assert!(fixture.scroll.scroll_to_line(0));
    fixture.pump();
    assert_eq!(fixture.scroll.first_visible_line(), 0);
}

#[test]
fn scrolling_by_the_user_is_reported_as_such() {
    let source = long_document();
    let mut fixture = Fixture::new(&source, 600.0, 300.0);
    // Past the window in which scroll events count as requested.
    std::thread::sleep(std::time::Duration::from_millis(200));
    fixture.harness.scroll_down(300.0, 150.0, 400.0);
    fixture
        .harness
        .advance_clock(std::time::Duration::from_millis(500));
    fixture.pump();
    let line = fixture.scroll.first_visible_line();
    assert!(line > 5, "scrolled down to line {line}");
    assert_eq!(fixture.scroll.user_scrolled_line(), Some(line));
}

#[test]
fn a_held_place_waits_for_the_document_and_ends_when_the_user_scrolls() {
    let source = long_document();
    let mut fixture = Fixture::new("", 600.0, 300.0);
    fixture
        .scroll
        .hold(ScrollPlace::Anchor("target-heading".into()));
    fixture.document.set(Rc::new(markdown::parse(&source)));
    fixture.pump();
    let line_of = |source: &str| {
        let mut lines = source.lines();
        lines.position(|line| line == "## Target heading").unwrap()
    };
    assert_eq!(fixture.scroll.first_visible_line(), line_of(&source));

    // What comes above it does not push it away.
    let longer = format!("{}\n{source}", "New paragraph.\n\n".repeat(20));
    fixture.document.set(Rc::new(markdown::parse(&longer)));
    fixture.pump();
    assert_eq!(fixture.scroll.first_visible_line(), line_of(&longer));

    // Past the window in which scroll events count as requested.
    std::thread::sleep(std::time::Duration::from_millis(200));
    fixture.harness.scroll_down(300.0, 150.0, -400.0);
    fixture
        .harness
        .advance_clock(std::time::Duration::from_millis(500));
    fixture.pump();
    let offset = fixture.scroll.offset();
    fixture.document.set(Rc::new(markdown::parse(&source)));
    fixture.pump();
    assert_ne!(fixture.scroll.first_visible_line(), line_of(&source));
    fixture.scroll.hold(ScrollPlace::Offset(offset / 2.0));
    fixture.pump();
    assert!((fixture.scroll.offset() - offset / 2.0).abs() < 1.0);
}

#[test]
fn anchor_links_and_footnote_references_scroll_the_document() {
    let source = long_document();
    let mut fixture = Fixture::new(&source, 600.0, 300.0);
    fixture.harness.paint();
    fixture.pump();
    let links = fixture.named("MarkdownLink");
    assert_eq!(links.len(), 2);
    let target_line = source
        .lines()
        .position(|line| line == "## Target heading")
        .unwrap();

    fixture.click(links[0]);
    assert_eq!(fixture.scroll.first_visible_line(), target_line);
    assert_eq!(
        *fixture.clicks.borrow(),
        [(
            LinkTarget::Anchor {
                fragment: "target-heading".to_string()
            },
            "#target-heading".to_string()
        )],
        "the click is still reported"
    );

    assert!(fixture.scroll.scroll_to_line(0));
    fixture.pump();
    fixture.click(links[1]);
    let note_line = source.lines().count() - 1;
    let line = fixture.scroll.first_visible_line();
    assert!(
        line > target_line && line <= note_line,
        "scrolled to the end, where the note is: {line}"
    );
    let note = fixture.text("The note.");
    assert!(note.visual_rect().height() > 0.0, "the note is in view");
    assert_eq!(
        fixture.clicks.borrow().len(),
        1,
        "footnotes are not links for the host"
    );

    assert!(fixture.scroll.scroll_to_anchor("top"));
    assert!(!fixture.scroll.scroll_to_anchor("no-such-heading"));
    assert!(fixture.scroll.scroll_to_footnote("n"));
    assert!(!fixture.scroll.scroll_to_footnote("zzz"));
}

#[test]
fn headings_and_links_are_in_the_accessibility_tree() {
    let mut fixture = Fixture::new(
        "# Main *title*\n\nSee [the docs](https://docs.example) now.\n\n## Sub\n\n- [x] done\n",
        600.0,
        400.0,
    );
    fixture.harness.paint();
    fixture.pump();
    let tree = fixture.accessibility();
    println!("{tree}");
    assert!(tree.contains("Heading \"Main title\" level=1"), "{tree}");
    assert!(tree.contains("Heading \"Sub\" level=2"), "{tree}");
    assert!(
        tree.contains("Link \"the docs\" url=\"https://docs.example\""),
        "{tree}"
    );
    assert!(tree.contains("Label = \"See the docs now.\""), "{tree}");
    assert!(tree.contains("CheckBox"), "{tree}");
    assert!(tree.contains("ListItem"), "{tree}");

    // A click action on the link node, as a UI test or a screen reader
    // sends it, follows the link.
    let link = fixture.named("MarkdownLink")[0];
    assert!(floem::accessibility::perform_action(
        fixture.view,
        floem::accesskit::ActionRequest {
            action: floem::accesskit::Action::Click,
            target_tree: floem::accesskit::TreeId::ROOT,
            target_node: link.accesskit_id(),
            data: None,
        },
    ));
    fixture.pump();
    assert_eq!(
        *fixture.clicks.borrow(),
        [(
            LinkTarget::External {
                url: "https://docs.example".to_string()
            },
            "https://docs.example".to_string()
        )]
    );
}

#[test]
fn a_selection_is_copied_and_the_copy_button_copies_the_code() {
    let mut fixture = Fixture::new(
        "Select some of this text.\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n",
        600.0,
        400.0,
    );
    let text = fixture.text("Select some of this text.");
    let rect = text.visual_rect_no_clip();
    let y = rect.center().y;
    fixture.harness.pointer_down(rect.x0 + 1.0, y);
    fixture.harness.pointer_move(rect.x0 + 30.0, y);
    fixture.harness.pointer_move(rect.x0 + 80.0, y);
    fixture.harness.pointer_up(rect.x0 + 80.0, y);
    fixture.pump();
    fixture.harness.paint();
    let modifier = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    fixture
        .harness
        .key_press(Key::Character("c".into()), Code::KeyC, modifier);
    fixture.pump();
    {
        let copied = fixture.copied.borrow();
        assert_eq!(copied.len(), 1, "one copy: {copied:?}");
        assert!(
            "Select some of this text.".starts_with(copied[0].as_str())
                && copied[0].len() > 3,
            "a prefix of the paragraph was copied: {:?}",
            copied[0]
        );
        assert!(copied[0].len() < "Select some of this text.".len());
    }
    assert!(fixture.clicks.borrow().is_empty());

    // Select all, then copy: the whole paragraph, and only it.
    fixture
        .harness
        .key_press(Key::Character("a".into()), Code::KeyA, modifier);
    fixture
        .harness
        .key_press(Key::Character("c".into()), Code::KeyC, modifier);
    fixture.pump();
    assert_eq!(fixture.copied.borrow()[1], "Select some of this text.");

    let button = fixture.named("MarkdownCopyButton")[0];
    fixture.click(button);
    assert_eq!(
        fixture.copied.borrow()[2],
        "fn main() {\n    println!(\"hi\");\n}"
    );
    assert_eq!(
        button.debug_name(),
        "MarkdownCopyButton - Label: \"Copied\""
    );
}

#[test]
fn code_is_highlighted_through_the_callback_and_scrolls_when_wide() {
    let calls: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    let seen = calls.clone();
    let long = "x".repeat(300);
    let fixture = Fixture::with(
        &format!("```rust\nlet a = 1;\n{long}\n```\n\n```\nplain\n```\n"),
        400.0,
        400.0,
        move |callbacks| {
            callbacks.highlight_code(move |language, code| {
                seen.borrow_mut()
                    .push((language.to_string(), code.to_string()));
                Some(vec![(0..3, Color::from_rgb8(255, 0, 0))])
            })
        },
    );
    assert_eq!(
        *calls.borrow(),
        [("rust".to_string(), format!("let a = 1;\n{long}"))],
        "called once, for the block with a language"
    );
    let scrolls = fixture.named("MarkdownCodeScroll");
    let code = fixture.text(&format!("let a = 1;\n{long}"));
    let viewport = scrolls[0].layout_rect_in_parent().width();
    assert!(viewport <= 400.0);
    assert!(
        code.layout_rect_in_parent().width() > viewport * 2.0,
        "the code is not wrapped: {}",
        fixture.dump()
    );
    assert_eq!(fixture.named("MarkdownCopyButton").len(), 2);
    fixture.text("rust");
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let image =
        image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a PNG is encoded");
    bytes.into_inner()
}

#[test]
fn images_come_from_the_loader_and_fall_back_to_their_alt_text() {
    let asked: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = asked.clone();
    let ready = RwSignal::new(false);
    let dir = std::env::temp_dir()
        .join(format!("markdown_view_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("on-disk.png");
    std::fs::write(&file, png(30, 10)).unwrap();
    let path = file.clone();
    let mut fixture = Fixture::with(
        "![Small](small.png)\n\n![Huge](huge.png)\n\n![Vector](v.svg)\n\n![Later](later.png)\n\n![On disk](disk.png)\n\n![Broken](broken.png)\n\n![](no-alt.png)\n\n[![Linked](linked.png)](https://example.com/img)\n",
        400.0,
        2000.0,
        move |callbacks| {
            callbacks.load_image(move |destination| {
                seen.borrow_mut().push(destination.to_string());
                match destination {
                    "small.png" => Some(ImageSource::Bytes(png(40, 20))),
                    "huge.png" => Some(ImageSource::Bytes(png(2000, 500))),
                    "v.svg" => Some(ImageSource::Bytes(
                        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"60\" height=\"30\"><rect width=\"60\" height=\"30\"/></svg>".to_vec(),
                    )),
                    "later.png" => ready.get().then(|| ImageSource::Bytes(png(10, 10))),
                    "disk.png" => Some(ImageSource::Path(path.clone())),
                    "broken.png" => Some(ImageSource::Bytes(b"not an image".to_vec())),
                    _ => None,
                }
            })
        },
    );
    fixture.harness.paint();
    let size_of = |fixture: &Fixture, index: usize| {
        let container = fixture.named("MarkdownImage")[index];
        let picture = container.children()[0];
        (picture.debug_name(), picture.layout_rect_in_parent().size())
    };
    assert_eq!(fixture.named("MarkdownImage").len(), 8);

    let (name, size) = size_of(&fixture, 0);
    assert!(name.contains("Img"), "{name}");
    assert_eq!((size.width, size.height), (40.0, 20.0), "natural size");

    let (_, size) = size_of(&fixture, 1);
    let available = 400.0 - 2.0 * f64::from(test_theme().document_padding);
    assert!(
        (size.width - available).abs() < 1.0,
        "scaled down to fit: {size:?}"
    );
    assert!(
        (size.width / size.height - 4.0).abs() < 0.05,
        "aspect ratio kept: {size:?}"
    );

    assert_eq!(
        fixture.overflow(),
        (0.0, 0.0),
        "the document scrolls no further than the scaled image"
    );

    let (name, size) = size_of(&fixture, 2);
    assert!(name.contains("Svg"), "{name}");
    assert_eq!((size.width, size.height), (60.0, 30.0));

    fixture.text("Later");
    let (name, size) = size_of(&fixture, 4);
    assert!(name.contains("Img"), "{name}");
    assert_eq!((size.width, size.height), (30.0, 10.0), "read from disk");
    fixture.text("Broken");
    fixture.text("no-alt.png");

    // The loader read a signal: when it changes, the image appears.
    ready.set(true);
    fixture.pump();
    let (name, size) = size_of(&fixture, 3);
    assert!(name.contains("Img"), "{name}");
    assert_eq!((size.width, size.height), (10.0, 10.0));
    assert!(fixture.named("MdText: \"Later\"").is_empty());

    // A linked image is clickable.
    let linked = fixture.named("MarkdownImage")[7];
    fixture.click(linked);
    assert_eq!(
        *fixture.clicks.borrow(),
        [(
            LinkTarget::External {
                url: "https://example.com/img".to_string()
            },
            "https://example.com/img".to_string()
        )]
    );
    assert!(asked.borrow().contains(&"linked.png".to_string()));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_click_on_the_summary_folds_and_unfolds_the_details() {
    let source = "<details><summary>Toggle <a href=x>me</a>!</summary>Peek a boo!</details>\n\nafter\n";
    let mut fixture = Fixture::new(source, 400.0, 400.0);
    let top_of =
        |fixture: &Fixture, text: &str| fixture.text(text).visual_rect_no_clip().y0;
    let shown = |fixture: &Fixture| {
        let content = fixture.named("MarkdownDetailsContent")[0];
        content.layout_rect_in_parent().height() > 0.0
    };
    let folded_top = top_of(&fixture, "after");
    assert!(!shown(&fixture), "{}", fixture.dump());

    // On the text, on the link in it and far from both.
    let summary = fixture.text("Toggle me!");
    fixture.click(summary);
    assert!(shown(&fixture), "{}", fixture.dump());
    assert!(top_of(&fixture, "Peek a boo!") > top_of(&fixture, "Toggle me!"));
    assert!(top_of(&fixture, "after") > folded_top + 10.0);
    assert!(fixture.clicks.borrow().is_empty(), "a summary only folds");
    let row = fixture.named("MarkdownSummary")[0];
    fixture.click(row);
    assert!(!shown(&fixture));
    assert_eq!(top_of(&fixture, "after"), folded_top);
    fixture.click(row);

    // An edit of the content keeps it unfolded.
    fixture.set_source(&source.replace("boo", "BOO"));
    fixture.text("Peek a BOO!");
    assert!(shown(&fixture), "{}", fixture.dump());
    assert!(fixture.accessibility().contains("DisclosureTriangle"));

    fixture.set_source("<details open>x</details>\n");
    fixture.text("Details");
    assert!(shown(&fixture), "open from the start");
}

#[test]
fn aligned_html_is_centred_or_on_the_right() {
    let fixture = Fixture::with(
        "<div align=\"center\"><h1>Head</h1><img src=\"a.png\" width=\"60\"><br><img src=\"a.png\"><table><tr><td>cell</td></tr></table></div>\n\n<p align=\"right\"><img src=\"a.png\" width=\"50%\"></p>\n\n<p align=\"right\"><img src=\"v.svg\" height=\"10\"></p>\n",
        400.0,
        2000.0,
        |callbacks| {
            callbacks.load_image(|destination| {
                Some(ImageSource::Bytes(match destination {
                    "v.svg" => b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"60\" height=\"30\"><rect width=\"60\" height=\"30\"/></svg>".to_vec(),
                    _ => png(40, 20),
                }))
            })
        },
    );
    let pictures: Vec<_> = fixture
        .named("MarkdownImage")
        .iter()
        .map(|image| image.children()[0].visual_rect_no_clip())
        .collect();
    let padding = f64::from(test_theme().document_padding);
    let width = 400.0 - 2.0 * padding;
    let sizes: Vec<_> = pictures
        .iter()
        .map(|rect| (rect.width().round(), rect.height().round()))
        .collect();
    let half = (width / 2.0).round();
    assert_eq!(
        sizes,
        [
            (60.0, 30.0),
            (40.0, 20.0),
            (half, (half / 2.0).round()),
            (20.0, 10.0)
        ],
        "{}",
        fixture.dump()
    );
    let table = fixture.named("MarkdownTableScroll")[0].visual_rect_no_clip();
    for centred in [pictures[0], pictures[1], table] {
        assert!((centred.center().x - 200.0).abs() < 1.0, "{centred:?}");
    }
    assert!(pictures[1].y0 >= pictures[0].y1, "the break starts a row");
    for right in &pictures[2..] {
        assert!((right.x1 - (400.0 - padding)).abs() < 1.0, "{right:?}");
    }
}

#[test]
fn cells_of_html_tables_hold_blocks() {
    let fixture = Fixture::new(
        "<table><tr><td>\n\n- one\n- two\n\n</td><td>\n\n```rust\nfn main() {}\n```\n\n</td><td align=\"center\">c</td></tr></table>\n",
        600.0,
        400.0,
    );
    let cells = fixture.named("MarkdownTableCell");
    assert_eq!(cells.len(), 3, "no header row: {}", fixture.dump());
    for text in ["one", "two", "fn main() {}", "c"] {
        let rect = fixture.text(text).visual_rect_no_clip();
        assert!(
            rect.width() > 0.0 && rect.height() > 0.0,
            "{text}: {rect:?}"
        );
    }
    let code = fixture.text("fn main() {}").visual_rect_no_clip();
    let cell = cells[1].visual_rect_no_clip();
    assert!(
        code.x0 >= cell.x0 && code.x1 <= cell.x1,
        "{code:?} in {cell:?}: {}",
        fixture.dump()
    );
}

#[test]
fn snippets_render_without_a_scroll_view_and_follow_their_source() {
    register_fonts();
    let root = TestRoot::new();
    let source = RwSignal::new("Hover **text** with `code`.".to_string());
    let view =
        markdown_snippet(move || source.get(), test_theme, MarkdownCallbacks::new())
            .into_view();
    let id = view.view_id();
    // A host that lets the snippet take its own height.
    let view = floem::views::Stack::vertical()
        .children(view)
        .style(|s| s.size_full().items_start());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    harness.rebuild();
    assert!(id.debug_name().starts_with("MarkdownBlocks"));
    let height = id.layout_rect_in_parent().height();
    assert!((15.0..40.0).contains(&height), "one line tall: {height}");
    assert_eq!(id.layout_rect_in_parent().width(), 300.0);
    assert_eq!(id.children().len(), 1);

    source.set("First.\n\nSecond.\n\n- item\n".to_string());
    harness.rebuild();
    assert_eq!(id.children().len(), 3);
    assert!(id.layout_rect_in_parent().height() > height * 2.5);
}

#[test]
fn lists_indent_nested_items_and_space_loose_items() {
    let fixture = Fixture::new(
        "- a\n- b\n  - nested\n\n1. x\n\n   more\n\n2. y\n",
        600.0,
        600.0,
    );
    let x = |text: &str| fixture.text(text).visual_rect_no_clip().x0;
    let y = |text: &str| fixture.text(text).visual_rect_no_clip().y0;
    let indent = f64::from(test_theme().list_indent);
    assert_eq!(x("a"), x("b"));
    assert_eq!(x("nested") - x("b"), indent, "one indent per level");
    let tight = y("b") - y("a");
    let loose = y("y") - y("more");
    assert!(
        loose > tight + 5.0,
        "loose items are further apart: {loose} vs {tight}"
    );
    // Markers sit left of their item, on its first line.
    let marker = fixture.text("1.").visual_rect_no_clip();
    assert!(marker.x1 <= x("x"));
    assert_eq!(marker.y0, y("x"));
    fixture.text("2.");
}

/// A document of about 5,000 lines with every common kind of block.
fn large_document() -> String {
    let mut source = String::new();
    let mut section = 0;
    while source.lines().count() < 5000 {
        section += 1;
        source.push_str(&format!(
            "## Section {section}\n\n\
             A paragraph with *emphasis*, **strong text**, `code` and a [link](https://example.com/{section}) \
             that is long enough to wrap in a preview pane of ordinary width, number {section}.\n\n\
             - first item of {section}\n- second item with `code`\n  - nested item\n- third item\n\n\
             ```rust\nfn section_{section}() -> usize {{\n    let value = {section};\n    value * 2\n}}\n```\n\n\
             | Name | Value | Note |\n|:-----|------:|------|\n| a | {section} | first |\n| b | 2 | second |\n\n\
             > A quote in section {section}.\n\n\
             1. one\n2. two\n3. three\n\n"
        ));
    }
    source
}

#[test]
fn a_large_document_builds_quickly_and_edits_are_incremental() {
    let source = large_document();
    let lines = source.lines().count();
    let started = Instant::now();
    let document = markdown::parse(&source);
    let parse = started.elapsed();
    let blocks = document.blocks.len();

    let started = Instant::now();
    let footnotes = FootnoteNumbers::collect(&document);
    let keys = block_keys(&document.blocks, &footnotes);
    let keying = started.elapsed();
    assert_eq!(keys.len(), blocks);

    let started = Instant::now();
    let mut fixture = Fixture::new(&source, 900.0, 700.0);
    let build = started.elapsed();
    let views = fixture.all().len();

    let started = Instant::now();
    fixture.harness.paint();
    let paint = started.elapsed();

    // An edit of one paragraph in the middle.
    let edited = source.replacen("number 100.", "number 100, edited.", 1);
    assert_ne!(edited, source);
    let kept_before = fixture.scroll.view_of(keys[0]).unwrap();
    // An edit as the host does it: parse, hand over, one update pass.
    // Reading the counts starts them again.
    let _ = fixture.harness.counts();
    let started = Instant::now();
    fixture.document.set(Rc::new(markdown::parse(&edited)));
    fixture.harness.rebuild();
    let edit = started.elapsed();
    fixture.pump();
    let new_keys = fixture.scroll.keys();
    let diff = diff_keys(&keys, &new_keys);
    let restyled = fixture.harness.counts().restyles;
    assert!(
        restyled < 200,
        "an edit restyles the edited block, not the document: {restyled} restyles"
    );
    assert_eq!(diff.added.len(), 1, "one block is rebuilt");
    assert_eq!(diff.removed.len(), 1);
    assert_eq!(fixture.scroll.view_of(new_keys[0]), Some(kept_before));

    let started = Instant::now();
    assert!(fixture.scroll.scroll_to_line(lines / 2));
    fixture.pump();
    let scroll = started.elapsed();
    assert!(fixture.scroll.first_visible_line().abs_diff(lines / 2) <= 1);

    println!(
        "large document: {lines} lines, {blocks} top-level blocks, {views} views\n\
         parse {parse:?}, keys {keying:?}, build+layout {build:?}, paint {paint:?}, \
         edit of one block (parse+update+layout) {edit:?} with {restyled} restyles, \
         scroll to the middle {scroll:?} \
         (profile: {})",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    // Generous bounds: this is a guard against quadratic behaviour, not a benchmark.
    let limit =
        std::time::Duration::from_secs(if cfg!(debug_assertions) { 60 } else { 10 });
    assert!(build < limit, "building took {build:?}");
    assert!(
        edit < build,
        "an edit ({edit:?}) is cheaper than a build ({build:?})"
    );
}

/// The bounding box of a recorded shape, which is in window coordinates.
fn painted_rect(path: &floem::kurbo::BezPath) -> floem::kurbo::Rect {
    use floem::kurbo::Shape;
    path.bounding_box()
}

#[test]
fn decorations_are_painted_with_the_text() {
    use floem::{paint::PaintEntry, peniko::Brush};

    let mut fixture =
        Fixture::new("plain `code` ~~gone~~ [link](x)\n", 600.0, 300.0);
    let theme = test_theme();
    let text = fixture.text("plain code gone link");
    let record = fixture.harness.paint_record();
    let draws: Vec<&PaintEntry> = record.draws_of(text).collect();

    let mut baseline = None;
    let mut glyph_colors = Vec::new();
    let mut first_glyphs = None;
    let mut background = None;
    let mut strike = None;
    for (index, draw) in draws.iter().enumerate() {
        match draw {
            PaintEntry::Glyphs { brush, glyphs, .. } => {
                first_glyphs.get_or_insert(index);
                baseline = glyphs.first().map(|glyph| glyph.baseline.y).or(baseline);
                glyph_colors.push(brush.clone());
            }
            PaintEntry::Fill { path, brush, .. }
                if *brush == Brush::Solid(theme.inline_code_background) =>
            {
                background = Some((index, painted_rect(path)));
            }
            PaintEntry::Stroke {
                path, brush, width, ..
            } => {
                assert_eq!(
                    *brush,
                    Brush::Solid(theme.text),
                    "struck in the text colour"
                );
                strike = Some((index, painted_rect(path), *width));
            }
            _ => {}
        }
    }
    let baseline = baseline.expect("glyphs are painted");
    let first_glyphs = first_glyphs.unwrap();
    let size = f64::from(theme.font_size);
    for color in [theme.text, theme.code_text, theme.link] {
        assert!(
            glyph_colors.contains(&Brush::Solid(color)),
            "a glyph run in {color:?}: {glyph_colors:?}"
        );
    }

    let (index, rect) = background.expect("the code span has a background");
    assert!(index < first_glyphs, "behind the text");
    assert!(
        rect.y0 < baseline - size * 0.6 && rect.y1 > baseline,
        "around the glyphs: {rect:?}"
    );
    assert!(
        rect.height() < size * 1.5,
        "lower than the line box: {rect:?}"
    );
    assert!(
        rect.width() > 20.0 && rect.width() < 60.0,
        "as wide as the word: {rect:?}"
    );

    let (index, rect, width) = strike.expect("the struck text has a line");
    assert!(index > first_glyphs, "over the text");
    assert!(width >= 1.0);
    let above = baseline - rect.center().y;
    assert!(
        above > size * 0.15 && above < size * 0.45,
        "the line crosses the middle of the lower-case letters: {above} above the baseline"
    );
    assert!(
        rect.width() > 20.0 && rect.width() < 60.0,
        "as wide as the word: {rect:?}"
    );

    // A selection is painted behind the text, in the selection colour.
    let bounds = text.visual_rect_no_clip();
    let y = bounds.center().y;
    fixture.harness.pointer_down(bounds.x0 + 1.0, y);
    fixture.harness.pointer_move(bounds.x0 + 40.0, y);
    fixture.harness.pointer_up(bounds.x0 + 40.0, y);
    let record = fixture.harness.paint_record();
    let selected = record.draws_of(text).position(|draw| {
        matches!(draw, PaintEntry::Fill { brush, .. } if *brush == Brush::Solid(theme.selection))
    });
    let glyphs = record
        .draws_of(text)
        .position(|draw| matches!(draw, PaintEntry::Glyphs { .. }));
    assert!(
        selected.is_some() && selected < glyphs,
        "{selected:?} {glyphs:?}"
    );
}

#[test]
fn a_diagram_is_painted_untinted_at_its_laid_out_size() {
    use floem::paint::PaintEntry;

    let mut fixture =
        Fixture::new("```mermaid\ngraph TD; A-->B;\n```\n", 600.0, 400.0);
    let svg = fixture.named("floem::views::svg::Svg")[0];
    let size = svg.layout_rect_in_parent().size();
    let record = fixture.harness.paint_record();
    let painted: Vec<_> = record
        .draws_of(svg)
        .filter_map(|draw| match draw {
            PaintEntry::Svg { rect, brush, .. } => Some((*rect, brush.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(painted.len(), 1);
    assert!(
        painted[0].1.is_none(),
        "no tint: the diagram keeps its colours"
    );
    assert_eq!(painted[0].0.size(), size);
}

#[test]
fn the_wheel_over_a_code_block_scrolls_the_document() {
    let mut source =
        String::from("```rust\nfn main() {}\nlet a = 1;\nlet b = 2;\n```\n\n");
    for index in 0..60 {
        source.push_str(&format!("Paragraph {index}.\n\n"));
    }
    let mut fixture = Fixture::new(&source, 600.0, 300.0);
    let code = fixture.named("MarkdownCodeScroll")[0];
    let point = fixture.center(code);
    std::thread::sleep(std::time::Duration::from_millis(200));
    fixture.harness.scroll_down(point.x, point.y, 300.0);
    fixture
        .harness
        .advance_clock(std::time::Duration::from_millis(500));
    fixture.pump();
    assert!(
        fixture.scroll.first_visible_line() > 5,
        "the document scrolled: line {}",
        fixture.scroll.first_visible_line()
    );
}

#[test]
fn blocks_without_their_own_scroll_view_ask_the_host_to_reveal_anchors() {
    register_fonts();
    let root = TestRoot::new();
    let document = Rc::new(markdown::parse(&long_document()));
    let clicks: Clicks = Rc::default();
    let seen = clicks.clone();
    let blocks = markdown_blocks(
        move || document.clone(),
        test_theme,
        MarkdownCallbacks::new().on_link(move |target, link| {
            seen.borrow_mut().push((target, link.destination.clone()));
        }),
    )
    .into_view();
    let blocks_id = blocks.view_id();
    // The host's own scroll view, a chat panel for example.
    let view = floem::views::Scroll::new(blocks).style(|s| s.size_full());
    let mut harness = HeadlessHarness::new_with_size(root, view, 500.0, 300.0);
    harness.rebuild();

    fn find(id: ViewId, name: &str) -> Option<ViewId> {
        if id.debug_name().starts_with(name) {
            return Some(id);
        }
        id.children()
            .into_iter()
            .find_map(|child| find(child, name))
    }
    let heading =
        find(blocks_id, "MdText: \"Target heading\"").expect("the heading");
    assert_eq!(heading.visual_rect().height(), 0.0, "out of view at first");
    let link = find(blocks_id, "MarkdownLink").expect("the link");
    let point = link.visual_rect_no_clip().center();
    harness.click(point.x, point.y);
    harness.rebuild();
    harness.rebuild();
    let shown = heading.visual_rect();
    assert!(
        shown.height() > 0.0 && shown.y0 >= 0.0 && shown.y1 <= 300.0,
        "the host scrolled the heading into view: {shown:?}"
    );
    assert_eq!(clicks.borrow().len(), 1);
}

#[test]
fn code_shows_its_file_and_highlighted_lines_from_edge_to_edge() {
    use floem::{paint::PaintEntry, peniko::Brush};

    let long = "x".repeat(300);
    let source = format!(
        "```ts [src/[key\\].ts] {{2,4-9}}\na\n\n{long}\nlast\n```\n\n```rust [Makefile]\nb\n```\n"
    );
    let mut fixture = Fixture::new(&source, 400.0, 400.0);
    fixture.text("src/[key].ts");
    assert!(
        fixture.named("MdText: \"ts\"").is_empty(),
        "the name of the file says the language"
    );
    fixture.text("Makefile");
    fixture.text("rust");

    let code = fixture.text(&format!("a\n\n{long}\nlast"));
    let color = test_theme().link.multiply_alpha(0.16);
    let record = fixture.harness.paint_record();
    let lines: Vec<_> = record
        .draws_of(code)
        .filter_map(|draw| match draw {
            PaintEntry::Fill { path, brush, .. }
                if *brush == Brush::Solid(color) =>
            {
                Some(painted_rect(path))
            }
            _ => None,
        })
        .collect();
    let view = code.visual_rect_no_clip();
    let block = fixture.named("MarkdownCodeBlock")[0].visual_rect_no_clip();
    assert_eq!(
        lines.len(),
        2,
        "an empty line has a background too: {lines:?}"
    );
    for line in &lines {
        assert_eq!((line.x0, line.x1), (view.x0, view.x1));
        assert!(
            line.x0 <= block.x0 && line.x1 >= block.x1,
            "{line:?} {block:?}"
        );
        assert!(
            (line.height() - view.height() / 4.0).abs() < 1.5,
            "{line:?}"
        );
    }
    assert!((lines[0].y1 - (view.y0 + view.height() / 2.0)).abs() < 1.5);
    assert!((lines[1].y1 - view.y1).abs() < 1.5);

    let button = fixture.named("MarkdownCopyButton")[0];
    fixture.click(button);
    assert_eq!(fixture.copied.borrow()[0], format!("a\n\n{long}\nlast"));
}

#[test]
fn a_diagram_switches_to_its_source_and_back() {
    let mut fixture =
        Fixture::new("```mermaid\ngraph TD; A-->B;\n```\n\nafter\n", 600.0, 400.0);
    let shown = |fixture: &Fixture, name: &str| {
        fixture
            .named(name)
            .first()
            .is_some_and(|id| id.visual_rect_no_clip().height() > 0.0)
    };
    let picture = "floem::views::svg::Svg";
    assert!(shown(&fixture, picture) && !shown(&fixture, "MermaidSource"));
    let svg = fixture.named(picture);

    fixture.click(fixture.named("MermaidCodeTab")[0]);
    assert!(!shown(&fixture, picture) && shown(&fixture, "MermaidSource"));
    fixture.text("graph TD; A-->B;");

    fixture.click(fixture.named("MermaidPreviewTab")[0]);
    assert!(shown(&fixture, picture) && !shown(&fixture, "MermaidSource"));
    assert_eq!(
        fixture.named(picture),
        svg,
        "the picture was not made again"
    );

    fixture.click(fixture.named("MarkdownCopyButton")[0]);
    assert_eq!(*fixture.copied.borrow(), ["graph TD; A-->B;"]);
    assert!(fixture.accessibility().contains("Tab \"Preview\""));
}

#[test]
fn front_matter_is_a_table_of_keys_and_values() {
    let fixture = Fixture::new(
        "---\ntitle: \"A page\"\ntags: [a, b]\nnav:\n  order: 1\n  icon: x\n---\n\ntext\n",
        600.0,
        400.0,
    );
    let metadata = fixture.named("MarkdownMetadata");
    assert_eq!(metadata.len(), 1);
    assert_eq!(fixture.named("MarkdownTableCell").len(), 6);
    for text in [
        "title",
        "A page",
        "tags",
        "[a, b]",
        "nav",
        "order: 1\nicon: x",
    ] {
        fixture.text(text);
    }
    assert_eq!(
        fixture.named("MarkdownCodeBlock").len(),
        1,
        "the nested value"
    );
    let x = |text: &str| fixture.text(text).visual_rect_no_clip().x0;
    assert_eq!(x("title"), x("nav"));
    assert_eq!(x("A page"), x("[a, b]"));

    let fixture = Fixture::new("+++\nnot a list of keys\n+++\n", 600.0, 400.0);
    assert!(fixture.named("MarkdownTableCell").is_empty());
    fixture.text("not a list of keys");
    assert_eq!(fixture.named("MarkdownMetadata").len(), 1);
}

#[test]
fn a_cell_over_several_columns_and_rows_is_as_large_as_they_are() {
    let fixture = Fixture::new(
        "<table><tr><td colspan=2>wide</td><td rowspan=2>tall</td></tr><tr><td>one</td><td>two</td></tr></table>\n",
        600.0,
        400.0,
    );
    let cells = fixture.named("MarkdownTableCell");
    let rects: Vec<_> = cells.iter().map(|id| id.layout_rect_in_parent()).collect();
    let [wide, tall, one, two] = rects[..] else {
        panic!("four cells: {}", fixture.dump());
    };
    assert_eq!((wide.x0, wide.x1), (one.x0, two.x1));
    assert_eq!(one.x1, two.x0);
    assert_eq!((tall.y0, tall.y1), (wide.y0, one.y1));
    assert_eq!(tall.x0, wide.x1);
}

#[test]
fn formulas_are_drawn_on_the_line_of_their_text() {
    use floem::paint::PaintEntry;

    let source =
        "Before $x^2$, then $\\sum_{i=1}^n \\dfrac{1}{i}$ [and $y$](u) after.\n";
    let shown = "Before x^2, then \\sum_{i=1}^n \\dfrac{1}{i} and y after.";
    let mut fixture = Fixture::new(source, 700.0, 300.0);
    let text = fixture.text(shown);
    let view = text.visual_rect_no_clip();
    let record = fixture.harness.paint_record();
    let mut pictures = Vec::new();
    let mut glyphs = Vec::new();
    for draw in record.draws_of(text) {
        match draw {
            PaintEntry::Svg { rect, brush, .. } => {
                assert!(brush.is_none(), "the outlines have their colour");
                pictures.push(*rect);
            }
            PaintEntry::Glyphs { glyphs: run, .. } => {
                glyphs.extend(run.iter().map(|glyph| glyph.baseline));
            }
            _ => {}
        }
    }
    assert_eq!(pictures.len(), 3, "{}", fixture.dump());
    let baseline = glyphs[0].y;
    for picture in &pictures {
        assert!(
            picture.y0 >= view.y0 - 0.5 && picture.y1 <= view.y1 + 0.5,
            "the line is high enough: {picture:?} in {view:?}"
        );
        assert!(picture.y0 < baseline && picture.y1 > baseline - 1.0);
    }
    assert!(pictures[1].height() > pictures[0].height() * 1.5);
    let end_of_first_word = glyphs[5].x;
    assert!(pictures[0].x0 > end_of_first_word);
    // The comma is right after the first formula.
    assert!(
        glyphs
            .iter()
            .any(|glyph| (glyph.x - pictures[0].x1).abs() < 1.0),
        "{glyphs:?} {:?}",
        pictures[0]
    );

    // A formula is part of the link it is in.
    let link = fixture.named("MarkdownLink")[0].visual_rect_no_clip();
    assert!(link.x0 < pictures[2].x0 && link.x1 >= pictures[2].x1 - 1.0);

    // Copied text has the source of the formulas.
    fixture.harness.click(view.x0 + 4.0, baseline);
    fixture.harness.pointer_down(view.x0 + 1.0, baseline);
    fixture.harness.pointer_move(view.x0 + 30.0, baseline);
    fixture
        .harness
        .pointer_move(pictures[0].center().x, baseline);
    fixture.harness.pointer_up(pictures[0].center().x, baseline);
    fixture.pump();
    let modifier = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    fixture
        .harness
        .key_press(Key::Character("c".into()), Code::KeyC, modifier);
    fixture.pump();
    let copied = fixture.copied.borrow().last().cloned().expect("a copy");
    assert!(copied.ends_with(" x^2"), "{copied:?}");
}

#[test]
fn formulas_that_are_no_tex_show_their_source() {
    let mut fixture = Fixture::new(
        "Costs $\\nosuch{1}$ here.\n\n$$\n\\nosuch{2}\n$$\n\n$$\nx = 1\n$$\n",
        600.0,
        300.0,
    );
    fixture.harness.paint();
    fixture.text("Costs \\nosuch{1} here.");
    fixture.text("\\nosuch{2}");
    assert_eq!(fixture.named("MarkdownMath").len(), 2);
    let formula = fixture.named("MarkdownFormula");
    assert_eq!(formula.len(), 1);
    let picture = formula[0].children()[0].children()[0].visual_rect_no_clip();
    assert!(
        (picture.center().x - 300.0).abs() < 1.0,
        "in the middle: {picture:?}"
    );
    assert!(fixture.accessibility().contains("Math \"x = 1\""));
}

// ---------------------------------------------------------------------------
// Pages made of components
// ---------------------------------------------------------------------------

fn cell(text: &str) -> PageCell {
    PageCell {
        text: text.to_string(),
        ..PageCell::default()
    }
}

fn bars(kind: ChartKind) -> Chart {
    Chart {
        kind,
        title: Some("Cost of runs".into()),
        unit: Some("USD".into()),
        labels: vec!["June".into(), "July".into(), "August".into()],
        series: vec![
            ChartSeries {
                name: "plan".into(),
                values: vec![1.5, 2.25, f64::NAN],
            },
            ChartSeries {
                name: "review".into(),
                values: vec![0.5, -0.75, 1.0],
            },
        ],
    }
}

fn start_action() -> Action {
    Action {
        label: "Start".into(),
        method: "workflow/start".into(),
        params: r#"{"task":"SHOP-12"}"#.into(),
        confirm: None,
    }
}

impl Fixture {
    fn page(blocks: &[PageBlock], width: f64, height: f64) -> Self {
        let mut fixture = Self::new("", width, height);
        fixture.set_page(blocks);
        fixture
    }

    fn set_page(&mut self, blocks: &[PageBlock]) {
        self.document.set(Rc::new(markdown::page(blocks)));
        self.pump();
    }
}

#[test]
fn a_page_shows_all_its_blocks() {
    let mut fixture = Fixture::page(
        &[
            PageBlock::Markdown("# Storage\n\nSee [ports](/server#ports).".into()),
            PageBlock::Table(PageTable {
                alignments: vec![Alignment::Left, Alignment::Right, Alignment::None],
                header: Some(vec![cell("Name"), cell("Size"), cell("Note")]),
                rows: vec![
                    vec![cell("`cache`"), cell("12 MB"), cell("x")],
                    vec![PageCell {
                        col_span: 3,
                        ..cell("**Without a limit**")
                    }],
                ],
                footer: Some(vec![cell("Total"), cell("12 MB in all")]),
            }),
            PageBlock::List {
                start: Some(3),
                items: vec![PageItem {
                    text: "Stop *it*".into(),
                    blocks: vec![PageBlock::Unknown("map".into())],
                }],
            },
            PageBlock::Details {
                summary: "How".into(),
                open: true,
                blocks: vec![PageBlock::Markdown("Copy it.".into())],
            },
        ],
        700.0,
        600.0,
    );
    fixture.harness.paint();
    for text in ["Storage", "cache", "3.", "Stop it", "How", "Copy it."] {
        fixture.text(text);
    }
    fixture.text("The block \u{201C}map\u{201D} cannot be shown here.");
    assert_eq!(fixture.named("MarkdownUnknown").len(), 1);

    let cells = fixture.named("MarkdownTableCell");
    let rects: Vec<_> = cells.iter().map(|id| id.layout_rect_in_parent()).collect();
    assert_eq!(rects.len(), 10, "{}", fixture.dump());
    assert_eq!(rects[6].width(), rects[0].x0.mul_add(-1.0, rects[2].x1));
    let end = |text: &str| fixture.text(text).visual_rect_no_clip().x1;
    assert_eq!(
        end("Size"),
        end("12 MB in all"),
        "the footer is aligned too"
    );

    fixture.click(fixture.named("MarkdownLink")[0]);
    assert_eq!(fixture.clicks.borrow()[0].1, "/server#ports");
}

#[test]
fn a_tree_has_its_notes_in_a_column() {
    let node = |name: &str, note: Option<&str>, children| PageNode {
        name: name.into(),
        note: note.map(str::to_string),
        children,
    };
    let fixture = Fixture::page(
        &[PageBlock::Tree(node(
            "data",
            Some("in the *home* folder"),
            Some(vec![
                node("cache", None, Some(Vec::new())),
                node(
                    "nested",
                    None,
                    Some(vec![node("a.txt", Some("deep"), None)]),
                ),
                node("shop.sqlite", Some("the database"), None),
            ]),
        ))],
        700.0,
        400.0,
    );
    let rect = |text: &str| fixture.text(text).visual_rect_no_clip();
    let x = |text: &str| rect(text).x0;
    let notes = ["in the home folder", "deep", "the database"];
    assert!(
        notes.iter().all(|note| x(note) == x(notes[0])),
        "{}",
        fixture.dump()
    );
    assert!(x("data") < x("cache") && x("cache") < x("a.txt"));
    assert_eq!(x("cache"), x("shop.sqlite"));
    let names = ["data", "cache", "nested", "a.txt", "shop.sqlite"];
    let tops: Vec<f64> = names.iter().map(|name| rect(name).y0).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "{tops:?}");
    assert!(names.iter().all(|name| rect(name).x1 < x(notes[0])));
    let tree = fixture.accessibility();
    assert!(tree.contains("TreeItem \"a.txt\" level=3"), "{tree}");
}

#[test]
fn a_bar_chart_draws_its_bars_from_zero() {
    use floem::{paint::PaintEntry, peniko::Brush};

    let mut fixture =
        Fixture::page(&[PageBlock::Chart(bars(ChartKind::Bar))], 600.0, 400.0);
    let plot = fixture.named("MarkdownChartPlot")[0];
    let view = plot.visual_rect_no_clip();
    let record = fixture.harness.paint_record();
    let drawn = |color: Color| -> Vec<floem::kurbo::Rect> {
        record
            .draws_of(plot)
            .filter_map(|draw| match draw {
                PaintEntry::Fill { path, brush, .. }
                    if *brush == Brush::Solid(color) =>
                {
                    Some(painted_rect(path))
                }
                _ => None,
            })
            .collect()
    };
    let theme = test_theme();
    let (plan, review) = (drawn(theme.series[0]), drawn(theme.series[1]));
    assert_eq!(
        (plan.len(), review.len()),
        (2, 3),
        "a missing value has no bar"
    );
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(near(plan[0].height() * 1.5, plan[1].height()), "{plan:?}");
    assert!(near(plan[0].y1, plan[1].y1) && near(plan[0].y1, review[0].y1));
    assert!(near(review[1].y0, plan[0].y1), "a negative one goes down");
    assert!(near(review[0].x0 - plan[0].x1, 2.0));
    for bar in plan.iter().chain(&review) {
        assert!(
            bar.width() <= 24.0 && view.contains(bar.origin()),
            "{bar:?}"
        );
    }
    let texts = record
        .draws_of(plot)
        .filter(|draw| matches!(draw, PaintEntry::Glyphs { .. }))
        .count();
    assert!(texts >= 6, "marks and labels are written: {texts}");
    for text in ["Cost of runs", "plan", "review"] {
        fixture.text(text);
    }
    let tree = fixture.accessibility();
    assert!(
        tree.contains(
            "Figure \"Cost of runs\" = \"June: plan 1.5, review 0.5 USD; "
        ),
        "{tree}"
    );

    // Pointing at a place writes its values out.
    let values = fixture.named("MarkdownChartValues")[0];
    assert!(
        values.debug_name().ends_with("\"USD\""),
        "{}",
        values.debug_name()
    );
    let height = fixture.named("MarkdownChart ")[0]
        .layout_rect_in_parent()
        .height();
    fixture
        .harness
        .pointer_move(plan[1].center().x, view.center().y);
    fixture.pump();
    assert!(
        values
            .debug_name()
            .ends_with("\"July: plan 2.25, review -0.75 USD\""),
        "{}",
        values.debug_name()
    );
    assert_eq!(
        fixture.named("MarkdownChart ")[0]
            .layout_rect_in_parent()
            .height(),
        height
    );
    fixture
        .harness
        .pointer_move(view.center().x, view.y1 + 40.0);
    fixture.pump();
    assert!(values.debug_name().ends_with("\"USD\""));
}

#[test]
fn a_line_chart_follows_the_theme() {
    use floem::{paint::PaintEntry, peniko::Brush};

    let mut fixture =
        Fixture::page(&[PageBlock::Chart(bars(ChartKind::Line))], 600.0, 400.0);
    let plot = fixture.named("MarkdownChartPlot")[0];
    let lines = |fixture: &mut Fixture, color: Color| {
        let record = fixture.harness.paint_record();
        record
            .draws_of(plot)
            .filter(|draw| {
                matches!(draw, PaintEntry::Stroke { brush, width, .. }
                    if *brush == Brush::Solid(color) && *width == 2.0)
            })
            .count()
    };
    let dark = test_theme();
    assert_eq!(lines(&mut fixture, dark.series[0]), 1);
    assert_eq!(lines(&mut fixture, dark.series[1]), 1);
    let light = MarkdownTheme {
        prose_font_family: dark.prose_font_family.clone(),
        ..MarkdownTheme::light()
    };
    fixture.theme.set(light.clone());
    fixture.pump();
    assert_eq!(lines(&mut fixture, dark.series[0]), 0);
    assert_eq!(lines(&mut fixture, light.series[0]), 1, "the same view");
    assert!(light.series_color(8) == light.dim_text);
}

#[test]
fn charts_without_data_and_in_little_space_are_drawn() {
    let empty = Chart {
        kind: ChartKind::Line,
        title: None,
        unit: None,
        labels: Vec::new(),
        series: Vec::new(),
    };
    let mut full = bars(ChartKind::Bar);
    full.labels = (0..500)
        .map(|index| format!("a long label {index}"))
        .collect();
    for series in &mut full.series {
        series.values = (0..500).map(f64::from).collect();
    }
    for width in [160.0, 400.0] {
        let mut fixture = Fixture::page(
            &[
                PageBlock::Chart(empty.clone()),
                PageBlock::Chart(full.clone()),
            ],
            width,
            600.0,
        );
        fixture.harness.paint();
        assert_eq!(fixture.named("MarkdownChartPlot").len(), 2);
        assert_eq!(fixture.overflow().0, 0.0);
    }
}

#[test]
fn an_action_is_busy_until_the_host_answers() {
    let asked: Rc<RefCell<Vec<(Action, ActionReply)>>> = Rc::default();
    let seen = asked.clone();
    let mut fixture = Fixture::with("", 500.0, 300.0, move |callbacks| {
        callbacks.on_action(move |action, reply| {
            seen.borrow_mut().push((action.clone(), reply));
        })
    });
    let text = |text: &str| PageBlock::Markdown(text.into());
    let action = PageBlock::Action(start_action());
    fixture.set_page(&[text("before"), action.clone()]);
    let button = fixture.named("MarkdownActionButton")[0];
    let name = |id: ViewId| id.debug_name().to_string();
    let error = |fixture: &Fixture| {
        let error = fixture.named("MarkdownActionError")[0];
        let is_shown = error.layout_rect_in_parent().height() > 0.0;
        is_shown.then(|| error.debug_name().to_string())
    };
    assert_eq!(error(&fixture), None);

    fixture.click(button);
    fixture.click(button);
    assert_eq!(
        asked.borrow().len(),
        1,
        "a busy action is not asked for again"
    );
    assert_eq!(asked.borrow()[0].0, start_action());
    assert!(
        name(button).ends_with("\"Start\u{2026}\""),
        "{}",
        name(button)
    );

    // Another block changes: the button is the same view. The block around it
    // changes: it is a new one that is still busy.
    fixture.set_page(&[text("after"), action.clone()]);
    assert_eq!(fixture.named("MarkdownActionButton"), [button]);
    let details = |text: PageBlock| PageBlock::Details {
        summary: "s".into(),
        open: true,
        blocks: vec![text, action.clone()],
    };
    fixture.set_page(&[details(text("a"))]);
    let button = fixture.named("MarkdownActionButton")[0];
    assert!(
        name(button).ends_with("\"Start\u{2026}\""),
        "{}",
        name(button)
    );

    let (_, reply) = asked.borrow_mut().remove(0);
    reply.finish(Err("Another run is under way".into()));
    fixture.pump();
    let shown = error(&fixture).expect("the error is shown");
    assert!(shown.contains("Another run is under way"), "{shown}");
    assert!(name(button).ends_with("\"Start\""));

    // The user takes it back: no error is left.
    fixture.click(button);
    assert_eq!(error(&fixture), None);
    asked.borrow_mut().clear();
    fixture.pump();
    assert!(name(button).ends_with("\"Start\""));

    // An answer after the view is gone is nothing to stumble over.
    fixture.click(button);
    let (_, reply) = asked.borrow_mut().remove(0);
    drop(fixture);
    reply.finish(Err("late".into()));
}

#[test]
fn an_action_without_a_host_is_disabled() {
    let mut fixture =
        Fixture::page(&[PageBlock::Action(start_action())], 500.0, 300.0);
    let button = fixture.named("MarkdownActionButton")[0];
    fixture.click(button);
    assert!(button.debug_name().ends_with("\"Start\""));
}

#[test]
fn a_change_of_one_block_of_a_page_keeps_the_views_of_the_others() {
    let row = |index: usize| {
        PageBlock::Table(PageTable {
            alignments: vec![Alignment::None; 2],
            header: Some(vec![cell("Name"), cell("Value")]),
            rows: vec![vec![cell("row"), cell(&index.to_string())]],
            footer: None,
        })
    };
    let mut blocks: Vec<PageBlock> = Vec::new();
    for index in 0..60 {
        blocks.push(PageBlock::Markdown(format!("## Section {index}\n\ntext")));
        blocks.push(row(index));
        let mut chart = bars(ChartKind::Bar);
        chart.series[0].values[0] = index as f64;
        blocks.push(PageBlock::Chart(chart));
    }
    let mut fixture = Fixture::page(&blocks, 800.0, 600.0);
    let keys = fixture.scroll.keys();
    let views: Vec<_> = keys
        .iter()
        .map(|key| fixture.scroll.view_of(*key))
        .collect();
    let _ = fixture.harness.counts();
    blocks[1] = row(1000);
    fixture.set_page(&blocks);
    let restyled = fixture.harness.counts().restyles;
    assert!(restyled < 200, "{restyled} restyles");
    let new_keys = fixture.scroll.keys();
    let diff = diff_keys(&keys, &new_keys);
    assert_eq!((diff.added.len(), diff.removed.len()), (1, 1));
    for index in diff.kept {
        assert_eq!(fixture.scroll.view_of(new_keys[index]), views[index]);
    }
    assert!(fixture.scroll.scroll_to_anchor("section-59"));
    fixture.pump();
    assert!(fixture.scroll.first_visible_line() > 100);
}

#[test]
fn keys_of_components_depend_on_what_they_show() {
    let hash = |block: PageBlock| {
        let page = markdown::page(&[block]);
        content_hash(&page.blocks[0], &FootnoteNumbers::default())
    };
    let chart = |change: fn(&mut Chart)| {
        let mut chart = bars(ChartKind::Bar);
        change(&mut chart);
        PageBlock::Chart(chart)
    };
    let tree = |note: Option<&str>, children| {
        PageBlock::Tree(PageNode {
            name: "a".into(),
            note: note.map(str::to_string),
            children,
        })
    };
    let hashes = [
        hash(chart(|_| {})),
        hash(chart(|chart| chart.kind = ChartKind::Line)),
        hash(chart(|chart| chart.series[0].values[0] = 2.0)),
        hash(chart(|chart| chart.unit = None)),
        hash(tree(None, None)),
        hash(tree(Some("n"), None)),
        hash(tree(None, Some(Vec::new()))),
        hash(PageBlock::Action(start_action())),
        hash(PageBlock::Action(Action {
            params: "{}".into(),
            ..start_action()
        })),
        hash(PageBlock::Unknown("a".into())),
        hash(PageBlock::Unknown("b".into())),
    ];
    let unique: std::collections::HashSet<_> = hashes.iter().collect();
    assert_eq!(unique.len(), hashes.len());
    assert_eq!(hashes[0], hash(chart(|_| {})));
}

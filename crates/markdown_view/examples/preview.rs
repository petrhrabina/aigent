//! A small Markdown previewer.
//!
//! ```text
//! cargo run -p markdown_view --example preview [FILE.md | --page]
//! ```
//!
//! `--page` shows a page made of components: a table, a folder tree, charts
//! and actions.
//!
//! Without a file it shows a built-in document with every supported kind of
//! block and three Mermaid diagrams (one of them broken on purpose). The
//! button in the top bar switches between the dark and the light theme, the
//! bar also shows the source line at the top of the view.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use floem::{
    Application, kurbo::Size, peniko::Color, prelude::*, style::CursorStyle,
    window::WindowConfig,
};
use markdown::{
    Action, Alignment, Chart, ChartKind, ChartSeries, Document, LinkTarget,
    PageBlock, PageCell, PageItem, PageNode, PageTable,
};
use markdown_view::{
    ActionReply, ImageSource, MarkdownCallbacks, MarkdownScroll, MarkdownTheme,
    markdown_view_with_scroll,
};

const SHOWCASE: &str = include_str!("showcase.md");

/// The images the built-in document refers to.
const BADGE_ONE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="20"><rect width="96" height="20" rx="4" fill="#2da44e"/><rect x="10" y="8" width="76" height="4" rx="2" fill="#ffffff"/></svg>"##;
const BADGE_TWO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="72" height="20"><rect width="72" height="20" rx="4" fill="#0969da"/><circle cx="36" cy="10" r="5" fill="#ffffff"/></svg>"##;

fn main() {
    let argument = std::env::args_os().nth(1);
    let is_page = argument
        .as_ref()
        .is_some_and(|argument| argument == "--page");
    let path = argument.filter(|_| !is_page).map(PathBuf::from);
    let source = match &path {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("cannot read {}: {error}", path.display());
                std::process::exit(1);
            }
        },
        None => SHOWCASE.to_string(),
    };
    let title = match &path {
        Some(path) => format!("Markdown preview: {}", path.display()),
        None => "Markdown preview: showcase".to_string(),
    };
    let document = Rc::new(if is_page {
        markdown::page(&components())
    } else {
        markdown::parse(&source)
    });
    let base_dir = path
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf);

    Application::new()
        .open_window(
            move |_| app_view(document, base_dir),
            Some(
                WindowConfig::default()
                    .size(Size::new(900.0, 800.0))
                    .title(title),
            ),
        )
        .run();
}

fn app_view(document: Rc<Document>, base_dir: Option<PathBuf>) -> impl IntoView {
    let dark = RwSignal::new(true);
    let theme = move || {
        if dark.get() {
            MarkdownTheme::dark()
        } else {
            MarkdownTheme::light()
        }
    };
    let scroll = MarkdownScroll::new();

    let callbacks = MarkdownCallbacks::new()
        .on_link(|target, link| match target {
            LinkTarget::Anchor { fragment } => println!("anchor link: #{fragment}"),
            other => println!("link clicked: {other:?} ({})", link.destination),
        })
        .load_image(move |destination| match destination {
            "badge-one.svg" => {
                Some(ImageSource::Bytes(BADGE_ONE.as_bytes().to_vec()))
            }
            "badge-two.svg" => {
                Some(ImageSource::Bytes(BADGE_TWO.as_bytes().to_vec()))
            }
            // Local files next to the document; remote images are not fetched.
            destination => {
                let path = base_dir.as_ref()?.join(destination);
                path.is_file().then_some(ImageSource::Path(path))
            }
        })
        .on_action(|action: &Action, reply: ActionReply| {
            println!("action: {} {}", action.method, action.params);
            let result = match action.method.as_str() {
                "fail" => Err("It did not work.".to_string()),
                _ => Ok(()),
            };
            floem::action::exec_after(Duration::from_secs(1), move |_| {
                reply.finish(result)
            });
        })
        .highlight_code(move |language, code| highlight(language, code, dark.get()));

    let preview = markdown_view_with_scroll(
        move || document.clone(),
        theme,
        callbacks,
        scroll.clone(),
    );

    let toggle = Label::new(move || {
        if dark.get() {
            "Switch to light".to_string()
        } else {
            "Switch to dark".to_string()
        }
    })
    .on_click(move |_| dark.update(|dark| *dark = !*dark))
    .style(move |s| {
        let theme = theme();
        s.padding_horiz(10.0)
            .padding_vert(4.0)
            .border(1.0)
            .border_color(theme.rule)
            .border_radius(6.0)
            .color(theme.text)
            .selectable(false)
            .cursor(CursorStyle::Pointer)
            .hover(move |s| s.background(theme.inline_code_background))
    });
    let top = {
        let scroll = scroll.clone();
        Label::new(move || format!("Top line: {}", scroll.first_visible_line() + 1))
            .style(move |s| s.color(theme().dim_text).selectable(false))
    };
    let home = Label::new("Back to top")
        .on_click(move |_| {
            scroll.scroll_to_line(0);
        })
        .style(move |s| {
            s.color(theme().link)
                .selectable(false)
                .cursor(CursorStyle::Pointer)
        });
    let bar = Stack::horizontal()
        .children((toggle, home, Empty::new().style(|s| s.flex_grow(1.0)), top))
        .style(move |s| {
            let theme = theme();
            s.flex_row()
                .items_center()
                .gap(16.0)
                .width_full()
                .padding(8.0)
                .border_bottom(1.0)
                .border_color(theme.rule)
        });

    Stack::vertical()
        .children((
            bar,
            preview
                .into_view()
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0)),
        ))
        .style(move |s| s.flex_col().size_full().background(theme().background))
}

/// A toy highlighter that colours a few Rust keywords, comments and numbers,
/// to show how an application plugs in its own.
fn highlight(
    language: &str,
    code: &str,
    dark: bool,
) -> Option<Vec<(Range<usize>, Color)>> {
    if !matches!(language, "rust" | "rs") {
        return None;
    }
    let (keyword, comment, number) = if dark {
        (
            Color::from_rgb8(0xC6, 0x78, 0xDD),
            Color::from_rgb8(0x7F, 0x84, 0x8E),
            Color::from_rgb8(0xD1, 0x9A, 0x66),
        )
    } else {
        (
            Color::from_rgb8(0xCF, 0x22, 0x2E),
            Color::from_rgb8(0x6E, 0x77, 0x81),
            Color::from_rgb8(0x05, 0x50, 0xAE),
        )
    };
    const KEYWORDS: &[&str] = &[
        "fn", "let", "mut", "pub", "use", "struct", "enum", "impl", "match", "if",
        "else", "for", "while", "loop", "return", "mod", "trait", "const", "static",
        "self", "Self",
    ];
    let mut spans = Vec::new();
    let mut offset = 0;
    for line in code.split_inclusive('\n') {
        let comment_at = line.find("//");
        if let Some(at) = comment_at {
            spans.push((offset + at..offset + line.trim_end().len(), comment));
        }
        let code_part = &line[..comment_at.unwrap_or(line.len())];
        let mut word_start = None;
        for (index, character) in
            code_part.char_indices().chain([(code_part.len(), ' ')])
        {
            let in_word = character.is_alphanumeric() || character == '_';
            match (word_start, in_word) {
                (None, true) => word_start = Some(index),
                (Some(start), false) => {
                    let word = &code_part[start..index];
                    if KEYWORDS.contains(&word) {
                        spans.push((offset + start..offset + index, keyword));
                    } else if word.starts_with(|c: char| c.is_ascii_digit()) {
                        spans.push((offset + start..offset + index, number));
                    }
                    word_start = None;
                }
                _ => {}
            }
        }
        offset += line.len();
    }
    Some(spans)
}

/// A page with every kind of component.
fn components() -> Vec<PageBlock> {
    let cell = |text: &str| PageCell {
        text: text.to_string(),
        ..PageCell::default()
    };
    let row = |texts: [&str; 3]| texts.map(cell).to_vec();
    let node = |name: &str, note: Option<&str>, children| PageNode {
        name: name.to_string(),
        note: note.map(str::to_string),
        children,
    };
    let series = |name: &str, values: &[f64]| ChartSeries {
        name: name.to_string(),
        values: values.to_vec(),
    };
    let months = ["June", "July", "August", "September", "October"];
    let chart = |kind, title: &str, unit: &str, series| {
        PageBlock::Chart(Chart {
            kind,
            title: Some(title.to_string()),
            unit: Some(unit.to_string()),
            labels: months.map(str::to_string).to_vec(),
            series,
        })
    };
    let action = |label: &str, method: &str| {
        PageBlock::Action(Action {
            label: label.to_string(),
            method: method.to_string(),
            params: "{}".to_string(),
            confirm: None,
        })
    };
    vec![
        PageBlock::Markdown(
            "# Components\n\nThe text between them is **Markdown**.".to_string(),
        ),
        PageBlock::Table(PageTable {
            alignments: vec![Alignment::Left, Alignment::Right, Alignment::None],
            header: Some(row(["Name", "Size", "Note"])),
            rows: vec![
                row(["`cache`", "12 MB", "May be deleted"]),
                row(["`shop.sqlite`", "340 MB", "[The database](#charts)"]),
                vec![PageCell {
                    col_span: 3,
                    ..cell("**Without a limit**")
                }],
            ],
            footer: Some(row(["Total", "352 MB", ""])),
        }),
        PageBlock::List {
            start: Some(3),
            items: vec![
                PageItem {
                    text: "Stop the server".to_string(),
                    blocks: Vec::new(),
                },
                PageItem {
                    text: "Copy the *data*".to_string(),
                    blocks: vec![PageBlock::Markdown("- all of it".to_string())],
                },
            ],
        },
        PageBlock::Tree(node(
            "data",
            Some("in the *home* folder"),
            Some(vec![
                node(
                    "cache",
                    None,
                    Some(vec![node("images", Some("thumbnails"), Some(Vec::new()))]),
                ),
                node("shop.sqlite", Some("the database, see `server`"), None),
            ]),
        )),
        PageBlock::Details {
            summary: "How to **restore** it".to_string(),
            open: false,
            blocks: vec![PageBlock::Markdown("Copy the files back.".to_string())],
        },
        PageBlock::Markdown("## Charts".to_string()),
        chart(
            ChartKind::Bar,
            "Cost of runs",
            "USD",
            vec![
                series("plan", &[1.5, 2.25, 0.8, 1.1, 3.4]),
                series("review", &[0.5, 0.75, 1.2, 0.9, 0.4]),
            ],
        ),
        chart(
            ChartKind::Line,
            "Duration",
            "min",
            vec![
                series("plan", &[12.0, 15.0, 9.0, 11.0, 18.0]),
                series("implement", &[41.0, 38.0, f64::NAN, 52.0, 47.0]),
                series("review", &[7.0, 6.0, 8.0, 5.0, 9.0]),
            ],
        ),
        PageBlock::Markdown("## Actions".to_string()),
        action("Start the review", "start"),
        action("Start what fails", "fail"),
        PageBlock::Unknown("map".to_string()),
    ]
}

//! Tests for rendering, outlining, theming, size capping and the cache.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{
    Color, DiagramCache, MermaidError, RenderOptions, RenderedDiagram, outline,
    render, render_with_text,
};

/// One small diagram per family the renderer supports.
const SAMPLES: &[(&str, &str)] = &[
    (
        "flowchart",
        "flowchart LR\n  A[Hello world] -->|yes| B{Decide}\n  B --> C((End))\n  subgraph Group\n    C --> D[(Database)]\n  end\n  B -.-> E>Flag]\n  E ==> F([Stadium])\n  F --o G[[Sub]]\n  G --x A",
    ),
    (
        "graph",
        "graph TD\n  Start --> Stop\n  Start --> Other[Some other node]",
    ),
    (
        "sequence",
        "sequenceDiagram\n  participant Alice\n  actor Bob\n  Alice->>Bob: Hello Bob, how are you?\n  activate Bob\n  Note right of Bob: Bob thinks\n  Bob-->>Alice: I am good thanks!\n  deactivate Bob\n  loop Every minute\n    Alice->>Bob: ping\n  end",
    ),
    (
        "class",
        "classDiagram\n  class Animal {\n    +String name\n    +eat() void\n  }\n  class Dog\n  Animal <|-- Dog\n  Dog --> Bone : chews",
    ),
    (
        "state",
        "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running : start\n  state Running {\n    [*] --> Working\n    Working --> [*]\n  }\n  Running --> [*]",
    ),
    (
        "er",
        "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  CUSTOMER {\n    string name\n    int id PK\n  }\n  ORDER ||--|{ LINE_ITEM : contains",
    ),
    (
        "gantt",
        "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section Build\n  Task one :a1, 2024-01-01, 30d\n  Task two :after a1, 20d\n  section Ship\n  Release :milestone, 2024-02-25, 0d",
    ),
    (
        "pie",
        "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85\n  \"Rats\" : 15",
    ),
    (
        "journey",
        "journey\n  title My working day\n  section Go to work\n    Make tea: 5: Me\n    Go upstairs: 3: Me, Cat\n  section Go home\n    Sit down: 5: Me",
    ),
    (
        "gitgraph",
        "gitGraph\n  commit\n  branch develop\n  checkout develop\n  commit\n  checkout main\n  merge develop\n  commit tag: \"v1.0\"",
    ),
    (
        "mindmap",
        "mindmap\n  root((Editor))\n    Features\n      Preview\n      Agent panel\n    Themes\n      One Dark",
    ),
    (
        "timeline",
        "timeline\n  title History\n  2020 : Idea\n  2021 : Prototype : Funding\n  2022 : Release",
    ),
    (
        "quadrantchart",
        "quadrantChart\n  title Reach and engagement\n  x-axis Low Reach --> High Reach\n  y-axis Low Engagement --> High Engagement\n  quadrant-1 Expand\n  quadrant-2 Promote\n  quadrant-3 Rethink\n  quadrant-4 Improve\n  Campaign A: [0.3, 0.6]\n  Campaign B: [0.45, 0.23]",
    ),
    (
        "xychart",
        "xychart-beta\n  title \"Sales\"\n  x-axis [jan, feb, mar, apr]\n  y-axis \"Revenue\" 0 --> 100\n  bar [20, 45, 70, 90]\n  line [20, 45, 70, 90]",
    ),
    (
        "sankey",
        "sankey-beta\n\nSource,Middle,10\nSource,Other,5\nMiddle,Sink,10\nOther,Sink,5",
    ),
    (
        "requirement",
        "requirementDiagram\n  requirement test_req {\n    id: 1\n    text: the test text.\n    risk: high\n    verifymethod: test\n  }\n  element test_entity {\n    type: simulation\n  }\n  test_entity - satisfies -> test_req",
    ),
    (
        "c4",
        "C4Context\n  title System Context\n  Person(user, \"User\", \"A person\")\n  System(app, \"Application\", \"The system\")\n  Rel(user, app, \"Uses\")",
    ),
    (
        "block",
        "block-beta\n  columns 3\n  a[\"Alpha\"] b[\"Beta\"] c[\"Gamma\"]\n  d[\"Delta\"]:3",
    ),
    (
        "packet",
        "packet-beta\n  0-15: \"Source Port\"\n  16-31: \"Destination Port\"\n  32-63: \"Sequence Number\"",
    ),
    (
        "kanban",
        "kanban\n  Todo\n    [Write docs]\n    [Fix bug]\n  Done\n    [Ship release]",
    ),
    (
        "architecture",
        "architecture-beta\n  group api(cloud)[API]\n  service db(database)[Database] in api\n  service server(server)[Server] in api\n  db:L -- R:server",
    ),
    (
        "radar",
        "radar-beta\n  title Skills\n  axis a[\"Speed\"], b[\"Power\"], c[\"Range\"]\n  curve x[\"Alpha\"]{3, 4, 5}\n  curve y[\"Beta\"]{5, 2, 3}\n  max 5",
    ),
    (
        "treemap",
        "treemap-beta\n\"Root\"\n    \"Branch one\"\n        \"Leaf A\": 10\n        \"Leaf B\": 20\n    \"Branch two\"\n        \"Leaf C\": 15",
    ),
    (
        "cynefin",
        "cynefin-beta\n  title Team Practices\n  clear\n    \"Runbook\"\n  complex\n    \"Retrospective\"\n  clear --> complex : \"Probe\"",
    ),
    (
        "eventmodeling",
        "eventmodeling\ntf 01 ui Shop.Cart\ntf 02 cmd Ordering.AddItem ->> 01 { sku: \"SKU-1\" }\ntf 03 evt Cart.ItemAdded ->> 02 [[ItemAddedData]]\nrf 04 rmo Read.CartSummary\ntf 05 evt Checkout.CheckedOut",
    ),
    (
        "ishikawa",
        "ishikawa\nLate delivery\n  People\n    Too few reviewers\n  Process\n    Unclear handoff",
    ),
    (
        "railroad",
        "railroad-beta\ntitle \"Expr Grammar\"\nExpr = choice(nonterminal(\"Term\"), sequence(nonterminal(\"Term\"), terminal(\"+\"), nonterminal(\"Expr\"))) ;",
    ),
    (
        "treeview",
        "treeView-beta\n  \"packages\"\n    \"mermaid\"\n      \"src\"\n    \"parser\"",
    ),
    (
        "venn",
        "venn-beta\n  set A[\"Alpha\"]:20\n  set B[\"Beta\"]:12\n  union A,B[\"AB\"]:3",
    ),
    (
        "wardley",
        "wardley-beta\ntitle Tea Shop\nanchor User [0.95, 0.50]\ncomponent Cup [0.75, 0.40]\ncomponent Tea [0.50, 0.70]\nUser -> Cup\nCup -> Tea",
    ),
    (
        "zenuml",
        "zenuml\n  Alice->Bob: Hello\n  Bob-->Alice: Reply",
    ),
    (
        "json",
        "json\n{\"service\": \"merman\", \"accent\": \"#2563eb\", \"items\": [1, true]}",
    ),
];

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

/// Asserts everything a consumer relies on for a successfully rendered
/// diagram.
fn check_rendered(name: &str, diagram: &RenderedDiagram, options: &RenderOptions) {
    let svg = &diagram.svg;
    for forbidden in ["<text", "<tspan", "<foreignObject", "<filter", "<image"] {
        assert!(
            !svg.contains(forbidden),
            "{name}: output contains {forbidden}"
        );
    }
    assert!(svg.contains("<path"), "{name}: no paths");
    assert!(svg.contains(" d=\""), "{name}: no path data");
    assert!(
        diagram.width.is_finite() && diagram.width > 0.0,
        "{name}: width {}",
        diagram.width
    );
    assert!(
        diagram.height.is_finite() && diagram.height > 0.0,
        "{name}: height {}",
        diagram.height
    );
    if options.max_width.is_finite() && options.max_width > 0.0 {
        assert!(
            diagram.width <= options.max_width + 0.01,
            "{name}: too wide"
        );
    }
    if options.max_height.is_finite() && options.max_height > 0.0 {
        assert!(
            diagram.height <= options.max_height + 0.01,
            "{name}: too tall"
        );
    }
    // Must parse the way the UI toolkit parses it: with no fonts at all.
    let tree = outline::parse_for_test(svg)
        .unwrap_or_else(|error| panic!("{name}: output does not parse: {error}"));
    assert!(
        (tree.size().width() - diagram.width).abs() < 0.5,
        "{name}: reported width {} but SVG is {}",
        diagram.width,
        tree.size().width()
    );
    assert!(
        (tree.size().height() - diagram.height).abs() < 0.5,
        "{name}: reported height {} but SVG is {}",
        diagram.height,
        tree.size().height()
    );
}

/// Number of paths the renderer's SVG yields when its text cannot be drawn
/// (no fonts): the baseline against which outlined labels are counted.
fn paths_without_text(source: &str, options: &RenderOptions) -> usize {
    let raw = render_with_text(source, options).expect("raw render");
    assert!(raw.contains("<text"), "sample has no text labels");
    let tree = outline::parse_for_test(&raw).expect("raw svg parses");
    count(&tree.to_string(&usvg::WriteOptions::default()), "<path")
}

#[test]
fn every_supported_family_renders_to_outlined_svg() {
    let options = RenderOptions::dark();
    let mut failures = Vec::new();
    for (name, source) in SAMPLES {
        match render(source, &options) {
            Ok(diagram) => {
                check_rendered(name, &diagram, &options);
                let with_labels = count(&diagram.svg, "<path");
                let without_labels = paths_without_text(source, &options);
                if with_labels <= without_labels {
                    failures.push(format!(
                        "{name}: labels were dropped ({with_labels} paths with text, {without_labels} without)"
                    ));
                }
            }
            Err(error) => failures.push(format!("{name}: {error:?}")),
        }
    }
    assert!(failures.is_empty(), "samples failed: {failures:#?}");
}

#[test]
fn samples_cover_the_families_the_renderer_lists() {
    // Guards the family list in the documentation: if the renderer gains or
    // loses families, this test says so.
    let tested: Vec<&str> = SAMPLES.iter().map(|(name, _)| *name).collect();
    // Families without a sample: grammar variants of `railroad` that share
    // its renderer, `info` (a version banner), and three whose syntax is not
    // documented upstream yet.
    let untested = [
        "railroadabnf",
        "railroadebnf",
        "railroadpeg",
        "info",
        "swimlane",
        "agentflow",
        "usecase",
    ];
    for family in merman::supported_diagrams() {
        let family = family.to_string().to_lowercase();
        assert!(
            tested.contains(&family.as_str()) || untested.contains(&family.as_str()),
            "family {family} is neither tested nor listed as untested"
        );
    }
}

#[test]
fn longer_labels_produce_more_outline_data_and_wider_boxes() {
    let options = RenderOptions::light();
    let short = render("flowchart LR\n  A[Hi] --> B[Yo]", &options).expect("short");
    let long = render(
        "flowchart LR\n  A[A considerably longer label] --> B[Another long label here]",
        &options,
    )
    .expect("long");
    assert!(count(&long.svg, "<path") >= count(&short.svg, "<path"));
    assert!(long.svg.len() > short.svg.len() + 2_000);
    assert!(long.width > short.width + 100.0, "boxes grow with labels");
}

#[test]
fn labels_fit_inside_their_boxes() {
    // The layout measures with the embedded font, so the box reserved for a
    // label must be wider than the label's shaped width at that size, but
    // not by much.
    let label = "A fairly long label 12345";
    let options = RenderOptions::light();
    let source = format!("flowchart LR\n  A[{label}]");
    let raw = render_with_text(&source, &options).expect("raw render");
    let diagram = render(&source, &options).expect("render");
    let text_width =
        crate::fonts::text_width(label, None, f64::from(options.font_size)) as f32;
    assert!(raw.contains(label), "label is a single text run");
    assert!(
        diagram.width > text_width,
        "diagram ({}) narrower than its label ({text_width})",
        diagram.width
    );
    assert!(
        diagram.width < text_width + 80.0,
        "box ({}) is far wider than its label ({text_width}): measurement mismatch",
        diagram.width
    );
}

#[test]
fn non_ascii_labels_are_outlined() {
    let options = RenderOptions::light();
    let source =
        "flowchart LR\n  A[Příliš žluťoučký kůň] --> B[Ελληνικά и кириллица]";
    let diagram = render(source, &options).expect("render");
    check_rendered("non-ascii", &diagram, &options);
    assert!(count(&diagram.svg, "<path") > paths_without_text(source, &options));
}

#[test]
fn characters_without_glyphs_do_not_fail_the_render() {
    let options = RenderOptions::light();
    let diagram = render("flowchart LR\n  A[日本語 ok] --> B[fine]", &options)
        .expect("render");
    check_rendered("missing-glyphs", &diagram, &options);
}

#[test]
fn invalid_sources_return_errors() {
    let options = RenderOptions::default();
    assert_eq!(render("", &options), Err(MermaidError::Empty));
    assert_eq!(render("  \n\t\r\n ", &options), Err(MermaidError::Empty));
    assert_eq!(
        render("this is not a diagram", &options),
        Err(MermaidError::NoDiagram)
    );

    let unterminated = "flowchart LR\n  A[";
    match render(unterminated, &options) {
        Err(MermaidError::Parse { message, span }) => {
            assert!(!message.is_empty());
            let span = span.expect("this parse error carries a span");
            assert!(span.start <= span.end && span.end <= unterminated.len());
        }
        other => panic!("expected a parse error, got {other:?}"),
    }
    for source in [
        "%% only a comment",
        "graph TD\n  A -->",
        "pie\n  \"a\" : x",
        "sequenceDiagram\n  Alice->>",
        "classDiagram\n  class {",
        "erDiagram\n  A ||--",
        "stateDiagram-v2\n  [*] -->",
    ] {
        let result = render(source, &options);
        assert!(result.is_err(), "{source:?} rendered: {result:?}");
        let message = result.expect_err("checked above").to_string();
        assert!(!message.is_empty());
    }
}

#[test]
fn invalid_options_return_errors() {
    for font_size in [0.0, -3.0, f32::NAN, f32::INFINITY] {
        let options = RenderOptions {
            font_size,
            ..RenderOptions::light()
        };
        assert!(matches!(
            render("flowchart LR\n  A --> B", &options),
            Err(MermaidError::Theme(_))
        ));
    }
}

/// Deterministic pseudo-random generator (xorshift64*).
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
fn arbitrary_sources_never_panic() {
    const HEADERS: &[&str] = &[
        "flowchart LR",
        "graph TD",
        "sequenceDiagram",
        "classDiagram",
        "pie",
        "gantt",
        "stateDiagram-v2",
        "erDiagram",
        "mindmap",
        "",
    ];
    const FRAGMENTS: &[&str] = &[
        "\n",
        "\n  ",
        " ",
        "A",
        "B",
        "-->",
        "---",
        "-.->",
        "==>",
        "[",
        "]",
        "(",
        ")",
        "{",
        "}",
        "|",
        ":",
        ";",
        "\"",
        "'",
        "%%",
        "%%{init: {",
        "}}%%",
        "subgraph",
        "end",
        "class",
        "note",
        "title",
        "<br/>",
        "&",
        "#",
        "🐎",
        "ž",
        "\u{0}",
        "1",
        "||--o{",
        "->>",
        "participant",
        "[*]",
    ];
    let options = RenderOptions {
        time_limit: Some(Duration::from_secs(5)),
        ..RenderOptions::light()
    };
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    let mut rendered = 0;
    for _ in 0..300 {
        let mut source = HEADERS[rng.below(HEADERS.len())].to_string();
        for _ in 0..rng.below(24) {
            source.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        }
        // The property is "returns", not a particular outcome; a contained
        // renderer panic would surface as `MermaidError::Panic`.
        match render(&source, &options) {
            Ok(diagram) => {
                // A degenerate diagram may legitimately have no paths, so
                // only the safety properties are checked here.
                rendered += 1;
                assert!(!diagram.svg.contains("<text"), "{source:?}");
                assert!(diagram.width > 0.0 && diagram.height > 0.0);
                assert!(outline::parse_for_test(&diagram.svg).is_ok(), "{source:?}");
            }
            Err(MermaidError::Panic(message)) => {
                panic!("renderer panicked on {source:?}: {message}")
            }
            Err(_) => {}
        }
        let bytes: Vec<u8> = (0..rng.below(64)).map(|_| rng.next() as u8).collect();
        if let Err(MermaidError::Panic(message)) =
            render(&String::from_utf8_lossy(&bytes), &options)
        {
            panic!("renderer panicked on bytes {bytes:?}: {message}");
        }
    }
    // Not a requirement, just evidence the generator reaches the renderer.
    println!("fuzz: {rendered} of 300 structured inputs rendered");
}

#[test]
fn dark_and_light_differ_and_colours_are_applied() {
    let source = "flowchart LR\n  A[One] --> B[Two]";
    let light = render(source, &RenderOptions::light()).expect("light");
    let dark = render(source, &RenderOptions::dark()).expect("dark");
    assert_ne!(light.svg, dark.svg);
    assert_eq!((light.width, light.height), (dark.width, dark.height));

    let custom = RenderOptions {
        foreground: Color::rgb(0x12, 0x34, 0x56),
        line: Color::rgb(0xAB, 0xCD, 0xEF),
        node_fill: Color::rgb(0xFE, 0xDC, 0xBA),
        ..RenderOptions::light()
    };
    let themed = render(source, &custom).expect("custom colours");
    let lower = themed.svg.to_lowercase();
    for colour in ["#123456", "#abcdef", "#fedcba"] {
        assert!(lower.contains(colour), "{colour} not used in the output");
    }
    assert!(!light.svg.to_lowercase().contains("#123456"));
}

#[test]
fn accent_colour_is_applied() {
    let source = "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section A\n  Task :a1, 2024-01-01, 30d";
    let options = RenderOptions {
        accent: Color::rgb(0xC6, 0x78, 0xDD),
        ..RenderOptions::dark()
    };
    let themed = render(source, &options).expect("render");
    let plain = render(source, &RenderOptions::dark()).expect("render");
    assert_ne!(themed.svg, plain.svg, "accent changes the output");
}

#[test]
fn background_is_transparent_unless_requested() {
    let source = "flowchart LR\n  A --> B";
    let transparent = RenderOptions {
        background: Color::rgb(0x10, 0x20, 0x30),
        ..RenderOptions::dark()
    };
    let painted = RenderOptions {
        paint_background: true,
        ..transparent.clone()
    };
    let without = render(source, &transparent).expect("transparent");
    let with = render(source, &painted).expect("painted");
    assert!(!without.svg.to_lowercase().contains("#102030"));
    assert!(with.svg.to_lowercase().contains("#102030"));
    check_rendered("painted", &with, &painted);
}

#[test]
fn font_size_scales_the_diagram() {
    let source = "flowchart LR\n  A[Some label text] --> B[Other label text]";
    let sized = |font_size: f32| {
        render(
            source,
            &RenderOptions {
                font_size,
                ..RenderOptions::light()
            },
        )
        .expect("render")
    };
    let (small, large) = (sized(10.0), sized(24.0));
    assert!(
        large.width > small.width * 1.3,
        "{} vs {}",
        large.width,
        small.width
    );
}

#[test]
fn size_cap_scales_the_output_down() {
    let source = "flowchart LR\n  A[First node] --> B[Second node] --> C[Third node] --> D[Fourth node]";
    let uncapped = render(source, &RenderOptions::light()).expect("uncapped");
    assert!(uncapped.width > 300.0);

    let options = RenderOptions {
        max_width: 200.0,
        ..RenderOptions::light()
    };
    let capped = render(source, &options).expect("capped");
    check_rendered("capped-width", &capped, &options);
    assert!((capped.width - 200.0).abs() < 0.01, "{}", capped.width);
    let aspect = uncapped.width / uncapped.height;
    assert!((capped.width / capped.height - aspect).abs() < 0.01);
    assert!(capped.svg.contains("viewBox=\"0 0 "));

    let options = RenderOptions {
        max_height: 20.0,
        ..RenderOptions::light()
    };
    let capped = render(source, &options).expect("capped by height");
    check_rendered("capped-height", &capped, &options);
    assert!((capped.height - 20.0).abs() < 0.01, "{}", capped.height);
    assert!(capped.width < uncapped.width);

    // A cap that is not a positive number disables the limit.
    for cap in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let options = RenderOptions {
            max_width: cap,
            max_height: cap,
            ..RenderOptions::light()
        };
        let diagram = render(source, &options).expect("no cap");
        assert_eq!(diagram.width, uncapped.width);
    }
}

#[test]
fn huge_diagram_completes_or_is_rejected_cleanly() {
    let mut source = String::from("flowchart TD\n");
    for index in 0..400 {
        source.push_str(&format!(
            "  N{index}[Node number {index}] --> N{}[Node number {}]\n",
            index + 1,
            index + 1
        ));
        if index % 7 == 0 {
            source
                .push_str(&format!("  N{index} --> N{}\n", (index * 3 + 11) % 400));
        }
    }
    let options = RenderOptions {
        time_limit: Some(Duration::from_secs(60)),
        ..RenderOptions::light()
    };
    let started = Instant::now();
    let result = render(&source, &options);
    let elapsed = started.elapsed();
    println!(
        "huge diagram: {elapsed:?}, {:?}",
        result.as_ref().map(|diagram| (
            diagram.width,
            diagram.height,
            diagram.svg.len()
        ))
    );
    assert!(elapsed < Duration::from_secs(120), "took {elapsed:?}");
    match result {
        Ok(diagram) => check_rendered("huge", &diagram, &options),
        Err(MermaidError::LimitExceeded(_) | MermaidError::Timeout) => {}
        Err(other) => panic!("unexpected failure: {other:?}"),
    }
}

#[test]
fn expired_time_limit_reports_a_timeout() {
    let options = RenderOptions {
        time_limit: Some(Duration::ZERO),
        ..RenderOptions::light()
    };
    assert_eq!(
        render("flowchart LR\n  A --> B", &options),
        Err(MermaidError::Timeout)
    );
}

#[test]
fn rendering_is_deterministic() {
    let source = SAMPLES[2].1;
    let options = RenderOptions::dark();
    assert_eq!(render(source, &options), render(source, &options));
}

#[test]
fn colour_parsing_and_formatting() {
    assert_eq!(Color::from_hex("#abc"), Some(Color::rgb(0xAA, 0xBB, 0xCC)));
    assert_eq!(
        Color::from_hex("#abcd"),
        Some(Color::rgba(0xAA, 0xBB, 0xCC, 0xDD))
    );
    assert_eq!(
        Color::from_hex("282C34"),
        Some(Color::rgb(0x28, 0x2C, 0x34))
    );
    assert_eq!(
        Color::from_hex(" #282c3480 "),
        Some(Color::rgba(0x28, 0x2C, 0x34, 0x80))
    );
    for invalid in [
        "",
        "#",
        "#12",
        "#12345",
        "#gggggg",
        "#čččččč",
        "red",
        "#+1+2+3",
    ] {
        assert_eq!(Color::from_hex(invalid), None, "{invalid:?}");
    }
    assert_eq!(Color::rgb(1, 2, 255).to_hex(), "#0102FF");
    assert_eq!(Color::rgba(1, 2, 255, 0).to_hex(), "#0102FF00");
    assert_eq!(
        Color::rgb(0, 0, 0).mix(Color::rgb(255, 255, 255), 0.5),
        Color::rgb(128, 128, 128)
    );
}

#[test]
fn cache_returns_the_same_result_without_rendering_again() {
    let cache = DiagramCache::new(4);
    assert!(cache.is_empty());
    assert_eq!(cache.capacity(), 4);
    let options = RenderOptions::light();
    let source = "flowchart LR\n  A --> B";
    assert!(cache.get(source, &options).is_none());
    let first = cache.get_or_render(source, &options).expect("renders");
    let second = cache.get_or_render(source, &options).expect("cached");
    assert!(
        Arc::ptr_eq(&first, &second),
        "second call must hit the cache"
    );
    assert_eq!(cache.len(), 1);
    assert_eq!(*first, render(source, &options).expect("direct render"));
    let peeked = cache.get(source, &options).expect("present").expect("ok");
    assert!(Arc::ptr_eq(&first, &peeked));

    // Different options are a different entry.
    let dark = cache
        .get_or_render(source, &RenderOptions::dark())
        .expect("dark");
    assert!(!Arc::ptr_eq(&first, &dark));
    assert_eq!(cache.len(), 2);

    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn cache_is_bounded_and_evicts_least_recently_used() {
    let cache = DiagramCache::new(3);
    let options = RenderOptions::light();
    let source = |index: usize| format!("flowchart LR\n  A{index} --> B{index}");
    for index in 0..3 {
        cache
            .get_or_render(&source(index), &options)
            .expect("render");
    }
    assert_eq!(cache.len(), 3);
    // Touch 0 so that 1 becomes the least recently used.
    assert!(cache.get(&source(0), &options).is_some());
    cache.get_or_render(&source(3), &options).expect("render");
    assert_eq!(cache.len(), 3);
    assert!(cache.get(&source(1), &options).is_none(), "1 was evicted");
    for index in [0, 2, 3] {
        assert!(cache.get(&source(index), &options).is_some(), "{index}");
    }
    for index in 10..30 {
        cache
            .get_or_render(&source(index), &options)
            .expect("render");
        assert!(cache.len() <= 3);
    }
    assert_eq!(DiagramCache::new(0).capacity(), 1);
}

#[test]
fn cache_remembers_failures_but_not_timeouts() {
    let cache = DiagramCache::new(4);
    let options = RenderOptions::light();
    let broken = "flowchart LR\n  A[";
    let first = cache.get_or_render(broken, &options);
    assert!(matches!(first, Err(MermaidError::Parse { .. })));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get(broken, &options), Some(first));

    let impatient = RenderOptions {
        time_limit: Some(Duration::ZERO),
        ..RenderOptions::light()
    };
    assert_eq!(
        cache.get_or_render("flowchart LR\n  A --> B", &impatient),
        Err(MermaidError::Timeout)
    );
    assert_eq!(cache.len(), 1, "timeouts are not cached");
}

#[test]
fn cache_is_shareable_across_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<DiagramCache>();
    assert_send_sync::<RenderedDiagram>();
    assert_send_sync::<MermaidError>();
    assert_send_sync::<RenderOptions>();

    let cache = Arc::new(DiagramCache::new(8));
    let options = RenderOptions::dark();
    let handles: Vec<_> = (0..4)
        .map(|thread| {
            let cache = Arc::clone(&cache);
            let options = options.clone();
            std::thread::spawn(move || {
                for index in 0..3 {
                    let source = format!(
                        "flowchart LR\n  T{index} --> U{}",
                        (thread + index) % 3
                    );
                    cache.get_or_render(&source, &options).expect("render");
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("render thread");
    }
    assert!(cache.len() <= 8 && !cache.is_empty());
}

/// Writes rendered samples to the system temp directory so a human can look
/// at them. Two by default; set `MERMAID_WRITE_ALL_SAMPLES=1` to write every
/// family in both colour schemes.
#[test]
fn writes_sample_svgs_for_inspection() {
    let directory = std::env::temp_dir().join("aigent-mermaid-samples");
    std::fs::create_dir_all(&directory).expect("create sample directory");
    let mut jobs = vec![
        (
            "flowchart-dark.svg".to_string(),
            SAMPLES[0].1,
            RenderOptions::dark(),
        ),
        (
            "sequence-light.svg".to_string(),
            SAMPLES[2].1,
            RenderOptions::light(),
        ),
    ];
    if std::env::var_os("MERMAID_WRITE_ALL_SAMPLES").is_some() {
        for (name, source) in SAMPLES {
            jobs.push((
                format!("all-{name}-dark.svg"),
                source,
                RenderOptions::dark(),
            ));
            jobs.push((
                format!("all-{name}-light.svg"),
                source,
                RenderOptions::light(),
            ));
        }
    }
    for (file, source, options) in jobs {
        let diagram = render(source, &options).expect("render sample");
        let path = directory.join(file);
        std::fs::write(&path, &diagram.svg).expect("write sample");
        println!("sample written to {}", path.display());
    }
}

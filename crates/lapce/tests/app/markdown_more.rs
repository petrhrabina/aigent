//! What a Markdown preview makes of a document: code, diagrams, front matter, formulas, HTML,
//! notes and links.

use crate::{
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, has_node, nodes},
    tests::{drag, open_confirmed, read_first_tab},
};

/// The preview of `text`, once `shown` is in its outline.
fn preview(fixture: Fixture, text: &str, shown: &str) -> (Lapce, String) {
    let mut lapce = Lapce::start(fixture.file("a.md", text));
    open_confirmed(&mut lapce, "a.md");
    lapce.run_command("Open Markdown Preview");
    let outline = lapce.wait_for("the preview", |o| has_node(o, shown));
    (lapce, outline)
}

fn copied(lapce: &Lapce) -> String {
    read_first_tab(lapce, |_| floem::Clipboard::get_contents()).unwrap_or_default()
}

/// Where the text `value` is.
fn at(outline: &str, value: &str) -> (f64, f64, f64, f64) {
    let label = format!("Label value=\"{value}\"");
    find_node(outline, &label)
        .and_then(bounds)
        .unwrap_or_else(|| panic!("no {label}:\n{outline}"))
}

pub fn code_has_the_name_of_its_file_and_is_copied_alone() {
    let text = "```ts [src/[id\\]/main.ts] {1,3-4}\nlet a = 1;\nlet b = 2;\n```\n\n\
                ```rust\nfn main() {}\n```\n\n~~~\nplain\n~~~\n";
    let (mut lapce, outline) =
        preview(Fixture::new(), text, "Label value=\"src/[id]/main.ts\"");
    assert!(has_node(&outline, "Label value=\"rust\""), "{outline}");
    // The name says what language it is.
    assert!(!has_node(&outline, "Label value=\"ts\""), "{outline}");
    assert!(!outline.contains("{1,3-4}"), "{outline}");
    assert_eq!(
        count_nodes(&outline, "Button \"Copy code\""),
        3,
        "{outline}"
    );
    lapce.click_node("Button \"Copy code\"");
    lapce.settle();
    assert_eq!(copied(&lapce), "let a = 1;\nlet b = 2;");
}

pub fn a_diagram_is_switched_to_its_source_and_copied() {
    let source = "graph TD\n    A[Start] --> B[End]";
    let text = format!("```mermaid\n{source}\n```\n");
    let picture = "Image \"Mermaid diagram\"";
    let (mut lapce, outline) = preview(Fixture::new(), &text, picture);
    let shows_source = |outline: &str| {
        nodes(outline)
            .any(|node| node.starts_with("Code") && node.contains("A[Start]"))
    };
    assert!(!shows_source(&outline), "{outline}");
    lapce.click_node("Tab \"Code\"");
    lapce.wait_for("the source", |o| shows_source(o) && !has_node(o, picture));
    lapce.click_node("Button \"Copy code\"");
    lapce.settle();
    assert_eq!(copied(&lapce), source);
    lapce.click_node("Tab \"Preview\"");
    lapce.wait_for("the picture", |o| has_node(o, picture) && !shows_source(o));
}

pub fn front_matter_is_a_table_or_its_source() {
    let text = "---\ntitle: The shop\ntags: [a, b]\n---\n\n# Body\n";
    let (_lapce, outline) = preview(Fixture::new(), text, "Heading \"Body\"");
    let (title, shop) = (at(&outline, "title"), at(&outline, "The shop"));
    assert!(
        (title.1 - shop.1).abs() < 2.0 && title.0 < shop.0,
        "{outline}"
    );
    assert!(has_node(&outline, "Label value=\"tags\""), "{outline}");
    let heading = find_node(&outline, "Heading \"Body\"")
        .and_then(bounds)
        .unwrap();
    assert!(heading.1 > shop.1, "{outline}");
}

pub fn front_matter_that_cannot_be_read_is_its_source() {
    let text = "---\nthis is no key\n---\n\n# Body\n";
    let (_lapce, outline) = preview(Fixture::new(), text, "Heading \"Body\"");
    assert!(outline.contains("this is no key"), "{outline}");
    let preview =
        crate::driver::subtree(&outline, "Group \"Preview a.md\"").unwrap();
    assert!(
        !preview.iter().any(|node| node.starts_with("Table")),
        "{outline}"
    );
}

pub fn formulas_are_typeset_and_wrong_ones_are_their_source() {
    let text =
        "Inline $a^2 + b^2$ here.\n\n$$\n\\frac{1}{2}\n$$\n\n$$\n\\nosuch{x}\n$$\n";
    let (_lapce, outline) = preview(Fixture::new(), text, "Math");
    let formulas = nodes(&outline).filter(|node| node.starts_with("Math"));
    let formulas: Vec<_> = formulas.collect();
    assert!(
        formulas.iter().any(|node| node.contains("frac{1}{2}")),
        "{formulas:?}"
    );
    assert!(
        outline.contains("nosuch"),
        "the source of the wrong one: {outline}"
    );
    assert!(outline.contains("a^2 + b^2"), "{outline}");
}

pub fn html_is_shown_as_what_it_means() {
    let text = "\
<table>
<tr><th>Name</th><th>Size</th><th>Note</th></tr>
<tr><td colspan=\"2\">both columns</td><td rowspan=\"2\">two rows</td></tr>
<tr><td>left</td><td>middle</td></tr>
</table>

<details>
<summary>More <b>of it</b></summary>

Some *hidden* words.

</details>

<details open><summary>Open one</summary>Shown words.</details>

<script>evil()</script>

Press <kbd>Enter</kbd>, a Vec<String> stays.
";
    let (mut lapce, outline) = preview(Fixture::new(), text, "Table");
    let (both, left) = (at(&outline, "both columns"), at(&outline, "left"));
    let (middle, two) = (at(&outline, "middle"), at(&outline, "two rows"));
    let note = at(&outline, "Note");
    assert!((both.0 - left.0).abs() < 2.0, "{outline}");
    assert!(
        two.0 > middle.0 && (two.0 - note.0).abs() < 2.0,
        "{outline}"
    );
    assert!(!outline.contains("evil"), "{outline}");
    assert!(
        outline.contains("Press Enter, a Vec<String> stays."),
        "{outline}"
    );
    assert!(outline.contains("Shown words."), "{outline}");
    assert!(!outline.contains("hidden words"), "{outline}");

    let summary = "DisclosureTriangle \"More of it\"";
    lapce.click_node(summary);
    lapce.wait_for("the section", |o| o.contains("Some hidden words."));
    lapce.click_node(summary);
    lapce.wait_for("it is folded", |o| !o.contains("Some hidden words."));
}

pub fn a_footnote_is_numbered_and_led_to() {
    let filler: String = (1..60).map(|n| format!("Line {n}.\n\n")).collect();
    let text = format!("A claim[^why].\n\n{filler}[^why]: Because of it.\n");
    let (mut lapce, outline) = preview(Fixture::new(), &text, "DocFootnote");
    assert!(outline.contains("Because of it."), "{outline}");
    let place = |outline: &str| {
        let note = find_node(outline, "Label value=\"Because of it.\"");
        note.and_then(bounds).unwrap().1
    };
    let window = 600.0;
    assert!(place(&outline) > window, "{outline}");
    lapce.click_node("Link \"[1]\"");
    lapce.wait_for("the note", |o| place(o) < window);
}

pub fn bare_addresses_are_links_and_tasks_are_ticked() {
    let text = "See https://example.invalid/a and me@example.invalid.\n\n\
                - [x] done\n- [ ] open\n";
    let (_lapce, outline) =
        preview(Fixture::new(), text, "Link \"https://example.invalid/a\"");
    assert!(
        has_node(&outline, "Link \"me@example.invalid\""),
        "{outline}"
    );
    let boxes: Vec<_> = nodes(&outline)
        .filter(|node| node.starts_with("CheckBox"))
        .map(|node| node.contains(" checked"))
        .collect();
    assert_eq!(boxes, [true, false], "{outline}");
}

pub fn a_missing_picture_is_its_text_and_a_link_with_a_line_goes_there() {
    let code: String = (1..=30).map(|n| format!("line {n}\n")).collect();
    let text = "![a missing picture](nowhere.png)\n\n[the tenth](code.txt#L10)\n";
    let (mut lapce, outline) = preview(
        Fixture::new().file("code.txt", &code),
        text,
        "Link \"the tenth\"",
    );
    assert!(outline.contains("a missing picture"), "{outline}");
    lapce.click_node("Link \"the tenth\"");
    lapce.wait_for("the line", |o| {
        has_node(o, "Tab \"code.txt\"") && o.contains("Ln 10, Col 1")
    });
}

pub fn text_is_selected_and_copied_as_it_is_read() {
    let text = "Some **bold** words.\n";
    let (mut lapce, outline) =
        preview(Fixture::new(), text, "Label value=\"Some bold words.\"");
    let (x, y, _, height) = at(&outline, "Some bold words.");
    drag(
        &mut lapce,
        (x + 1.0, y, 0.0, height),
        (x + 300.0, y, 0.0, height),
        0.0,
    );
    lapce.press_command_key("c", &[]);
    lapce.settle();
    assert_eq!(copied(&lapce), "Some bold words.");
}

//! The Markdown preview tab: opening it, what it shows, how it follows its document.

use std::time::Duration;

use crate::{
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, has_node, nodes},
    tests::{open_confirmed, with_first_tab},
};

const PREVIEW_TAB: &str = "Tab \"Preview a.md\"";
const PREVIEW: &str = "Group \"Preview a.md\"";

const DOCUMENT: &str = "\
# Title One

Some words and a [link to other](other.md) in a paragraph.

| Name | Value |
| --- | --- |
| alpha | beta |

- [x] done item
- [ ] open item
";

fn fixture() -> Fixture {
    Fixture::new()
        .file("a.md", DOCUMENT)
        .file("other.md", "# Other Title\n")
        .file("b.txt", "plain text\n")
}

/// Lets `millis` of Lapce's clock pass, for its timers.
fn pass_time(lapce: &mut Lapce, millis: u64) {
    lapce.with_headless(move |lapce| {
        lapce.app.advance_clock(Duration::from_millis(millis))
    });
    lapce.settle();
}

/// Opens a.md and its preview with the command `command`, and waits for the preview's tab.
fn open_preview(lapce: &mut Lapce, command: &str) -> String {
    open_confirmed(lapce, "a.md");
    lapce.run_command(command);
    lapce.wait_for("the preview's tab", |o| has_node(o, PREVIEW_TAB))
}

/// How many tab groups the outline has.
fn tab_groups(outline: &str) -> usize {
    count_nodes(outline, "TabList")
}

pub fn a_markdown_preview_shows_the_document() {
    let mut lapce = Lapce::start(fixture());
    open_preview(&mut lapce, "Open Markdown Preview");
    let outline = lapce.wait_for("the rendered document", |o| {
        has_node(o, "Heading \"Title One\"")
    });
    assert!(
        has_node(&outline, PREVIEW),
        "the preview is in front: {outline}"
    );
    for node in [
        "Table",
        "ColumnHeader",
        "Cell",
        "Label value=\"alpha\"",
        "Label value=\"beta\"",
        "List",
        "ListItem",
        "CheckBox",
        "Link \"link to other\"",
    ] {
        assert!(
            has_node(&outline, node),
            "no {node} in the preview: {outline}"
        );
    }
    assert_eq!(count_nodes(&outline, "CheckBox"), 2, "{outline}");
    let (.., height) = find_node(&outline, PREVIEW).and_then(bounds).unwrap();
    assert!(height > 100.0 && height < 600.0, "{outline}");
    assert_eq!(
        tab_groups(&outline),
        1,
        "in the editor's own group: {outline}"
    );
}

pub fn a_markdown_preview_follows_what_is_typed() {
    let mut lapce = Lapce::start(fixture());
    open_preview(&mut lapce, "Open Markdown Preview to the Side");
    lapce.wait_for("the rendered document", |o| {
        has_node(o, "Heading \"Title One\"")
    });

    // The focus stayed in the source: everything is replaced by what is typed.
    lapce.press_command_key("a", &[]);
    lapce.type_text("# Fresh Heading");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Heading \"Title One\"")
            && !has_node(&outline, "Heading \"Fresh Heading\""),
        "before the debounce has passed the preview is as it was: {outline}"
    );
    pass_time(&mut lapce, 200);
    let outline = lapce.wait_for("the typed heading", |o| {
        has_node(o, "Heading \"Fresh Heading\"")
    });
    assert!(
        !has_node(&outline, "Heading \"Title One\""),
        "the removed heading is gone: {outline}"
    );
    assert!(!has_node(&outline, "Table"), "{outline}");
}

pub fn a_markdown_preview_renders_diagrams_and_reports_broken_ones() {
    let document = "\
# Diagrams

```mermaid
graph TD
    A[Start] --> B[End]
```

```mermaid
this is not a diagram at all
```

![remote picture](https://example.invalid/picture.png)

![missing picture](missing.png)
";
    let mut lapce = Lapce::start(Fixture::new().file("a.md", document));
    open_preview(&mut lapce, "Open Markdown Preview");
    let outline = lapce.wait_for("the diagram and the error box", |o| {
        has_node(o, "Image \"Mermaid diagram\"") && has_node(o, "Alert")
    });
    assert_eq!(
        count_nodes(&outline, "Image \"Mermaid diagram\""),
        1,
        "{outline}"
    );
    assert_eq!(count_nodes(&outline, "Alert"), 1, "{outline}");
    // Lapce runs offline here, and the other file is not there: the alternative texts show.
    assert!(outline.contains("remote picture"), "{outline}");
    assert!(outline.contains("missing picture"), "{outline}");
}

pub fn a_link_to_a_document_shows_it_in_the_same_preview() {
    let mut lapce = Lapce::start(fixture());
    open_preview(&mut lapce, "Open Markdown Preview");
    lapce.wait_for("the link", |o| has_node(o, "Link \"link to other\""));
    lapce.click_node("Link \"link to other\"");
    let outline = lapce.wait_for("other.md in the preview", |o| {
        has_node(o, "Tab \"Preview other.md\"")
            && has_node(o, "Heading \"Other Title\"")
    });
    assert!(!has_node(&outline, PREVIEW_TAB), "{outline}");
    assert!(!has_node(&outline, "Tab \"other.md\""), "{outline}");

    lapce.click_node("Button \"Back\"");
    lapce.wait_for("a.md again", |o| {
        has_node(o, PREVIEW_TAB) && has_node(o, "Heading \"Title One\"")
    });
    lapce.click_node("Button \"Forward\"");
    lapce.wait_for("other.md again", |o| has_node(o, "Heading \"Other Title\""));
}

pub fn no_markdown_preview_opens_for_another_kind_of_file() {
    let mut lapce = Lapce::start(fixture());
    open_confirmed(&mut lapce, "b.txt");
    for command in ["Open Markdown Preview", "Open Markdown Preview to the Side"] {
        let before = lapce.snapshot();
        lapce.run_command(command);
        let outline = lapce.snapshot();
        assert!(
            !nodes(&outline).any(|node| node.starts_with("Tab \"Preview")),
            "{command}: {outline}"
        );
        assert_eq!(tab_groups(&outline), tab_groups(&before), "{command}");
    }
}

pub fn a_second_markdown_preview_of_a_file_focuses_the_first() {
    let mut lapce = Lapce::start(fixture());
    open_preview(&mut lapce, "Open Markdown Preview");
    // Back to the source, which hides the preview behind it.
    lapce.click_node("Tab \"a.md\"");
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, PREVIEW),
        "the source is in front: {outline}"
    );

    for command in ["Open Markdown Preview", "Open Markdown Preview to the Side"] {
        lapce.click_node("Tab \"a.md\"");
        lapce.settle();
        lapce.focus_editor();
        lapce.run_command(command);
        let outline =
            lapce.wait_for("the preview in front", |o| has_node(o, PREVIEW));
        assert_eq!(
            count_nodes(&outline, PREVIEW_TAB),
            1,
            "{command}: {outline}"
        );
        assert_eq!(tab_groups(&outline), 1, "{command}: {outline}");
    }
}

pub fn a_markdown_preview_to_the_side_opens_in_a_split() {
    let mut lapce = Lapce::start(fixture());
    let outline = open_preview(&mut lapce, "Open Markdown Preview to the Side");
    let outline = if has_node(&outline, "Heading \"Title One\"") {
        outline
    } else {
        lapce.wait_for("the rendered document", |o| {
            has_node(o, "Heading \"Title One\"")
        })
    };
    assert_eq!(tab_groups(&outline), 2, "{outline}");
    let x_of = |node: &str| {
        find_node(&outline, node)
            .and_then(bounds)
            .unwrap_or_else(|| panic!("no {node}: {outline}"))
            .0
    };
    assert!(
        x_of(PREVIEW_TAB) > x_of("Tab \"a.md\""),
        "the preview is right of its source: {outline}"
    );
    // The source is still shown, beside the preview, and alone in its group.
    assert!(has_node(&outline, "MultilineTextInput value="), "{outline}");
    assert_eq!(count_nodes(&outline, "Tab \"a.md\""), 1, "{outline}");

    // Asked for again, it is the same preview, in the same split.
    lapce.focus_editor();
    lapce.run_command("Open Markdown Preview to the Side");
    let outline = lapce.snapshot();
    assert_eq!(count_nodes(&outline, PREVIEW_TAB), 1, "{outline}");
    assert_eq!(tab_groups(&outline), 2, "{outline}");
}

pub fn a_markdown_preview_survives_its_source_closing() {
    let mut lapce = Lapce::start(fixture());
    open_preview(&mut lapce, "Open Markdown Preview to the Side");
    lapce.wait_for("the rendered document", |o| {
        has_node(o, "Heading \"Title One\"")
    });
    // The source's group is the active one.
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.editor_tab_child_close_active();
    });
    let outline =
        lapce.wait_for("the source's tab gone", |o| !has_node(o, "Tab \"a.md\""));
    assert!(has_node(&outline, PREVIEW_TAB), "{outline}");
    assert!(has_node(&outline, "Heading \"Title One\""), "{outline}");
    assert_eq!(tab_groups(&outline), 1, "{outline}");
}

pub fn a_markdown_preview_is_there_again_after_a_restart() {
    let mut lapce = Lapce::start(fixture());
    open_preview(&mut lapce, "Open Markdown Preview to the Side");
    lapce.wait_for("the rendered document", |o| {
        has_node(o, "Heading \"Title One\"")
    });
    let fixture = lapce.fixture.clone();
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    let outline = lapce.wait_for("the preview again, rendered", |o| {
        has_node(o, PREVIEW_TAB) && has_node(o, "Heading \"Title One\"")
    });
    assert_eq!(count_nodes(&outline, PREVIEW_TAB), 1, "{outline}");
    assert!(has_node(&outline, "Tab \"a.md\""), "{outline}");
    assert_eq!(tab_groups(&outline), 2, "{outline}");
}

pub fn a_restored_markdown_preview_of_a_deleted_file_is_empty() {
    let mut lapce = Lapce::start(fixture());
    open_preview(&mut lapce, "Open Markdown Preview to the Side");
    lapce.wait_for("the rendered document", |o| {
        has_node(o, "Heading \"Title One\"")
    });
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.editor_tab_child_close_active();
    });
    lapce.wait_for("the source's tab gone", |o| !has_node(o, "Tab \"a.md\""));
    let fixture = lapce.fixture.clone();
    drop(lapce);
    std::fs::remove_file(fixture.workspace().join("a.md")).unwrap();
    let mut lapce = Lapce::start(fixture);
    let outline =
        lapce.wait_for("the preview's tab again", |o| has_node(o, PREVIEW_TAB));
    assert!(!has_node(&outline, "Heading"), "{outline}");
    // It still works: another file opens beside it.
    open_confirmed(&mut lapce, "b.txt");
    lapce.wait_for("b.txt in a tab", |o| has_node(o, "Tab \"b.txt\""));
}

/// A document of `sections` headings, each followed by enough paragraphs to fill a screen.
fn long_document(sections: usize) -> String {
    let mut text = String::new();
    for section in 1..=sections {
        text.push_str(&format!("# Section {section}\n\n"));
        for paragraph in 1..=12 {
            text.push_str(&format!(
                "Paragraph {paragraph} of section {section}.\n\n"
            ));
        }
    }
    text
}

/// The top of the first node starting with `role_and_name`, if it is in the outline.
fn top_of(outline: &str, role_and_name: &str) -> Option<f64> {
    find_node(outline, role_and_name)
        .and_then(bounds)
        .map(|(_, y, ..)| y)
}

/// The vertical scroll offset of the editor that shows a.md.
fn source_scroll(lapce: &Lapce) -> f64 {
    use floem::reactive::SignalGet;
    crate::tests::read_first_tab(lapce, |tab| {
        let editor = tab
            .main_split
            .active_editor
            .get_untracked()
            .expect("the source's editor is the active one");
        editor.viewport().get_untracked().y0
    })
}

pub fn a_markdown_preview_scrolls_with_its_source_and_back() {
    let mut lapce = Lapce::start(Fixture::new().file("a.md", &long_document(8)));
    let outline = open_preview(&mut lapce, "Open Markdown Preview to the Side");
    let outline = if has_node(&outline, "Heading \"Section 1\"") {
        outline
    } else {
        lapce.wait_for("the rendered document", |o| {
            has_node(o, "Heading \"Section 1\"")
        })
    };
    let first_top = top_of(&outline, "Heading \"Section 1\"").unwrap();
    let (.., height) = find_node(&outline, PREVIEW).and_then(bounds).unwrap();
    assert!(
        height < 600.0,
        "the preview is as tall as its tab, not as its document: {outline}"
    );
    assert_eq!(source_scroll(&lapce), 0.0);

    // The source goes to its end, and the preview after it.
    for _ in 0..40 {
        lapce.press_key("PageDown", &[]);
    }
    lapce.settle();
    assert!(source_scroll(&lapce) > 0.0, "the source scrolled");
    let outline = lapce.wait_for("the preview at the last section", |o| {
        top_of(o, "Heading \"Section 1\"").is_none_or(|top| top < first_top - 500.0)
    });
    assert!(
        outline.contains("of section 8."),
        "the last section shows in the preview: {outline}"
    );

    // The preview is scrolled back to its start, and the source follows.
    let before = source_scroll(&lapce);
    // The preview tells its own scrolling from the user's by the time since it last scrolled
    // itself, on the real clock.
    std::thread::sleep(Duration::from_millis(400));
    lapce.scroll_into_view("Heading \"Section 1\"");
    lapce.wait_until_app("the source back at its start", move |lapce| {
        source_scroll(lapce) < before / 2.0
    });
}

pub fn a_hover_box_renders_markdown() {
    use crate::language_server::Script;
    let line = "alpha alpha alpha alpha\n";
    let answer = "Told of **alpha** in a [guide](guide.md).\n\n\
                  | Name | Kind |\n| --- | --- |\n| alpha | word |\n\n\
                  - first point\n- second point\n";
    let fixture = Fixture::new().file("a.txt", &line.repeat(6));
    let script = Script::new().hover(answer);
    let mut lapce = Lapce::start(fixture.language_server(script));
    open_confirmed(&mut lapce, "a.txt");
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server has the file", || {
        let all = fixture.server_received();
        all.iter().any(|m| m["method"] == "textDocument/didOpen")
    });
    let (x, y, ..) = lapce.node_bounds("MultilineTextInput value=");
    // The default font size and line height.
    crate::tests::move_pointer(&lapce, x + 60.0, y + 13.0 * 1.5 * 3.5);
    pass_time(&mut lapce, 1000);
    let outline = lapce.wait_for("the hover box", |o| {
        has_node(o, "Label value=\"Told of alpha in a guide.\"")
    });
    for node in [
        "Link \"guide\"",
        "Table",
        "Label value=\"word\"",
        "ListItem",
        "Label value=\"second point\"",
    ] {
        assert!(
            has_node(&outline, node),
            "no {node} in the hover box: {outline}"
        );
    }
    // The box is as wide as what it shows, within its largest width.
    let (_, _, width, height) =
        find_node(&outline, "Table").and_then(bounds).unwrap();
    assert!(width > 20.0 && width <= 600.0, "{outline}");
    assert!(height > 20.0 && height <= 300.0, "{outline}");
}

pub fn a_plugins_page_says_that_its_readme_is_not_loaded_offline() {
    let volt = "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                display-name = \"Volt\"\ndescription = \"\"\n";
    let fixture = fixture().plugin("test.volt", &[("volt.toml", volt.as_bytes())]);
    let mut lapce = Lapce::start(fixture.with_plugins());
    open_confirmed(&mut lapce, "b.txt");
    with_first_tab(&mut lapce, |tab| {
        let volt_id = rpc::plugin::VoltID {
            author: "test".to_string(),
            name: "volt".to_string(),
        };
        let open = lapce::command::InternalCommand::OpenVoltView { volt_id };
        tab.common.internal_command.send(open);
    });
    // Lapce runs offline: the README is not asked for, and the page says what it has not.
    let outline = lapce.wait_for("the page without its README", |o| {
        has_node(o, "Label value=\"The README could not be loaded\"")
    });
    assert!(has_node(&outline, "Group \"volt\""), "{outline}");
    assert!(!outline.contains("Loading README"), "{outline}");
}

pub fn an_untitled_markdown_document_has_a_preview() {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    lapce.run_command("New File");
    lapce.wait_for("the untitled file", |o| has_node(o, "Tab \"Untitled-1\""));
    // Not Markdown yet: there is nothing to tell it by.
    lapce.run_command("Open Markdown Preview");
    assert!(!lapce.snapshot().contains("Preview Untitled-1"));

    with_first_tab(&mut lapce, |tab| {
        use floem::reactive::SignalGet;
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        editor
            .doc()
            .set_language(language::language::LapceLanguage::Markdown);
    });
    lapce.type_text("# Untitled Heading");
    lapce.run_command("Open Markdown Preview to the Side");
    lapce.wait_for("the preview's tab", |o| {
        has_node(o, "Tab \"Preview Untitled-1\"")
    });
    lapce.wait_for("the rendered text", |o| {
        has_node(o, "Heading \"Untitled Heading\"")
    });
    lapce.type_text(" Two");
    pass_time(&mut lapce, 200);
    lapce.wait_for("the text typed since", |o| {
        has_node(o, "Heading \"Untitled Heading Two\"")
    });
}

const TOGGLE: &str = "Button \"Toggle Markdown Preview\"";

/// Runs the timers that are due: the preview shown on its own comes with one.
fn follow(lapce: &mut Lapce) {
    lapce.settle();
    pass_time(lapce, 1);
}

/// Opens `name` to stay, with the preview shown on its own beside it.
fn open_with_preview(lapce: &mut Lapce, name: &str) {
    lapce.click_node(&format!("Label value=\"{name}\""));
    follow(lapce);
    lapce.click_node("MultilineTextInput value=");
    lapce.run_command("Go to Location");
}

pub fn the_button_shows_and_hides_the_markdown_preview() {
    let mut lapce = Lapce::start(fixture());
    open_confirmed(&mut lapce, "b.txt");
    assert!(
        !has_node(&lapce.snapshot(), TOGGLE),
        "only Markdown has a preview"
    );
    open_confirmed(&mut lapce, "a.md");
    lapce.click_node(TOGGLE);
    let outline = lapce.wait_for("the preview's tab", |o| has_node(o, PREVIEW_TAB));
    assert_eq!(tab_groups(&outline), 2, "beside its source: {outline}");
    assert_eq!(
        count_nodes(&outline, TOGGLE),
        2,
        "in both groups: {outline}"
    );
    lapce.click_node(TOGGLE);
    let outline = lapce.wait_for("no preview", |o| !has_node(o, PREVIEW_TAB));
    assert_eq!(tab_groups(&outline), 1, "{outline}");
    assert!(has_node(&outline, "Tab \"a.md\""), "{outline}");
    // It was closed by the user, and the setting is off.
    follow(&mut lapce);
    assert!(!has_node(&lapce.snapshot(), PREVIEW_TAB));
}

pub fn the_button_of_a_markdown_preview_goes_back_to_its_source() {
    let mut lapce = Lapce::start(fixture());
    // In the group of the source, in front of it.
    open_preview(&mut lapce, "Open Markdown Preview");
    lapce.click_node(TOGGLE);
    let outline = lapce.wait_for("no preview", |o| !has_node(o, PREVIEW_TAB));
    assert!(has_node(&outline, "MultilineTextInput value="), "{outline}");

    // Without an editor of the source, one is opened.
    lapce.run_command("Open Markdown Preview to the Side");
    lapce.wait_for("the preview's tab", |o| has_node(o, PREVIEW_TAB));
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.editor_tab_child_close_active();
    });
    lapce.wait_for("the source's tab gone", |o| !has_node(o, "Tab \"a.md\""));
    lapce.click_node(TOGGLE);
    let outline = lapce.wait_for("the source again", |o| {
        has_node(o, "Tab \"a.md\"") && !has_node(o, PREVIEW_TAB)
    });
    assert_eq!(tab_groups(&outline), 1, "{outline}");
    assert!(
        has_node(&outline, "MultilineTextInput value=\"# Title One"),
        "{outline}"
    );
}

pub fn a_setting_shows_the_preview_of_the_active_markdown_file() {
    const OTHER_PREVIEW: &str = "Tab \"Preview other.md\"";
    let settings = "[editor]\nshow-markdown-preview = true\n";
    let mut lapce = Lapce::start(fixture().settings(settings));
    open_confirmed(&mut lapce, "b.txt");
    follow(&mut lapce);
    assert_eq!(tab_groups(&lapce.snapshot()), 1);

    lapce.click_node("Label value=\"a.md\"");
    follow(&mut lapce);
    let outline =
        lapce.wait_for("the preview of a.md", |o| has_node(o, PREVIEW_TAB));
    assert_eq!(tab_groups(&outline), 2, "{outline}");
    // The file stays the active one.
    let active = crate::tests::read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalGet;
        tab.main_split.active_editor.get_untracked().is_some()
    });
    assert!(active, "{outline}");
    open_with_preview(&mut lapce, "a.md");

    // One preview goes from file to file.
    open_with_preview(&mut lapce, "other.md");
    let outline =
        lapce.wait_for("the preview of other.md", |o| has_node(o, OTHER_PREVIEW));
    assert!(!has_node(&outline, PREVIEW_TAB), "{outline}");
    assert_eq!(tab_groups(&outline), 2, "{outline}");

    // What the user closes stays closed while the file is open.
    lapce.click_node(TOGGLE);
    lapce.wait_for("no preview", |o| !has_node(o, OTHER_PREVIEW));
    lapce.click_node("Tab \"a.md\"");
    follow(&mut lapce);
    lapce.wait_for("the preview of a.md again", |o| has_node(o, PREVIEW_TAB));
    lapce.click_node("Tab \"other.md\"");
    follow(&mut lapce);
    let outline = lapce.snapshot();
    assert!(!has_node(&outline, OTHER_PREVIEW), "{outline}");

    // The preview closes with its file.
    lapce.click_node("Tab \"a.md\"");
    follow(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        tab.main_split.editor_tab_child_close_active();
    });
    follow(&mut lapce);
    let outline = lapce.wait_for("a.md and its preview gone", |o| {
        !has_node(o, "Tab \"a.md\"") && !has_node(o, PREVIEW_TAB)
    });
    assert_eq!(tab_groups(&outline), 1, "{outline}");
}

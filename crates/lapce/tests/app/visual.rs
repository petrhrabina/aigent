//! What the window looks like: pictures of whole screens, compared with those in `snapshots/`.
//!
//! `task test:visual` runs these tests. They have no window: the picture is drawn by the
//! processor, in the fonts Aigent ships, so it is the same each time. A change that is meant is
//! accepted by `task test:snapshot:review`. What a test can tell by a node or one colour belongs to
//! the other tests, as each change of the looks changes these pictures.

use std::sync::Arc;

use bridge::fake_bridge::script::Stored;
use language::{
    language::LapceLanguage,
    syntax::highlight::{HighlightConfiguration, set_highlight_config},
};

use crate::{
    Test,
    agent::prompt,
    driver::{Fixture, Lapce, has_node},
    tests::open_confirmed,
    threads::{fixture, open_ready},
};

pub const ALL: &[Test] = &[
    Test::visual("visual_an_editor_dark", || an_editor(DARK)),
    Test::visual("visual_an_editor_light", || an_editor(LIGHT)),
    Test::visual("visual_a_thread_dark", || a_thread(DARK)),
    Test::visual("visual_a_thread_light", || a_thread(LIGHT)),
    Test::visual("visual_a_markdown_preview_dark", || {
        a_markdown_preview(DARK)
    }),
    Test::visual("visual_a_markdown_preview_light", || {
        a_markdown_preview(LIGHT)
    }),
    Test::visual("visual_the_changes_dark", || the_changes(DARK)),
    Test::visual("visual_the_changes_light", || the_changes(LIGHT)),
    Test::visual("visual_the_settings_dark", || the_settings(DARK)),
    Test::visual("visual_the_settings_light", || the_settings(LIGHT)),
    Test::visual("visual_the_palette_dark", || the_palette(DARK)),
    Test::visual("visual_the_palette_light", || the_palette(LIGHT)),
];

/// A theme and what the pictures with it end with.
type Theme = (&'static str, &'static str);
const DARK: Theme = ("One Dark", "dark");
const LIGHT: Theme = ("Aigent Light", "light");

const CODE: &str = "{\n  \"name\": \"aigent\",\n  \"private\": true,\n  \"numbers\": [1, 20, 300],\n  \
                    \"nested\": { \"empty\": null }\n}\n";

const DOCUMENT: &str = "\
# A title

Some *text* with **weight**, `code` and a [link](other.md).

- [x] done
- [ ] to do

| Name | Value |
| --- | ---: |
| alpha | 1 |
| beta | 20 |

> [!WARNING]
> Mind the gap.

```json
{ \"answer\": 42 }
```
";

/// Starts Aigent as each picture has it. `scene` names the picture and the folder of the project,
/// which the window shows.
fn start(fixture: Fixture, scene: &str, (theme, suffix): Theme) -> Lapce {
    let fixture = fixture
        .at_the_same_place(&format!("{scene}-{suffix}"))
        .settings(&format!(
            "[core]\ncolor-theme = \"{theme}\"\n\
             [ui]\nfont-family = \"DejaVu Sans\"\n\
             [editor]\nfont-family = \"DejaVu Sans Mono\"\n"
        ));
    let lapce = Lapce::start(fixture);
    lapce.with_app(|_| {
        let query = "(pair key: (string) @property) (string) @string (number) @constant \
                     [(true) (false) (null)] @constant.builtin";
        let grammar = tree_sitter_json::language();
        let config = HighlightConfiguration::new(grammar, query, "", "").unwrap();
        set_highlight_config(LapceLanguage::Json, Arc::new(config));
    });
    lapce
}

/// Gives the editors the place of the terminal.
fn without_the_terminal(lapce: &mut Lapce) {
    lapce.settle();
    lapce.run_command("Toggle Bottom Panel");
    lapce.wait_for("the terminal is hidden", |o| !has_node(o, "Tab \"macos\""));
}

/// Compares the window with the stored picture of `scene`.
fn looks_the_same(lapce: &mut Lapce, scene: &str, (_, suffix): Theme) {
    lapce.settle();
    let name = format!("{scene}_{suffix}.png");
    insta::assert_binary_snapshot!(&name, lapce.screenshot());
}

fn an_editor(theme: Theme) {
    let project = Fixture::new()
        .file("data.json", CODE)
        .file("src/other.txt", "other\n");
    let mut lapce = start(project, "editor", theme);
    open_confirmed(&mut lapce, "data.json");
    looks_the_same(&mut lapce, "editor", theme);
}

fn a_thread(theme: Theme) {
    let mut lapce = start(fixture(|_| Stored::default()), "thread", theme);
    open_ready(&mut lapce);
    for text in ["Some *text* with `code` and **weight**", "+edit:notes.txt"] {
        prompt(&mut lapce, text);
        lapce.wait_for("the end of the turn", |o| {
            has_node(o, "Label value=\"Ready\"")
        });
    }
    looks_the_same(&mut lapce, "thread", theme);
}

fn a_markdown_preview(theme: Theme) {
    let project = Fixture::new().file("a.md", DOCUMENT);
    let mut lapce = start(project, "markdown", theme);
    without_the_terminal(&mut lapce);
    open_confirmed(&mut lapce, "a.md");
    lapce.run_command("Open Markdown Preview");
    lapce.wait_for("the document", |o| has_node(o, "Heading \"A title\""));
    looks_the_same(&mut lapce, "markdown", theme);
}

fn the_changes(theme: Theme) {
    let project = Fixture::new()
        .file("changed.txt", "one\ntwo\nthree\n")
        .file("kept.txt", "kept\n")
        .git("main", &[("changed.txt", "one\nother\nthree\nfour\n")]);
    let mut lapce = start(project, "changes", theme);
    lapce.open_source_control();
    lapce.wait_for("the change", |o| {
        has_node(o, "ListBoxOption \"changed.txt\"")
    });
    lapce.click_node("ListBoxOption \"changed.txt\"");
    lapce.wait_for("both sides", |o| {
        has_node(o, "MultilineTextInput value=\"one\\ntwo\\n")
            && has_node(o, "MultilineTextInput value=\"one\\nother\\n")
    });
    looks_the_same(&mut lapce, "changes", theme);
}

fn the_settings(theme: Theme) {
    let mut lapce = start(Fixture::new(), "settings", theme);
    without_the_terminal(&mut lapce);
    lapce.run_command("Open Settings");
    lapce.wait_for("the settings", |o| has_node(o, "TextInput value=\"13\""));
    looks_the_same(&mut lapce, "settings", theme);
}

fn the_palette(theme: Theme) {
    let mut lapce = start(Fixture::new(), "palette", theme);
    lapce.settle();
    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    lapce.type_text("toggle");
    looks_the_same(&mut lapce, "palette", theme);
}

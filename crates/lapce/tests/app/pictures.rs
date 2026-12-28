//! What a message of the agent shows beside text: pictures and coloured code.

use std::{sync::Arc, time::Duration};

use floem::reactive::SignalGet;
use language::{
    language::LapceLanguage,
    syntax::highlight::{HighlightConfiguration, set_highlight_config},
};

use crate::{
    agent::prompt,
    colours::{count, place},
    driver::{Fixture, Lapce, bounds, has_node, logged, nodes},
    tests::Screenshot,
    threads::{fixture, open_ready},
};

/// Of a size no text has.
const PICTURE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"70\" \
                       height=\"45\"><rect width=\"70\" height=\"45\"/></svg>";

fn start(change: impl FnOnce(Fixture) -> Fixture) -> Lapce {
    let mut lapce = Lapce::start(change(fixture(|_| Default::default())));
    open_ready(&mut lapce);
    lapce
}

/// How many pictures with this name are drawn, and not told by their name alone.
fn drawn(outline: &str, name: &str) -> usize {
    let start = format!("Image \"{name}\"");
    let sizes = nodes(outline)
        .filter(|node| node.trim_start().starts_with(&start))
        .filter_map(bounds);
    sizes
        .filter(|(_, _, width, height)| (*width, *height) == (70.0, 45.0))
        .count()
}

pub fn a_picture_of_the_project_is_drawn() {
    let mut lapce = start(|fixture| fixture.file("docs/logo.svg", PICTURE));
    prompt(&mut lapce, "![A picture](docs/logo.svg)");
    // In the message and in the answer, which repeats it.
    lapce.wait_for("both pictures", |o| drawn(o, "A picture") == 2);
}

/// As when the agent shows a document it has read: its pictures are beside it.
pub fn a_picture_beside_a_file_of_the_thread_is_drawn() {
    let mut lapce = start(|fixture| {
        fixture
            .file("docs/images/logo.svg", PICTURE)
            .file("docs/a.md", "![A picture](images/logo.svg)\n")
    });
    prompt(&mut lapce, "+read:docs/a.md");
    lapce.wait_for("it is read", |o| has_node(o, "Label value=\"Ready\""));
    prompt(&mut lapce, "![A picture](images/logo.svg)");
    lapce.wait_for("both pictures", |o| drawn(o, "A picture") == 2);
}

pub fn a_picture_that_is_not_there_is_told_by_its_name() {
    let mut lapce = start(|fixture| fixture);
    prompt(&mut lapce, "![A picture](missing.png)");
    let outline = lapce.wait_for("its name", |o| {
        o.matches("Image \"A picture\"").count() == 2
    });
    assert_eq!(drawn(&outline, "A picture"), 0, "{outline}");
}

/// The address of a picture can carry out what the agent has read, so the user decides.
pub fn a_picture_from_the_web_is_loaded_when_it_is_asked_for() {
    let mut lapce = start(|fixture| fixture);
    prompt(
        &mut lapce,
        "![A picture](https://pictures.invalid/a.svg?b=c)",
    );
    let button = "Button \"Load picture from pictures.invalid: A picture\"";
    lapce.wait_for("the offer in both", |o| o.matches(button).count() == 2);
    lapce.settle();
    // Aigent is offline here, and logs each request it does not make.
    let profile = lapce.fixture.profile().to_path_buf();
    let requests = || {
        logged(&profile)
            .matches("a network request was not made")
            .count()
    };
    let before = requests();
    lapce.never(Duration::from_secs(1), "it is fetched by itself", || {
        requests() > before
    });
    lapce.click_node(button);
    let outline = lapce.wait_for("the answer to both", |o| !o.contains(button));
    assert_eq!(requests(), before + 1, "one request for both");
    assert_eq!(outline.matches("Image \"A picture\"").count(), 2);
}

/// The tag of a block is often a short name. No grammar is installed here but the one of JSON,
/// whose other name is `har`.
pub fn code_is_coloured_by_the_short_name_of_its_language() {
    let mut lapce = start(|fixture| fixture);
    lapce.with_app(|_| {
        let query = "(number) @constant";
        let grammar = tree_sitter_json::language();
        let config = HighlightConfiguration::new(grammar, query, "", "").unwrap();
        set_highlight_config(LapceLanguage::Json, Arc::new(config));
    });
    for (at, line) in ["```har [a.har] {2}", "[", "8888888888", "]", "```"]
        .into_iter()
        .enumerate()
    {
        if at > 0 {
            lapce.press_key("Enter", &["shift"]);
        }
        lapce.type_text(line);
    }
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the message", |o| {
        has_node(o, "Group \"User message\"") && has_node(o, "Label value=\"Ready\"")
    });
    let outline = lapce.snapshot();
    let image = Screenshot::take(&mut lapce);
    let constant = lapce.with_app(|app| {
        let config = app.config.get_untracked();
        let colour = config.style_color("constant").unwrap().to_rgba8();
        [colour.r, colour.g, colour.b]
    });
    let message = place(&outline, "Group \"User message\"");
    let found = count(&image, message, constant, 40);
    assert!(found > 20, "{found} pixels of {constant:?}\n{outline}");
}

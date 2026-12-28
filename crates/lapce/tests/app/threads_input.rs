//! Writing to the agent: files, commands, images, the queue and what is kept of it.

use std::{path::PathBuf, time::Duration};

use bridge::fake_bridge::script::Stored;

use floem::kurbo::Point;

use crate::{
    agent::{message, prompt, says},
    driver::{Lapce, has_node},
    tests::{drag, open_confirmed},
    threads::{fixture, open_ready, start_ready},
};

/// An image of 32×24 orange points.
pub fn png() -> Vec<u8> {
    png_of(32, 24)
}

/// An image of that many orange points.
pub fn png_of(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().expect("the header");
    let points = [230, 140, 40].repeat((width * height) as usize);
    writer.write_image_data(&points).expect("the points");
    writer.finish().expect("the end");
    bytes
}

const MESSAGE: &str = "MultilineTextInput \"Message the agent\"";

/// Drops the files on the message.
pub fn drop_on_message(lapce: &mut Lapce, paths: Vec<PathBuf>) {
    let (x, y, ..) = lapce.node_bounds(MESSAGE);
    let (window, _) = lapce.proxies().remove(0);
    lapce.with_headless(move |lapce| {
        lapce
            .app
            .drop_files(window, Point::new(x + 10.0, y + 10.0), paths);
    });
}

pub fn a_file_is_completed_and_goes_as_a_link() {
    let mut lapce = start_ready();
    lapce.type_text("see @not");
    lapce.wait_for("the file", |o| {
        has_node(o, "ListBox \"Files\"")
            && has_node(o, "ListBoxOption \"notes.txt\"")
    });
    lapce.press_key("Tab", &[]);
    lapce.settle();
    assert_eq!(message(&lapce), "see @notes.txt ");
    lapce.type_text("please");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the message", |o| {
        says(o, "User message", "see @notes.txt please")
            && has_node(o, "Label value=\"Ready\"")
    });
}

pub fn a_command_is_completed() {
    let mut lapce = start_ready();
    lapce.type_text("/con");
    lapce.wait_for("the commands", |o| {
        has_node(o, "ListBoxOption \"/context\"")
            && has_node(o, "Label value=\"Show what fills the context\"")
    });
    lapce.press_key("Escape", &[]);
    lapce.wait_for("no commands", |o| !has_node(o, "ListBox"));
    lapce.type_text("t");
    lapce.settle();
    assert_eq!(message(&lapce), "/cont");
}

pub fn messages_wait_in_the_queue() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+until:go.txt");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    prompt(&mut lapce, "second");
    prompt(&mut lapce, "third");
    lapce.wait_for("the queue", |o| {
        has_node(o, "Group \"Queued: second\"")
            && has_node(o, "Group \"Queued: third\"")
    });
    lapce.click_node("Button \"Move Up third\"");
    lapce.click_node("Button \"Edit second\"");
    lapce.wait_for("the message is written again", |o| {
        !has_node(o, "Group \"Queued: second\"")
    });
    assert_eq!(message(&lapce), "second");
    lapce.type_text(" one");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("it is back", |o| {
        has_node(o, "Group \"Queued: second one\"")
    });
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    let outline = lapce.wait_for("both answers", |o| {
        says(o, "Agent message", "You said: third")
            && says(o, "Agent message", "You said: second one")
            && !has_node(o, "Group \"Queue\"")
    });
    let at = |text: &str| outline.find(&format!("You said: {text}")).unwrap();
    assert!(at("third") < at("second one"), "the order was changed");
}

pub fn a_queued_message_is_sent_now() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+hold");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    prompt(&mut lapce, "never mind");
    lapce.wait_for("the queue", |o| has_node(o, "Group \"Queue\""));
    lapce.run_command("Agent: Send Queued Message Now");
    lapce.wait_for("the answer", |o| {
        has_node(o, "Group \"Turn ended: cancelled\"")
            && says(o, "Agent message", "You said: never mind")
    });
}

pub fn files_are_dropped_on_the_message() {
    let mut lapce = start_ready();
    let folder = lapce.fixture.workspace().to_path_buf();
    let image = lapce.fixture.profile().join("picture.png");
    std::fs::write(&image, png()).unwrap();
    drop_on_message(&mut lapce, vec![folder.join("notes.txt"), image]);
    lapce.wait_for("the image", |o| has_node(o, "Image \"Image 1\""));
    assert_eq!(message(&lapce), "@notes.txt ");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the message", |o| {
        says(o, "User message", "@notes.txt")
            && has_node(o, "Image \"Image\"")
            && !has_node(o, "Image \"Image 1\"")
    });

    // From the file explorer.
    let (x, y, _, height) = lapce.node_bounds("TreeItem \"notes.txt\"");
    // The row is wider than the panel.
    let from = (x, y, 160.0, height);
    let to = lapce.node_bounds(MESSAGE);
    drag(&mut lapce, from, to, 0.5);
    lapce.settle();
    assert_eq!(message(&lapce), "@notes.txt ");
}

pub fn the_selection_is_added_to_the_message() {
    let mut lapce = start_ready();
    open_confirmed(&mut lapce, "notes.txt");
    lapce.press_command_key("a", &[]);
    lapce.run_command("Agent: Add File or Selection");
    lapce.settle();
    assert_eq!(message(&lapce), "@notes.txt#L1 ");
    lapce.type_text("why?");
    lapce.settle();
    assert_eq!(message(&lapce), "@notes.txt#L1 why?");
}

pub fn a_draft_is_there_after_a_restart() {
    let fixture = fixture(|_| Stored::default());
    let mut lapce = Lapce::start(fixture.clone());
    open_ready(&mut lapce);
    lapce.type_text("half a thou");
    lapce.settle();
    lapce.with_headless(|lapce| lapce.app.advance_clock(Duration::from_secs(1)));
    drop(lapce);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    assert_eq!(message(&lapce), "half a thou");
    open_ready(&mut lapce);
    prompt(&mut lapce, "ght");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: half a thought")
    });
}

pub fn a_link_of_a_message_opens_its_file() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "[the notes](notes.txt:1)");
    lapce.wait_for("the answer", |o| {
        o.matches("Link \"the notes\"").count() == 2
            && has_node(o, "Label value=\"Ready\"")
    });
    lapce.settle();
    lapce.click_node("Link \"the notes\"");
    lapce.wait_for("the file", |o| has_node(o, "Tab \"notes.txt\""));

    let guide = lapce.fixture.workspace().join("guide.md");
    std::fs::write(guide, "# How to begin\n").unwrap();
    lapce.run_command("Toggle Agent Focus");
    prompt(&mut lapce, "[the guide](guide.md)");
    lapce.wait_for("the answer", |o| {
        o.matches("Link \"the guide\"").count() == 2
            && has_node(o, "Label value=\"Ready\"")
    });
    lapce.settle();
    lapce.click_node("Link \"the guide\"");
    lapce.wait_for("the document", |o| o.contains("How to begin"));
}

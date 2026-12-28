//! Writing to the agent when something is in the way: a queue that waits, an older message with
//! what was in it, a refusal, too many images.

use std::path::PathBuf;

use serde_json::Value;

use crate::{
    agent::{message, prompt, says},
    driver::{Lapce, has_node},
    layout::restarted,
    tests::read_first_tab,
    threads::{asked, open_ready, start_ready, stored},
    threads_input::{drop_on_message, png_of},
};

fn is_ready(outline: &str) -> bool {
    has_node(outline, "Label value=\"Ready\"")
}

fn answered(lapce: &mut Lapce, text: &str) -> String {
    let answer = format!("You said: {text}");
    lapce.wait_for(&answer, |o| {
        says(o, "Agent message", &answer) && is_ready(o)
    })
}

/// The texts of the messages the bridge has got.
fn prompts(lapce: &Lapce) -> Vec<String> {
    let texts = |prompt: Value| {
        let blocks = prompt["content"].as_array().unwrap().clone();
        let texts = blocks.iter().filter_map(|block| block["text"].as_str());
        texts.collect::<Vec<_>>().join("|")
    };
    asked(lapce, "prompt").into_iter().map(texts).collect()
}

/// The types of what was in the last message.
fn last_blocks(lapce: &Lapce) -> Vec<String> {
    let last = asked(lapce, "prompt").pop().unwrap();
    let blocks = last["content"].as_array().unwrap().clone();
    let types = blocks.iter().map(|block| block["type"].as_str().unwrap());
    types.map(str::to_string).collect()
}

fn image(lapce: &Lapce, name: &str, width: u32, height: u32) -> PathBuf {
    let path = lapce.fixture.profile().join(name);
    std::fs::write(&path, png_of(width, height)).unwrap();
    path
}

pub fn a_queue_waits_after_an_error() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+until:go.txt +fail");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    for text in ["one", "two", "three"] {
        prompt(&mut lapce, text);
    }
    lapce.wait_for("the queue", |o| has_node(o, "Group \"Queued: three\""));
    lapce.click_node("Button \"Remove two\"");
    lapce.click_node("Button \"Move Down one\"");
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    let outline = lapce.wait_for("the queue that waits", |o| {
        o.contains("Queue: waits for you") && has_node(o, "Group \"Error\"")
    });
    assert!(!has_node(&outline, "Group \"Queued: two\""), "{outline}");
    assert_eq!(prompts(&lapce).len(), 1);
    lapce.click_node("Button \"Send Queue\"");
    let outline = answered(&mut lapce, "one");
    assert!(!has_node(&outline, "Group \"Queue\""), "{outline}");
    assert_eq!(prompts(&lapce)[1..], ["three", "one"]);
}

pub fn a_queued_message_is_taken_back_and_left() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+until:go.txt");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    prompt(&mut lapce, "one");
    prompt(&mut lapce, "two");
    lapce.wait_for("the queue", |o| has_node(o, "Group \"Queued: two\""));
    lapce.press_key("ArrowUp", &[]);
    lapce.wait_for("the last one is written again", |o| {
        !has_node(o, "Group \"Queued: two\"")
            && o.contains("Editing a queued message")
    });
    assert_eq!(message(&lapce), "two");
    lapce.type_text(" wrong");
    lapce.press_key("Escape", &[]);
    lapce.wait_for("it is as it was", |o| has_node(o, "Group \"Queued: two\""));
    assert_eq!(message(&lapce), "");
    assert!(
        has_node(&lapce.snapshot(), "Button \"Stop\""),
        "the turn goes on"
    );
    lapce.run_command("Agent: Edit Queued Message");
    lapce.press_command_key("a", &[]);
    lapce.press_key("Backspace", &[]);
    lapce.press_key("Enter", &[]);
    lapce.wait_for("an empty one is removed", |o| {
        !o.contains("Editing a queued message")
            && !has_node(o, "Group \"Queued: two\"")
            && has_node(o, "Group \"Queued: one\"")
    });
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    answered(&mut lapce, "one");
    assert_eq!(prompts(&lapce)[1..], ["one"]);
}

pub fn a_queue_and_the_drafts_of_threads_are_there_after_a_restart() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "first");
    answered(&mut lapce, "first");
    lapce.type_text("draft of the first");
    lapce.run_command("Agent: New Thread");
    lapce.wait_for("the second", is_ready);
    prompt(&mut lapce, "+hold");
    lapce.wait_for("the turn", |o| has_node(o, "Label value=\"Working…\""));
    prompt(&mut lapce, "wait for me");
    lapce.type_text("draft of the second");
    lapce.wait_for("the queue", |o| {
        has_node(o, "Group \"Queued: wait for me\"")
    });
    lapce.with_headless(|lapce| {
        lapce.app.advance_clock(std::time::Duration::from_secs(1));
    });
    lapce.settle();

    let mut lapce = restarted(lapce, |_| {});
    lapce.wait_for("the second is offered with its queue", |o| {
        has_node(o, "Group \"Queued: wait for me\"")
            && o.contains("Queue: waits for you")
    });
    assert_eq!(message(&lapce), "draft of the second");
    open_ready(&mut lapce);
    assert_eq!(prompts(&lapce).len(), 2, "nothing is sent on its own");
    lapce.click_node("Button \"Send Queue\"");
    answered(&mut lapce, "wait for me");
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the first", |o| has_node(o, "Button \"first\""));
    lapce.click_node("Button \"first\"");
    answered(&mut lapce, "first");
    assert_eq!(message(&lapce), "draft of the first");
}

pub fn an_older_message_comes_back_with_its_file_and_image() {
    let mut lapce = start_ready();
    let picture = image(&lapce, "picture.png", 32, 24);
    drop_on_message(&mut lapce, vec![picture]);
    lapce.wait_for("the image", |o| has_node(o, "Image \"Image 1\""));
    prompt(&mut lapce, "see @notes.txt please");
    lapce.wait_for("the answer", |o| {
        o.contains("Group \"Agent message\"") && is_ready(o)
    });
    let sent = ["image", "text", "resource_link", "text"];
    assert_eq!(last_blocks(&lapce), sent);
    lapce.type_text("a draft");
    lapce.run_command("Agent: Edit Last Message");
    lapce.wait_for("the message with its image", |o| {
        has_node(o, "Group \"Editing a message\"")
            && has_node(o, "Image \"Image 1\"")
    });
    assert_eq!(message(&lapce), "see @notes.txt please");
    lapce.type_text(" now");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the new answer", |o| {
        !has_node(o, "Group \"Editing a message\"")
            && !has_node(o, "Image \"Image 1\"")
            && has_node(o, "Image \"Image\"")
            && is_ready(o)
    });
    lapce.wait_until_app("it was sent whole", move |lapce| {
        asked(lapce, "prompt").len() == 2 && last_blocks(lapce) == sent
    });
    assert_eq!(message(&lapce), "a draft");
}

pub fn a_refused_edit_loses_nothing() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "before");
    answered(&mut lapce, "before");
    prompt(&mut lapce, "+refuse:rewind +chunks:1");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "chunk 0") && is_ready(o)
    });
    lapce.click_node("Button \"Edit Message\"");
    lapce.wait_for("the edit", |o| has_node(o, "Group \"Editing a message\""));
    lapce.type_text(" and after");
    lapce.press_key("Enter", &[]);
    let outline = lapce.wait_for("why not", |o| o.contains("Claude refuses rewind"));
    assert!(says(&outline, "Agent message", "chunk 0"), "{outline}");
    assert_eq!(message(&lapce), "before and after");
    // It can be sent again.
    lapce.press_key("Enter", &[]);
    let outline = answered(&mut lapce, "before and after");
    assert!(!outline.contains("chunk 0"), "{outline}");
    assert!(!outline.contains("Claude refuses rewind"), "{outline}");
}

pub fn an_edit_that_makes_a_new_thread_goes_on_in_it() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+renew +chunks:1");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "chunk 0") && is_ready(o)
    });
    lapce.run_command("Agent: Edit Last Message");
    lapce.wait_for("the edit", |o| has_node(o, "Group \"Editing a message\""));
    lapce.press_command_key("a", &[]);
    prompt(&mut lapce, "anew");
    answered(&mut lapce, "anew");
    prompt(&mut lapce, "and on");
    answered(&mut lapce, "and on");
    let threads = stored(&lapce).threads;
    assert_eq!(threads.len(), 2);
    assert!(threads[0].archived && !threads[1].archived);
    let to: Vec<_> = asked(&lapce, "prompt")
        .into_iter()
        .map(|prompt| prompt["thread"].clone())
        .collect();
    assert_eq!(
        to,
        [&threads[0].id, &threads[1].id, &threads[1].id].map(|id| id.as_str())
    );
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("one thread in the list", |o| {
        o.matches("Button \"Archive ").count() == 1
    });
}

pub fn a_command_goes_with_its_argument() {
    let mut lapce = start_ready();
    lapce.type_text("/comp");
    lapce.wait_for("the command", |o| {
        has_node(o, "ListBoxOption \"/compact [instructions]\"")
            && !has_node(o, "ListBoxOption \"/context\"")
    });
    lapce.press_key("Enter", &[]);
    let outline = lapce.wait_for("what it takes", |o| o.contains("[instructions]"));
    assert!(!has_node(&outline, "ListBoxOption"), "{outline}");
    assert_eq!(message(&lapce), "/compact ");
    assert_eq!(prompts(&lapce), Vec::<String>::new());
    prompt(&mut lapce, "keep the tests");
    answered(&mut lapce, "/compact keep the tests");
    assert_eq!(prompts(&lapce), ["/compact keep the tests"]);
}

pub fn the_messages_of_before_come_back_with_the_arrows() {
    let mut lapce = start_ready();
    for text in ["one", "two"] {
        prompt(&mut lapce, text);
        answered(&mut lapce, text);
    }
    for (key, shown) in [
        ("ArrowUp", "two"),
        ("ArrowUp", "one"),
        ("ArrowUp", "one"),
        ("ArrowDown", "two"),
        ("ArrowDown", ""),
        ("ArrowUp", "two"),
    ] {
        lapce.press_key(key, &[]);
        lapce.settle();
        assert_eq!(message(&lapce), shown, "{key}");
    }
    prompt(&mut lapce, " more");
    answered(&mut lapce, "two more");
    // What is being written is not replaced.
    lapce.type_text("mine");
    lapce.press_key("ArrowUp", &[]);
    lapce.settle();
    assert_eq!(message(&lapce), "mine");
}

pub fn an_image_is_pasted_and_too_many_are_refused() {
    let mut lapce = start_ready();
    let picture = image(&lapce, "picture.png", 32, 24);
    let copied = picture.display().to_string();
    read_first_tab(&lapce, |_| {
        floem::Clipboard::set_contents(copied).unwrap();
    });
    lapce.press_command_key("v", &[]);
    lapce.wait_for("the image", |o| has_node(o, "Image \"Image 1\""));
    assert_eq!(message(&lapce), "", "its path is not written");
    drop_on_message(&mut lapce, vec![picture; 20]);
    let outline = lapce.wait_for("why not all", |o| {
        o.contains("A message can have 20 images at most")
    });
    assert_eq!(outline.matches("Button \"Remove Image ").count(), 20);
    lapce.scroll_into_view("Button \"Remove Image 20\"");
    lapce.click_node("Button \"Remove Image 20\"");
    lapce.wait_for("one less", |o| {
        !has_node(o, "Button \"Remove Image 20\"")
            && has_node(o, "Button \"Remove Image 19\"")
    });
    // Images alone are a message.
    lapce.press_command_key("v", &[]);
    lapce.settle();
    lapce.click_node("Button \"Send\"");
    lapce.wait_for("they are sent", |o| {
        !has_node(o, "Button \"Remove Image ") && is_ready(o)
    });
    assert_eq!(last_blocks(&lapce), ["image"; 20]);
}

pub fn a_large_image_is_made_smaller_and_a_broken_one_is_told() {
    let mut lapce = start_ready();
    let broken = lapce.fixture.profile().join("broken.png");
    std::fs::write(&broken, "this is no image").unwrap();
    drop_on_message(&mut lapce, vec![broken]);
    let outline =
        lapce.wait_for("what is wrong", |o| o.contains("The image cannot be read"));
    assert!(!has_node(&outline, "Image \"Image 1\""), "{outline}");
    let wide = image(&lapce, "wide.png", 8400, 10);
    drop_on_message(&mut lapce, vec![wide.clone()]);
    let outline = lapce.wait_for("the image", |o| has_node(o, "Image \"Image 1\""));
    assert!(!outline.contains("The image cannot be read"), "{outline}");
    lapce.press_key("Enter", &[]);
    lapce.wait_until_app("it is sent", |lapce| !asked(lapce, "prompt").is_empty());
    let sent = asked(&lapce, "prompt").pop().unwrap();
    let data = sent["content"][0]["data"].as_str().unwrap().to_string();
    // The width is in the first bytes of a PNG.
    let header = data[..32].as_bytes();
    let digit = |of: u8| {
        let digits =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        digits.iter().position(|digit| *digit == of).unwrap() as u32
    };
    let bytes: Vec<u8> = header
        .chunks(4)
        .flat_map(|of| {
            let bits = of.iter().fold(0, |bits, of| bits << 6 | digit(*of));
            [(bits >> 16) as u8, (bits >> 8) as u8, bits as u8]
        })
        .collect();
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    assert!((1..=8000).contains(&width), "{width}");
}

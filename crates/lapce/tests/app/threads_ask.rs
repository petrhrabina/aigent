//! What the agent asks: permissions, plans and questions, and how they end.

use serde_json::{Value, json};

use crate::{
    agent::{message, prompt, says},
    driver::{Lapce, has_node},
    threads::{sent, start_ready},
};

/// What the bridge was answered, the oldest first.
fn answers(lapce: &Lapce) -> Vec<Value> {
    let messages = sent(lapce).into_iter();
    messages
        .filter(|message| message.get("method").is_none())
        .map(|message| message["result"].clone())
        .collect()
}

fn is_ready(outline: &str) -> bool {
    has_node(outline, "Label value=\"Ready\"")
}

pub fn a_permission_is_refused_and_given_for_good() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+permission");
    lapce.wait_for("the question", |o| has_node(o, "Button \"No\""));
    // Enter with nothing written decides nothing.
    lapce.press_key("Enter", &[]);
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), "Button \"No\""));
    assert_eq!(answers(&lapce), Vec::<Value>::new());
    lapce.click_node("Button \"No\"");
    lapce.wait_for("the refusal", |o| {
        says(o, "Agent message", "answer: reject") && is_ready(o)
    });

    prompt(&mut lapce, "+permission");
    lapce.wait_for("the question", |o| has_node(o, "Button \"Always\""));
    lapce.click_node("Button \"Always\"");
    let outline = lapce.wait_for("the permission", |o| {
        says(o, "Agent message", "answer: allow_always") && is_ready(o)
    });
    assert!(!has_node(&outline, "Button \"Always\""), "{outline}");
    let chosen = |option: &str| json!({"outcome": "selected", "optionId": option});
    assert_eq!(answers(&lapce), [chosen("reject"), chosen("allow_always")]);
}

pub fn what_is_asked_ends_with_the_turn_that_is_stopped() {
    let mut lapce = start_ready();
    for (what, shown) in [
        ("+permission", "Button \"Always\""),
        ("+plan", "Button \"Yes, ask before edits\""),
        ("+question", "Button \"CZK\""),
    ] {
        prompt(&mut lapce, what);
        lapce.wait_for(what, |o| {
            has_node(o, shown) && has_node(o, "Label value=\"Waiting for you\"")
        });
        lapce.press_key("Escape", &[]);
        let outline = lapce.wait_for("the end of the turn", |o| {
            has_node(o, "Group \"Turn ended: cancelled\"")
                && !has_node(o, shown)
                && is_ready(o)
        });
        assert!(!has_node(&outline, "Button \"Stop\""), "{outline}");
        // The thread goes on, and the next turn hides nothing of that.
        prompt(&mut lapce, &format!("after {what}").replace('+', ""));
        let answer = format!("You said: after {}", &what[1..]);
        lapce.wait_for("the thread goes on", |o| {
            says(o, "Agent message", &answer) && is_ready(o)
        });
    }
}

pub fn a_plan_is_rejected() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+plan");
    lapce.wait_for("the plan", |o| {
        o.contains("Count the discount once.") && has_node(o, "Button \"No\"")
    });
    lapce.scroll_into_view("Button \"No\"");
    lapce.click_node("Button \"No\"");
    let outline = lapce.wait_for("the refusal", |o| {
        says(o, "Agent message", "answer: reject") && is_ready(o)
    });
    assert!(!has_node(&outline, "Button \"No\""), "{outline}");
}

pub fn several_answers_are_picked_and_changed_with_the_pointer() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+question");
    let outline = lapce.wait_for("the first question", |o| {
        has_node(o, "Button \"EUR\"") && has_node(o, "Group \"Preview\"")
    });
    assert!(outline.contains("100 Kč"), "{outline}");
    lapce.click_node("Button \"EUR\"");
    lapce.wait_for("the example of the other", |o| o.contains("4 €"));
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the second question", |o| {
        has_node(o, "Label value=\"More can be picked.\"")
    });
    for shop in ["Praha", "Brno", "Praha"] {
        lapce.click_node(&format!("Button \"{shop}\""));
        lapce.settle();
    }
    // Back to the first, whose answer can be another one.
    lapce.click_node("Button \"Currency\"");
    lapce.wait_for("the first question again", |o| {
        has_node(o, "Button \"CZK\"")
    });
    lapce.click_node("Button \"CZK\"");
    lapce.click_node("Button \"Submit\"");
    lapce.wait_for("the agent has the answers", |o| {
        !has_node(o, "Button \"Submit\"") && is_ready(o)
    });
    assert_eq!(
        answers(&lapce),
        [json!({"answers": {"Which currency?": "CZK", "Which shops?": "Brno"}})]
    );
    assert_eq!(message(&lapce), "");
}

pub fn a_question_can_be_left_without_an_answer() {
    let mut lapce = start_ready();
    prompt(&mut lapce, "+question");
    lapce.wait_for("the question", |o| has_node(o, "Button \"Submit\""));
    // Without all the answers it is not sent.
    lapce.click_node("Button \"Submit\"");
    lapce.settle();
    assert_eq!(answers(&lapce), Vec::<Value>::new());
    lapce.click_node("Button \"Cancel\"");
    let outline = lapce.wait_for("no question", |o| {
        !has_node(o, "Button \"Submit\"") && is_ready(o)
    });
    assert!(outline.contains("Not answered"), "{outline}");
}

//! What a button does is told when the pointer rests on it.

use crate::{
    driver::{Lapce, bounds, has_node, nodes},
    projects::with_projects,
    tests::{move_pointer, pass_time},
    threads,
};

/// Longer than the pointer has to rest.
const REST: u64 = 1000;

/// The labels, each as `Label value="…"`.
fn labels(outline: &str) -> Vec<String> {
    let of = |node: &str| {
        let name = node.split(" #").next()?.trim_end_matches(" disabled");
        name.starts_with("Label").then(|| name.to_string())
    };
    nodes(outline).map(str::trim_start).filter_map(of).collect()
}

/// The texts that come when the pointer rests on `x`, `y`.
fn tips_at(lapce: &mut Lapce, x: f64, y: f64) -> Vec<String> {
    // Off the button before it, where nothing has a tip.
    move_pointer(lapce, 640.0, 1.0);
    pass_time(lapce, REST);
    let before = labels(&lapce.snapshot());
    move_pointer(lapce, x, y);
    pass_time(lapce, REST);
    let mut after = labels(&lapce.snapshot());
    // One by one: a tip can say what is on the screen already.
    for label in before {
        if let Some(at) = after.iter().position(|it| *it == label) {
            after.remove(at);
        }
    }
    after
}

/// The buttons in the window that have no tip, by role and name.
fn without_tip(lapce: &mut Lapce) -> Vec<String> {
    lapce.settle();
    let outline = lapce.snapshot();
    let buttons = nodes(&outline).map(str::trim_start);
    let buttons: Vec<_> = buttons
        .filter(|node| node.starts_with("Button"))
        .filter_map(|node| {
            let (x, y, w, h) = bounds(node)?;
            let (x, y) = (x + w / 2.0, y + h / 2.0);
            let is_seen = w > 0.0 && h > 0.0 && x < 1280.0 && y < 600.0;
            is_seen.then(|| (node.to_string(), x, y))
        })
        .collect();
    assert!(buttons.len() > 10, "{outline}");
    let bare = |(name, x, y): (String, f64, f64)| {
        tips_at(lapce, x, y).is_empty().then_some(name)
    };
    buttons.into_iter().filter_map(bare).collect()
}

fn start() -> Lapce {
    let fixture = threads::fixture(|_| Default::default());
    let mut lapce = Lapce::start(with_projects(fixture));
    lapce.settle();
    lapce
}

pub fn every_button_beside_the_agent_has_one() {
    let mut lapce = start();
    lapce.run_command("Toggle Agent Focus");
    lapce.wait_for("the agent", |o| has_node(o, "Button \"Send\""));
    assert_eq!(without_tip(&mut lapce), [""; 0]);
}

pub fn every_button_of_the_workflows_has_one() {
    let mut lapce = start();
    lapce.run_command("Toggle Workflows Focus");
    lapce.wait_for("the workflows", |o| has_node(o, "Button \"Sync Board\""));
    assert_eq!(without_tip(&mut lapce), [""; 0]);
}

pub fn a_disabled_button_says_what_it_would_do() {
    let mut lapce = start();
    lapce.run_command("Toggle Agent Focus");
    lapce.wait_for("no message to send", |o| {
        has_node(o, "Button \"Send\" disabled")
    });
    let (x, y, w, h) = lapce.node_bounds("Button \"Send\"");
    let tips = tips_at(&mut lapce, x + w / 2.0, y + h / 2.0);
    assert_eq!(tips, ["Label value=\"Send the message\""]);
    move_pointer(&lapce, 640.0, 1.0);
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(!outline.contains("Send the message"), "{outline}");
}

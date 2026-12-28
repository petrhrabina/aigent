//! Whether everything can be seen, named and reached: no control of the columns is cut or covered
//! at any width, theme and scale, each has a name, and the keyboard alone gets to it.

use std::collections::BTreeSet;

use bridge::fake_bridge::script::Stored;

use crate::{
    agent::{message, prompt},
    driver::{Lapce, bounds, has_node, subtree},
    projects::with_projects,
    tests::{open_confirmed, resized_window_layout},
    threads::{self, open_ready},
    workflows::Bench,
};

/// What can be clicked or written in.
const CONTROLS: [&str; 9] = [
    "Button",
    "CheckBox",
    "DisclosureTriangle",
    "Link",
    "ListBoxOption",
    "MultilineTextInput",
    "Tab",
    "TextInput",
    "TreeItem",
];

/// A control that shows, with the part of it that shows.
struct Control {
    /// Its role and name.
    name: String,
    /// Where it is in the outline, and where the first node outside of it is.
    nodes: std::ops::Range<usize>,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    /// The whole of it.
    width: f64,
    /// It is in a row that scrolls sideways when there is no room: the tabs of the editors, and a
    /// tree, whose rows are as wide as the widest one.
    scrolls: bool,
}

fn role_of(node: &str) -> &str {
    node.split([' ', '\t']).next().unwrap_or_default()
}

/// The controls in `outline`, each cut to the views that scroll it.
fn controls(outline: &str) -> Vec<Control> {
    let lines: Vec<&str> = outline.lines().collect();
    let depth = |line: &str| line.len() - line.trim_start().len();
    let mut around: Vec<(usize, [f64; 4])> = Vec::new();
    let mut found = Vec::new();
    // The depth of the row of tabs or the tree the line is in.
    let mut sideways: Option<usize> = None;
    for (at, line) in lines.iter().enumerate() {
        let node = line.trim_start();
        around.retain(|(of, _)| *of < depth(line));
        sideways = sideways.filter(|of| *of < depth(line));
        if matches!(role_of(node), "TabList" | "Tree") {
            sideways = sideways.or(Some(depth(line)));
        }
        let Some((x, y, width, height)) = bounds(node) else {
            continue;
        };
        let clip = around
            .last()
            .map_or([0.0, 0.0, f64::MAX, f64::MAX], |of| of.1);
        let shown = [
            x.max(clip[0]),
            y.max(clip[1]),
            (x + width).min(clip[2]),
            (y + height).min(clip[3]),
        ];
        let role = role_of(node);
        if role == "ScrollView" || role == "Window" {
            around.push((depth(line), shown));
        }
        let is_seen = shown[2] - shown[0] > 0.5 && shown[3] - shown[1] > 0.5;
        if CONTROLS.contains(&role) && is_seen {
            let inside = lines[at + 1..].iter();
            let inside = inside.take_while(|of| depth(of) > depth(line)).count();
            found.push(Control {
                name: node.split(" #").next().unwrap_or(node).to_string(),
                nodes: at..at + 1 + inside,
                left: shown[0],
                top: shown[1],
                right: shown[2],
                bottom: shown[3],
                width,
                scrolls: sideways.is_some(),
            });
        }
    }
    found
}

/// The buttons of the agent's column whose text has no room to be read.
fn squeezed(outline: &str) -> Vec<String> {
    let nodes = subtree(outline, "Group \"Agent\"").unwrap_or_default();
    let is_text = |node: &str| {
        node.starts_with("Label value=\"") && !node.starts_with("Label value=\"\"")
    };
    let pairs = nodes.windows(2);
    pairs
        .filter(|pair| role_of(pair[0]) == "Button" && is_text(pair[1]))
        .filter(|pair| bounds(pair[1]).is_some_and(|(_, _, width, _)| width < 5.0))
        // The title gives way to the state of the thread and the buttons beside it.
        .filter(|pair| !pair[0].starts_with("Button \"Show Threads\""))
        .map(|pair| format!("no room: {}", pair[0]))
        .collect()
}

/// What is wrong with how the controls of `outline` lie.
fn faults(outline: &str) -> Vec<String> {
    let mut controls = controls(outline);
    // It floats over the end of the transcript.
    controls.retain(|of| of.name != "Button \"Jump to Latest\"");
    let mut faults: Vec<String> = squeezed(outline);
    for (at, one) in controls.iter().enumerate() {
        if !one.scrolls && one.right - one.left < one.width - 1.0 {
            faults.push(format!("cut: {}", one.name));
        }
        for other in &controls[at + 1..] {
            let is_inside = one.nodes.contains(&other.nodes.start);
            let width = one.right.min(other.right) - one.left.max(other.left);
            let height = one.bottom.min(other.bottom) - one.top.max(other.top);
            if !is_inside && width > 1.0 && height > 1.0 {
                faults
                    .push(format!("over each other: {} | {}", one.name, other.name));
            }
        }
    }
    faults
}

/// Controls without a name. An editor of a file has its text for one.
fn unnamed(outline: &str) -> Vec<String> {
    let nodes = outline.lines().map(str::trim_start);
    let controls = nodes.filter(|node| CONTROLS.contains(&role_of(node)));
    let is_named = |node: &str| {
        let after = &node[role_of(node).len()..];
        after.starts_with(" \"") && !after.starts_with(" \"\"")
    };
    controls
        .filter(|node| {
            !is_named(node) && !node.starts_with("MultilineTextInput value=")
        })
        .map(str::to_string)
        .collect()
}

/// A project with everything beside each other: projects with threads, files, the agent, an editor,
/// a terminal and the workflows.
fn all_columns(settings: &str) -> Lapce {
    let fixture = threads::fixture(|fixture| {
        Stored::default()
            .thread(
                fixture.workspace(),
                "here",
                "a thread with quite a long title",
            )
            .thread(fixture.workspace(), "other", "short")
    });
    let mut lapce = Lapce::start(with_projects(fixture.settings(settings)));
    open_confirmed(&mut lapce, "notes.txt");
    lapce.run_command("Toggle Workflows Visual");
    lapce.wait_for("the tasks", |o| has_node(o, "Group \"Task SHOP-13\""));
    lapce.click_node("Button \"Runs of SHOP-12\"");
    open_ready(&mut lapce);
    lapce
}

/// The states of the agent's column in which most of it shows.
fn each_state(lapce: &mut Lapce, mut check: impl FnMut(&mut Lapce, &str)) {
    check(lapce, "ready");
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the threads", |o| has_node(o, "ScrollView \"Threads\""));
    check(lapce, "the list of threads");
    lapce.press_key("Escape", &[]);
    prompt(
        lapce,
        "+todo +tool +read:a.rs +edit:notes.txt +subagent +background +chunks:1",
    );
    lapce.wait_for("the turn", |o| {
        has_node(o, "Label value=\"Ready\"")
            && has_node(o, "Group \"1 file changed\"")
    });
    lapce.run_command("Agent: Toggle Steps");
    lapce.run_command("Agent: Toggle Background Tasks");
    check(lapce, "the steps and the tasks");
    prompt(lapce, "+usage:85 +todo +permission");
    lapce.wait_for("the question", |o| has_node(o, "Button \"Always\""));
    prompt(
        lapce,
        "a message that waits in the queue and is longer than a line",
    );
    lapce.wait_for("the queue", |o| has_node(o, "Group \"Queue\""));
    check(lapce, "a permission, the plan and the queue");
}

fn lies_well(settings: &str, scale: f64) {
    let mut lapce = all_columns(settings);
    each_state(&mut lapce, |lapce, state| {
        for (width, height) in [(1600, 900), (1280, 700), (1000, 700), (800, 600)] {
            let size = |of: u32| (f64::from(of) * scale) as u32;
            resized_window_layout(lapce, size(width), size(height));
            let outline = lapce.snapshot();
            let faults = faults(&outline);
            assert!(
                faults.is_empty(),
                "{state} in {width}x{height}: {faults:#?}\n{outline}"
            );
        }
        resized_window_layout(lapce, size_of(1280, scale), size_of(700, scale));
    });
}

fn size_of(of: u32, scale: f64) -> u32 {
    (f64::from(of) * scale) as u32
}

pub fn nothing_is_cut_or_covered_at_any_width() {
    lies_well("", 1.0);
}

pub fn nothing_is_cut_or_covered_in_a_light_theme_with_larger_text() {
    lies_well(
        "[core]\ncolor-theme = \"Aigent Light\"\n[ui]\nfont-size = 20\n",
        1.3,
    );
}

pub fn every_control_has_a_name() {
    let mut lapce = all_columns("");
    let mut without = BTreeSet::new();
    each_state(&mut lapce, |lapce, _| {
        without.extend(unnamed(&lapce.snapshot()));
    });
    assert!(without.is_empty(), "{without:#?}");
}

/// What has the keyboard focus, by its role and name.
fn focused(lapce: &mut Lapce) -> String {
    let outline = lapce.snapshot();
    let node = outline.lines().find(|line| line.contains(" focused"));
    let node = node.unwrap_or_else(|| panic!("nothing has the focus: {outline}"));
    name_of(node.trim_start()).to_string()
}

/// The role and the name of a node, without its states.
fn name_of(node: &str) -> &str {
    match node.match_indices('"').nth(1) {
        Some((end, _)) => &node[..=end],
        None => node,
    }
}

/// Presses Tab until `node` has the focus.
fn tab_to(lapce: &mut Lapce, node: &str) {
    for _ in 0..100 {
        if focused(lapce).starts_with(node) {
            return;
        }
        lapce.press_key("Tab", &[]);
        lapce.settle();
    }
    panic!("Tab does not get to {node}:\n{}", lapce.snapshot());
}

/// All that Tab goes to from what has the focus, until it is there again.
fn tab_stops(lapce: &mut Lapce) -> BTreeSet<String> {
    let first = focused(lapce);
    let mut stops = BTreeSet::from([first.clone()]);
    for _ in 0..100 {
        lapce.press_key("Tab", &[]);
        lapce.settle();
        let stop = focused(lapce);
        if stop == first {
            return stops;
        }
        stops.insert(stop);
    }
    panic!("Tab does not come back to {first}: {stops:#?}");
}

/// The enabled buttons inside of `group`.
fn buttons_of(outline: &str, group: &str) -> BTreeSet<String> {
    let nodes = subtree(outline, group).expect("the group");
    nodes
        .into_iter()
        .filter(|node| role_of(node) == "Button")
        .filter(|node| !node.contains(" disabled") && !node.contains(" offscreen"))
        .map(|node| name_of(node).to_string())
        .collect()
}

pub fn tab_reaches_every_button_of_the_agent_and_of_the_workflows() {
    let mut lapce = all_columns("");
    resized_window_layout(&mut lapce, 1600, 1200);
    prompt(&mut lapce, "+todo +permission");
    lapce.wait_for("the question", |o| has_node(o, "Button \"Always\""));
    prompt(&mut lapce, "one that waits");
    lapce.wait_for("the queue", |o| has_node(o, "Group \"Queue\""));
    for (group, input) in [
        (
            "Group \"Agent\"",
            "MultilineTextInput \"Message the agent\"",
        ),
        ("Group \"Workflows\"", "TextInput \"Filter tasks\""),
    ] {
        lapce.click_node(input);
        lapce.settle();
        let stops = tab_stops(&mut lapce);
        let buttons = buttons_of(&lapce.snapshot(), group);
        assert!(buttons.len() > 10, "{buttons:#?}");
        let missed: Vec<_> = buttons.difference(&stops).collect();
        assert!(missed.is_empty(), "{group}: {missed:#?}");
    }
}

pub fn threads_are_switched_and_answered_with_keys_alone() {
    let mut lapce = all_columns("");
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the threads", |o| has_node(o, "Button \"short\""));
    tab_to(&mut lapce, "Button \"short\"");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the thread", |o| {
        has_node(o, "Label value=\"You said: short\"")
            && !has_node(o, "ScrollView \"Threads\"")
    });
    // What is written goes to the message, wherever Tab was.
    tab_to(&mut lapce, "Button \"Mode: ");
    lapce.type_keys("+permission");
    lapce.settle();
    assert_eq!(message(&lapce), "+permission");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the question", |o| has_node(o, "Button \"No\""));
    tab_to(&mut lapce, "Button \"No\"");
    lapce.press_key(" ", &[]);
    lapce.wait_for("the refusal", |o| {
        has_node(o, "Label value=\"answer: reject\"")
    });
    lapce.type_keys("go on");
    lapce.settle();
    assert_eq!(message(&lapce), "go on");

    // From a button of the column to the terminal and to the editor.
    tab_to(&mut lapce, "Button \"Mode: ");
    lapce.run_command("Toggle Terminal Focus");
    assert!(focused(&mut lapce).starts_with("Terminal"));
    lapce.run_command("Toggle Agent Focus");
    tab_to(&mut lapce, "Button \"Mode: ");
    lapce.run_command("Toggle Agent Visual");
    assert!(focused(&mut lapce).starts_with("MultilineTextInput value"));
    lapce.type_text("mine ");
    lapce.settle();
    let text = lapce.document_text("notes.txt").unwrap();
    assert!(text.contains("mine "), "{text}");
    assert!(focused(&mut lapce).starts_with("MultilineTextInput"));
    assert_eq!(message(&lapce), "go on");
}

pub fn a_run_is_started_and_stopped_with_keys_alone() {
    let mut bench = Bench::start();
    for button in [
        "Button \"Runs of SHOP-12\"",
        "Button \"Start a workflow for SHOP-12\"",
        "Button \"Effort High\"",
        "Button \"Start the workflow\"",
        "Button \"Start the Run\"",
    ] {
        tab_to(&mut bench.lapce, button);
        bench.lapce.press_key("Enter", &[]);
        bench.lapce.settle();
    }
    let stop = "Button \"Stop Review of SHOP-12\"";
    bench.lapce.wait_for("the run", |o| has_node(o, stop));
    assert_eq!(bench.asked("workflow/start")[0]["effort"], "high");
    bench.lapce.run_command("Toggle Workflows Focus");
    bench.lapce.run_command("Toggle Workflows Focus");
    for button in [stop, "Button \"Stop the Run\""] {
        tab_to(&mut bench.lapce, button);
        bench.lapce.press_key("Enter", &[]);
        bench.lapce.settle();
    }
    bench
        .lapce
        .wait_for("its end", |o| !has_node(o, "Group \"Running now\""));
}

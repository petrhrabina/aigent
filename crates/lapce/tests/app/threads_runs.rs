//! What a turn leaves in the transcript, the bars over the message, and a bridge that crashes.

use bridge::fake_bridge::script::{REWRITTEN, Stored};
use floem::reactive::SignalGet;
use serde_json::Value;

use crate::{
    agent::{message, prompt, says},
    driver::{Lapce, bounds, count_nodes, find_node, has_node, nodes, subtree},
    layout::restarted,
    tests::{drag, open_confirmed, read_first_tab, turn_wheel},
    threads::{asked, diffs, fixture, open_ready, start_ready},
};

fn is_ready(outline: &str) -> bool {
    has_node(outline, "Label value=\"Ready\"")
}

/// Sends `text` and waits until the turn has ended.
fn run(lapce: &mut Lapce, text: &str) -> String {
    let before = asked(lapce, "prompt").len();
    prompt(lapce, text);
    lapce.wait_until_app("the message is sent", move |lapce| {
        asked(lapce, "prompt").len() > before
    });
    lapce.wait_for("the end of the turn", |o| {
        is_ready(o) && !has_node(o, "Button \"Stop\"")
    })
}

fn copied(lapce: &Lapce) -> String {
    read_first_tab(lapce, |_| floem::Clipboard::get_contents()).unwrap_or_default()
}

pub fn a_failed_command_and_a_long_output_are_opened() {
    let mut lapce = start_ready();
    run(&mut lapce, "+tool_fail +output:600 +chunks:1");
    lapce.click_node("Button \"2 steps\"");
    let outline = lapce.wait_for("the commands", |o| {
        has_node(o, "Group \"npm test (failed)\"")
            && has_node(o, "Group \"seq (completed)\"")
    });
    let failed = subtree(&outline, "Group \"npm test (failed)\"").unwrap();
    assert!(
        failed.iter().any(|node| node.contains("\"Failed\"")),
        "a mark says so: {outline}"
    );
    lapce.scroll_into_view("Button \"seq\"");
    lapce.click_node("Button \"seq\"");
    let outline = lapce.wait_for("the output", |o| o.contains("line 600"));
    assert!(outline.contains("… 100 earlier lines"), "{outline}");
    assert!(!outline.contains("line 100\\n"), "{outline}");
    assert!(!outline.contains("[31m"), "a colour is no text: {outline}");
    lapce.click_node("Button \"seq\"");
    lapce.wait_for("it is closed", |o| !o.contains("line 600"));
}

pub fn a_long_change_is_closed_and_its_diff_opened() {
    let old = "fn a() {}\nfn b() {}\n";
    let mut lapce = Lapce::start(
        fixture(|_| Stored::default())
            .file("a.rs", old)
            .file("b.rs", "fn c() {}\n")
            .git("main", &[]),
    );
    open_ready(&mut lapce);
    let outline = run(&mut lapce, "+rewrite:a.rs +edit:b.rs +edit:b.rs +chunks:1");
    assert!(has_node(&outline, "Group \"2 files changed\""), "{outline}");
    assert!(!has_node(&outline, "Group \"Diff\""), "{outline}");
    lapce.click_node("Button \"3 steps\"");
    lapce.wait_for("the edits", |o| has_node(o, "Group \"Rewrite "));
    lapce.scroll_into_view("Group \"Rewrite ");
    let outline = lapce.snapshot();
    let rewrite = subtree(&outline, "Group \"Rewrite ").unwrap();
    let counts = format!("Label value=\"+{REWRITTEN}\"");
    assert!(
        rewrite.iter().any(|node| node.starts_with(&counts)),
        "{outline}"
    );
    assert!(
        !rewrite.iter().any(|node| node.contains("Group \"Diff\"")),
        "a long one is closed: {outline}"
    );
    lapce.click_node("Button \"Rewrite ");
    lapce.wait_for("some of its lines", |o| {
        // Two were removed.
        o.contains(&format!("… {} more lines", REWRITTEN + 2 - 200))
    });

    lapce.click_node("Button \"Jump to Latest\"");
    lapce.wait_for("the end", |o| has_node(o, "Button \"Changes of a.rs\""));
    lapce.click_node("Button \"Changes of a.rs\"");
    let new: String = (1..=REWRITTEN).map(|n| format!("new {n}\n")).collect();
    let whole = [old.to_string(), new];
    let shown = whole.clone();
    lapce.wait_until_app("the diff", move |lapce| diffs(lapce) == [shown.clone()]);

    // The texts are not kept: it is the file and the last commit then, which is the same here.
    let mut lapce = restarted(lapce, |_| {});
    lapce.wait_for("the tab of the diff", |o| {
        has_node(o, "Tab \"a.rs (Diff)\"")
    });
    lapce.wait_until_app("the diff again", move |lapce| {
        diffs(lapce) == [whole.clone()]
    });
}

pub fn a_changed_file_is_opened_from_the_summary() {
    let mut lapce = Lapce::start(
        fixture(|_| Stored::default()).file("dir/a.rs", "fn a() {}\nfn b() {}\n"),
    );
    open_ready(&mut lapce);
    run(&mut lapce, "+edit:dir/a.rs +chunks:1");
    lapce.click_node("Button \"Open dir/a.rs\"");
    lapce.wait_for("the file", |o| has_node(o, "Tab \"a.rs\""));
}

pub fn the_bars_lead_to_what_runs_and_stop_it() {
    let mut lapce = start_ready();
    run(&mut lapce, "+pairs:30 +background +chunks:1");
    run(&mut lapce, "+pairs:30 +subagent +chunks:1");
    lapce.click_node("Button \"Background: 1 command\"");
    let outline =
        lapce.wait_for("the list", |o| has_node(o, "Button \"Show npm run dev\""));
    assert!(!has_node(&outline, "Button \"npm run dev\""), "{outline}");
    lapce.click_node("Button \"Show npm run dev\"");
    lapce.wait_for("it in the transcript", |o| {
        let transcript = find_node(o, "ScrollView \"Transcript\"").and_then(bounds);
        let task = find_node(o, "Button \"npm run dev\"").and_then(bounds);
        transcript.zip(task).is_some_and(|(all, task)| {
            task.1 >= all.1 && task.1 + task.3 <= all.1 + all.3
        })
    });

    // A refusal is told and can be put away.
    run(&mut lapce, "+refuse:stopTask +chunks:1");
    lapce.click_node("Button \"Stop npm run dev\"");
    let outline = lapce.wait_for("why not", |o| {
        has_node(o, "Group \"Notice\"") && o.contains("Claude refuses stopTask")
    });
    assert!(has_node(&outline, "Button \"Background: 1"), "{outline}");
    lapce.click_node("Button \"Dismiss\"");
    lapce.wait_for("no notice", |o| !has_node(o, "Group \"Notice\""));
    lapce.click_node("Button \"Stop npm run dev\"");
    lapce.wait_for("nothing runs", |o| !has_node(o, "Button \"Background: "));
}

pub fn a_subagent_reports_once() {
    let mut lapce = start_ready();
    let outline = run(&mut lapce, "+subagent +chunks:1");
    assert!(!outline.contains("I look at the style"), "{outline}");
    lapce.click_node("Button \"1 step\"");
    lapce.wait_for("the subagent", |o| {
        has_node(o, "Group \"Check the style (completed)\"")
    });
    lapce.click_node("Button \"Check the style\"");
    let outline = lapce.wait_for("what it did", |o| {
        has_node(o, "Group \"npm run lint (completed)\"")
    });
    let said = "Label value=\"I look at the style\"";
    assert_eq!(count_nodes(&outline, said), 1, "{outline}");
    assert!(!outline.contains("Look at the style of all"), "{outline}");
    lapce.click_node("Button \"Prompt\"");
    lapce.wait_for("its prompt", |o| {
        o.contains("Look at the style of all files")
    });
}

pub fn messages_are_copied_as_markdown() {
    let mut lapce = start_ready();
    run(&mut lapce, "a **bold** [link](notes.txt)");
    lapce.click_node("Button \"Copy Your Message\"");
    lapce.settle();
    assert_eq!(copied(&lapce), "a **bold** [link](notes.txt)");
    lapce.click_node("Button \"Copy Message\"");
    lapce.settle();
    assert_eq!(copied(&lapce), "You said: a **bold** [link](notes.txt)");
    run(&mut lapce, "+chunks:1 +tool +chunks:2");
    lapce.click_node("Button \"Copy Whole Answer\"");
    lapce.settle();
    assert_eq!(copied(&lapce), "chunk 0\n\nchunk 0chunk 1");
}

/// The first question that shows, with its place.
fn first_shown(lapce: &mut Lapce) -> (String, f64) {
    let outline = lapce.snapshot();
    let (_, top, ..) = lapce.node_bounds("ScrollView \"Transcript\"");
    let mut shown = nodes(&outline)
        .filter(|node| node.starts_with("Label value=\"Question "))
        .filter_map(|node| Some((node.split('"').nth(1)?, bounds(node)?.1)))
        .filter(|(_, y)| *y >= top)
        .map(|(name, y)| (name.to_string(), y));
    shown.next().expect("a question")
}

pub fn the_place_in_a_long_thread_stays() {
    let mut lapce = start_ready();
    run(&mut lapce, "+pairs:200");
    prompt(&mut lapce, "+until:go.txt +chunks:3");
    lapce.wait_for("the turn", |o| has_node(o, "Button \"Stop\""));
    let (x, y, width, height) = lapce.node_bounds("ScrollView \"Transcript\"");
    for _ in 0..5 {
        turn_wheel(&lapce, x + width / 2.0, y + height / 2.0, 0.0, 400.0);
        lapce.settle();
    }
    let place = first_shown(&mut lapce);
    assert!(place.0 != "Question 199", "{place:?}");

    // What comes at the end moves nothing.
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    lapce.wait_for("the end of the turn", is_ready);
    assert_eq!(first_shown(&mut lapce), place);

    lapce.run_command("Agent: New Thread");
    lapce.wait_for("a new thread", |o| {
        is_ready(o) && !o.contains("Label value=\"Question ")
    });
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the first", |o| has_node(o, "Button \"+pairs:200\""));
    lapce.click_node("Button \"+pairs:200\"");
    lapce.wait_for("its place", |o| o.contains("Label value=\"Question "));
    lapce.settle();
    assert_eq!(first_shown(&mut lapce), place);

    lapce.click_node("Button \"Jump to Latest\"");
    lapce.wait_for("the end", |o| {
        o.contains("chunk 2") && !has_node(o, "Button \"Jump to Latest\"")
    });
}

/// Lets the bridge exit and waits until the thread says so.
fn crash(lapce: &mut Lapce, when: &str) -> String {
    std::fs::write(lapce.fixture.workspace().join("die.txt"), "").unwrap();
    let outline = lapce.wait_for(when, |o| {
        has_node(o, "Label value=\"Stopped\"")
            && o.contains("Send a message to go on.")
    });
    std::fs::remove_file(lapce.fixture.workspace().join("die.txt")).unwrap();
    outline
}

pub fn a_crash_is_survived_in_every_state() {
    let mut lapce = start_ready();
    run(&mut lapce, "+exit_when:die.txt idle +chunks:1");
    crash(&mut lapce, "idle");
    for (what, shown) in [
        ("+hold", "Label value=\"Working…\""),
        ("+permission", "Button \"Always\""),
        ("+question", "Button \"CZK\""),
        ("+plan", "Button \"Yes, ask before edits\""),
    ] {
        prompt(&mut lapce, &format!("+exit_when:die.txt {what}"));
        lapce.wait_for(what, |o| has_node(o, shown));
        let outline = crash(&mut lapce, what);
        assert!(!has_node(&outline, shown), "{what}: {outline}");
        assert!(!has_node(&outline, "Button \"Stop\""), "{what}: {outline}");
    }
    run(&mut lapce, "are you there?");
    lapce.wait_for("the thread goes on", |o| {
        says(o, "Agent message", "You said: are you there?")
    });
}

pub fn a_crash_while_a_thread_is_loaded_can_be_tried_again() {
    let mut lapce = Lapce::start(fixture(|fixture| Stored {
        exit_on: vec!["load".to_string()],
        ..Stored::default().thread(fixture.workspace(), "old", "an old question")
    }));
    lapce.settle();
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the thread", |o| has_node(o, "Button \"an old question\""));
    lapce.click_node("Button \"an old question\"");
    lapce.wait_for("why it did not work", |o| has_node(o, "Button \"Retry\""));
    lapce.click_node("Button \"Retry\"");
    lapce.wait_for("the history", |o| {
        says(o, "Agent message", "You said: an old question") && is_ready(o)
    });
}

pub fn the_use_of_the_context_and_of_each_account_is_told() {
    let mut lapce = start_ready();
    for (percent, used) in [(80, "160,000"), (100, "200,000")] {
        let outline = run(&mut lapce, &format!("+usage:{percent}"));
        let told = format!("Context: {used} / 200,000 tokens ({percent}%)");
        let bar = format!("ProgressIndicator \"{told}\"");
        assert!(has_node(&outline, &bar), "{outline}");
        lapce.scroll_into_view(&bar);
    }
    for (account, shown) in [
        ("Claude Work", "50%, 1246.86 / 2500 USD, resets in "),
        ("API Key", ""),
    ] {
        lapce.run_command("Agent: New Thread With Account");
        lapce.wait_for("the accounts", |o| has_node(o, "ListBoxOption \"API Key\""));
        lapce.click_node(&format!("ListBoxOption \"{account}\""));
        lapce.wait_for("a thread of it", |o| {
            has_node(o, &format!("Label value=\"{account}\""))
                && is_ready(o)
                && (shown.is_empty() || o.contains(shown))
        });
    }
    let outline = run(&mut lapce, "+cost:42");
    assert!(has_node(&outline, "Label value=\"$0.42\""), "{outline}");
    assert!(
        !has_node(&outline, "ProgressIndicator \"Monthly"),
        "{outline}"
    );
    assert!(
        !has_node(&outline, "ProgressIndicator \"Weekly"),
        "{outline}"
    );
}

const REFUSED: &str =
    "What the thread runs with was not changed: Claude refuses configure";

pub fn a_refused_mode_is_told_and_the_old_one_stays() {
    let mut lapce = start_ready();
    run(&mut lapce, "+refuse:configure +chunks:1");
    lapce.click_node("Button \"Mode: Ask\"");
    lapce.wait_for("the modes", |o| has_node(o, "ListBoxOption \"Plan\""));
    lapce.click_node("ListBoxOption \"Plan\"");
    lapce.wait_for("why not", |o| {
        says(o, "Error", REFUSED) && has_node(o, "Button \"Mode: Ask\"")
    });
    lapce.click_node("Button \"Mode: Ask\"");
    lapce.wait_for("the modes", |o| has_node(o, "ListBoxOption \"Plan\""));
    lapce.click_node("ListBoxOption \"Auto\"");
    let outline =
        lapce.wait_for("the mode", |o| has_node(o, "Button \"Mode: Auto\""));
    assert!(
        says(&outline, "Error", REFUSED),
        "it stays in the thread: {outline}"
    );
}

pub fn a_title_is_left_or_refused() {
    let mut lapce = start_ready();
    run(&mut lapce, "a name");
    run(&mut lapce, "+refuse:rename +chunks:1");
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the list", |o| has_node(o, "Button \"Rename a name\""));
    lapce.click_node("Button \"Rename a name\"");
    lapce.settle();
    lapce.type_text(" that is not kept");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_eq!(asked(&lapce, "rename").len(), 0);
    lapce.click_node("Button \"Rename a name\"");
    lapce.settle();
    lapce.type_text(" again");
    lapce.press_key("Enter", &[]);
    let outline = lapce.wait_for("why not", |o| o.contains("Claude refuses rename"));
    assert!(has_node(&outline, "Group \"a name (idle)\""), "{outline}");
}

pub fn picking_a_thread_or_an_account_starts_nothing_else() {
    let mut lapce = Lapce::start(fixture(|fixture| {
        Stored::default().thread(fixture.workspace(), "old", "an old question")
    }));
    lapce.settle();
    let started = |lapce: &Lapce| asked(lapce, "new").len();
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the thread", |o| has_node(o, "Button \"an old question\""));
    lapce.click_node("Button \"an old question\"");
    lapce.wait_for("the history", |o| {
        says(o, "User message", "an old question") && is_ready(o)
    });
    assert_eq!(started(&lapce), 0, "the thread before it was not used");

    lapce.run_command("Agent: New Thread With Account");
    lapce.wait_for("the accounts", |o| has_node(o, "ListBoxOption \"API Key\""));
    lapce.click_node("ListBoxOption \"API Key\"");
    lapce.wait_for("a new thread", |o| {
        !says(o, "User message", "an old question") && is_ready(o)
    });
    assert_eq!(started(&lapce), 1);
    // The list that is closed again leaves the thread as it was.
    lapce.run_command("Agent: Show Threads");
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_eq!(started(&lapce), 1);
    prompt(&mut lapce, "hello");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: hello") && is_ready(o)
    });
}

pub fn commands_are_not_known_before_an_agent_has_run() {
    let mut lapce = Lapce::start(fixture(|fixture| {
        Stored::default().thread(fixture.workspace(), "old", "an old question")
    }));
    lapce.settle();
    lapce.run_command("Agent: Show Threads");
    lapce.wait_for("the thread", |o| has_node(o, "Button \"an old question\""));
    lapce.click_node("Button \"an old question\"");
    lapce.wait_for("the history", is_ready);
    let new = asked(&lapce, "new");
    assert_eq!(new, Vec::<Value>::new(), "reading starts no agent");
    lapce.type_text("/");
    lapce.wait_for("that they are not known", |o| {
        o.contains("The commands are known once the agent runs.")
            && !has_node(o, "ListBoxOption")
    });
    lapce.type_text("x");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the message goes anyway", |o| {
        says(o, "Agent message", "You said: /x") && is_ready(o)
    });
    lapce.type_text("/");
    lapce.wait_for("the commands", |o| {
        has_node(o, "ListBoxOption \"/context\"")
    });
    let shown = read_first_tab(&lapce, |tab| {
        tab.agent.panel.active.get_untracked().phase.get_untracked()
    });
    assert_eq!(shown, agent_ui::ThreadPhase::Open);
}

pub fn an_edited_file_that_is_open_and_changed_is_not_lost() {
    let mut lapce = Lapce::start(
        fixture(|_| Stored::default()).file("a.rs", "fn a() {}\nfn b() {}\n"),
    );
    lapce.settle();
    open_confirmed(&mut lapce, "a.rs");
    lapce.focus_editor();
    lapce.type_text("mine ");
    lapce.settle();
    let mine = lapce.document_text("a.rs").unwrap();
    assert!(mine.contains("mine "));
    open_ready(&mut lapce);
    run(&mut lapce, "+edit:a.rs +chunks:1");
    lapce.settle();
    assert_eq!(lapce.document_text("a.rs").unwrap(), mine);
}

pub fn text_is_selected_in_a_long_thread_and_copied() {
    let mut lapce = start_ready();
    run(&mut lapce, "+pairs:100");
    let (x, y, width, height) = lapce.node_bounds("ScrollView \"Transcript\"");
    let wheel = |lapce: &mut Lapce, lines: f32| {
        turn_wheel(lapce, x + width / 2.0, y + height / 2.0, 0.0, lines);
        lapce.settle();
    };
    wheel(&mut lapce, 40.0);
    let outline = lapce.snapshot();
    let answer = nodes(&outline)
        .filter(|node| node.starts_with("Label value=\"Answer "))
        .find(|node| bounds(node).is_some_and(|(_, top, ..)| top > y + 60.0))
        .expect("an answer");
    let text = answer.split('"').nth(1).unwrap().to_string();
    let (left, top, _, high) = bounds(answer).unwrap();
    // From before its first letter to after its last one.
    drag(
        &mut lapce,
        (left + 1.0, top, 0.0, high),
        (left + 150.0, top, 0.0, high),
        0.0,
    );
    lapce.press_command_key("c", &[]);
    lapce.settle();
    assert_eq!(copied(&lapce), text);

    // It is still selected after it was scrolled away for a while.
    read_first_tab(&lapce, |_| {
        floem::Clipboard::set_contents("before".to_string()).unwrap();
    });
    wheel(&mut lapce, 12.0);
    wheel(&mut lapce, -12.0);
    lapce.press_command_key("c", &[]);
    lapce.settle();
    assert_eq!(copied(&lapce), text);
    // What is written goes to the message.
    lapce.type_text("and on");
    lapce.settle();
    assert_eq!(message(&lapce), "and on");
}

//! How a run is shown: folded turns, one-line tool calls, subagents, the bars over the message
//! and what the agent asks.

use super::*;

fn call(id: &str, kind: &str, title: &str, more: Value) -> Value {
    let mut call = json!({
        "sessionUpdate": "tool_call", "toolCallId": id, "title": title,
        "kind": kind, "status": "in_progress",
    });
    for (name, value) in more.as_object().unwrap() {
        call[name] = value.clone();
    }
    call
}

fn command(id: &str, title: &str) -> Value {
    call(
        id,
        "execute",
        title,
        json!({"rawInput": {"command": title}}),
    )
}

fn ended(id: &str, status: &str, text: &str) -> Value {
    json!({
        "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status,
        "content": [{"type": "content", "content": {"type": "text", "text": text}}],
    })
}

impl Panel {
    fn is_expanded(&self, name: &str) -> Option<bool> {
        self.one(Role::Button, name).1.is_expanded()
    }

    fn top(&self, role: Role, name: &str) -> f64 {
        self.view_of(role, name).visual_rect_no_clip().y0
    }

    /// Runs a turn with `steps` commands and an answer.
    fn turn(&mut self, name: &str, steps: usize) {
        assert!(self.data.send(&format!("ask {name}")));
        for step in 0..steps {
            let id = format!("{name}-{step}");
            self.update(command(&id, &format!("run {id}")));
            self.update(ended(&id, "completed", "ok"));
        }
        self.update(message(&format!("answer {name}")));
        self.finish("end_turn");
    }
}

#[test]
fn a_finished_turn_folds_and_opens_by_click_and_key() {
    let mut panel = Panel::running();
    panel.update(message("I will look"));
    panel.update(command("c", "ls"));
    panel.update(ended("c", "completed", "a"));
    panel.update(message("the answer"));
    panel.settle();
    assert!(panel.has(Role::Label, "I will look"), "it still runs");
    assert!(!panel.has(Role::Button, "2 steps"));

    panel.finish("end_turn");
    assert!(panel.has(Role::Label, "hello"));
    assert!(panel.has(Role::Label, "the answer"));
    assert!(!panel.has(Role::Label, "I will look"));
    assert_eq!(panel.is_expanded("2 steps"), Some(false));

    panel.click(Role::Button, "2 steps");
    assert!(panel.has(Role::Label, "I will look"));
    assert!(panel.has(Role::Group, "ls (completed)"));
    assert_eq!(panel.is_expanded("2 steps"), Some(true));

    panel.view_of(Role::Button, "2 steps").request_focus();
    panel.settle();
    panel.press(NamedKey::Enter, Code::Enter, Modifiers::empty());
    assert!(!panel.has(Role::Label, "I will look"), "closed by the key");
    panel.data.toggle_steps();
    panel.settle();
    assert!(
        panel.has(Role::Label, "I will look"),
        "opened by the command"
    );

    // Another thread has its own, and this one keeps its.
    panel.data.new_thread();
    panel.settle();
    assert!(!panel.has(Role::Button, "2 steps"));
    panel.data.open_thread(Path::new(CWD), &THREAD.into());
    panel.settle();
    assert!(panel.has(Role::Label, "I will look"));
}

#[test]
fn a_cancelled_turn_stays_open() {
    let mut panel = Panel::running();
    panel.update(command("c", "ls"));
    panel.update(message("half an ans"));
    panel.finish("cancelled");
    assert!(panel.has(Role::Group, "ls (in progress)"));
    assert!(panel.has(Role::Group, "Turn ended: cancelled"));
}

#[test]
fn what_shows_stays_when_steps_open_and_close() {
    let mut panel = Panel::ready();
    for number in 0..6 {
        // Each has another number of steps, by which its row is found.
        panel.turn(&number.to_string(), number + 10);
    }
    assert!(panel.shows("answer 5"), "the end is followed");
    let name = "14 steps";
    let before = panel.top(Role::Button, name);
    panel.click(Role::Button, name);
    assert!(
        (panel.top(Role::Button, name) - before).abs() < 1.0,
        "at the end"
    );
    assert!(panel.shows("run 4-0"));
    assert!(panel.has(Role::Button, "Jump to Latest"));

    // From the middle of its steps it closes to its row.
    panel.harness.settle().unwrap();
    let center = panel
        .view_of(Role::ScrollView, "Transcript")
        .visual_rect()
        .center();
    panel.harness.scroll_down(center.x, center.y, 450.0);
    panel.settle();
    panel.data.toggle_steps();
    panel.settle();
    assert_eq!(panel.is_expanded(name), Some(false));
    assert!(panel.shows("answer 4"));

    assert!(!panel.has(Role::Button, "Jump to Latest"));
    panel.turn("6", 3);
    assert!(panel.shows("answer 6"), "the end is followed again");
}

#[test]
fn a_turn_that_is_read_does_not_fold_when_it_ends() {
    let mut panel = Panel::running();
    for number in 0..40 {
        panel.update(command(&number.to_string(), &format!("run {number}")));
    }
    panel.settle();
    panel.scroll_up(500.0);
    let read = (0..40)
        .map(|number| format!("run {number}"))
        .find(|name| panel.shows(name))
        .expect("a command");
    let before = panel.top(Role::Label, &read);
    panel.update(message("the answer"));
    panel.finish("end_turn");
    assert!((panel.top(Role::Label, &read) - before).abs() < 30.0);
    assert!(panel.shows(&read));
}

#[test]
fn a_command_is_one_line_until_it_is_opened() {
    let mut panel = Panel::running();
    let input = json!({
        "command": "cargo test\n--all", "description": "Run the tests",
    });
    panel.update(call(
        "c",
        "execute",
        "cargo test\n--all",
        json!({"rawInput": input}),
    ));
    panel.settle();
    assert!(panel.has(Role::Label, "Run the tests"));
    let height = |panel: &Panel, status: &str| {
        let name = format!("cargo test\n--all ({status})");
        panel.view_of(Role::Group, &name).visual_rect().height()
    };
    let running = height(&panel, "in progress");
    assert!(running < 40.0, "{running}");

    let output = "```\n\u{1b}[31mred\u{1b}[0m\nplain\n```";
    panel.update(ended("c", "failed", output));
    panel.settle();
    assert_eq!(height(&panel, "failed"), running, "the line does not jump");
    assert!(!panel.nodes().iter().any(|(_, node)| {
        node.value().is_some_and(|value| value.contains("plain"))
    }));

    panel.click(Role::Button, "cargo test\n--all");
    assert!(panel.has(Role::Label, "cargo test\n--all"), "all of it");
    assert!(panel.has(Role::Label, "red\nplain"));

    let long = "line\n".repeat(5000);
    panel.update(ended("c", "completed", &long));
    panel.settle();
    let output = panel.view_of(Role::ScrollView, "Output");
    assert!(output.visual_rect_no_clip().height() < 260.0);
}

#[test]
fn neighbouring_reads_are_one_line() {
    let mut panel = Panel::running();
    let read = |id: &str| {
        let read = call(id, "read", &format!("Read {id}.rs"), json!({}));
        [read, ended(id, "completed", "```\ntext\n```")]
    };
    read("a")
        .into_iter()
        .for_each(|update| panel.update(update));
    panel.settle();
    assert!(panel.has(Role::Label, "Read a.rs"));
    read("b")
        .into_iter()
        .for_each(|update| panel.update(update));
    panel.update(call("s", "search", "Search fold", json!({})));
    panel.settle();
    let group = "2 files read, 1 search";
    assert!(panel.has(Role::Group, group), "{:#?}", panel.names());
    assert!(!panel.has(Role::Label, "Read a.rs"));

    panel.click(Role::Button, group);
    assert!(panel.has(Role::Label, "Read a.rs"));
    assert!(panel.has(Role::Label, "Search fold"));
    panel.click(Role::Button, "Read b.rs");
    assert!(panel.has(Role::Label, "text"));

    // What asks is not hidden in a group.
    panel.click(Role::Button, group);
    panel.data.handle_event(permission(1, THREAD, "b", None));
    panel.settle();
    assert!(panel.has(Role::Button, "Yes"));
}

fn agent(id: &str) -> Value {
    call(
        id,
        "think",
        "Review the API",
        json!({
            "_meta": {"toolName": "Agent"}, "rawInput": {"prompt": "Look hard"},
            "content": [{"type": "content", "content": {
                "type": "text", "text": "Look hard",
            }}],
        }),
    )
}

#[test]
fn a_subagent_is_folded_and_reports_once() {
    let mut panel = Panel::running();
    panel.update(agent("a"));
    let inside = |update: Value| {
        panel.data.handle_event(update_in(THREAD, "a", update));
    };
    inside(command("i", "npm run lint"));
    inside(ended("i", "completed", "fine"));
    inside(message("It is good"));
    panel.settle();
    assert!(!panel.has(Role::Label, "It is good"), "closed");
    panel.click(Role::Button, "Review the API");
    assert!(panel.has(Role::Group, "npm run lint (completed)"));
    assert!(!panel.has(Role::Label, "Look hard"));

    panel.update(ended("a", "completed", "It is good"));
    panel.settle();
    assert!(panel.has(Role::Button, "1 step"));
    assert!(!panel.has(Role::Group, "npm run lint (completed)"));
    assert_eq!(panel.find(Role::Label, "It is good").len(), 1);
    panel.click(Role::Button, "1 step");
    assert!(panel.has(Role::Group, "npm run lint (completed)"));
    panel.click(Role::Button, "Prompt");
    assert!(panel.has(Role::Label, "Look hard"));
}

#[test]
fn the_background_bar_counts_shows_and_stops() {
    let mut panel = Panel::running();
    assert!(!panel.has(Role::Group, "Background"));
    let task = |id: &str, of: &str, title: &str| {
        let meta = json!({"_meta": {"background": true, "toolCall": of}});
        call(id, "execute", title, meta)
    };
    panel.update(command("c", "npm run dev"));
    panel.update(task("t1", "c", "npm run dev"));
    panel.update(ended("c", "completed", "It runs in the background"));
    panel.update(task("t2", "nobody", "tail -f log"));
    panel.update(agent("a"));
    panel.update(message("They run"));
    panel.settle();
    assert!(panel.has(Role::Button, "Background: 1 subagent, 2 commands"));
    panel.one(Role::Group, "npm run dev (in progress)");

    // The turn ends; what is in the background goes on, the subagent it waited for does not.
    panel.finish("end_turn");
    let bar = "Background: 2 commands";
    assert!(panel.has(Role::Button, bar), "{:#?}", panel.names());
    panel.click(Role::Button, bar);
    assert!(
        !panel.has(Role::Group, "npm run dev (in progress)"),
        "folded"
    );
    panel.click(Role::Button, "Show npm run dev");
    assert!(panel.has(Role::Group, "npm run dev (in progress)"));
    assert_eq!(panel.is_expanded("npm run dev"), Some(true));

    panel.data.toggle_steps();
    panel.settle();
    panel.click(Role::Button, "Stop npm run dev");
    let refused = RpcError::new(-32001, "This task does not run any more");
    let stop = panel.backend.reply::<agent::StopTask>(Err(refused));
    assert_eq!(stop.task, "t1");
    panel.settle();
    let notice = "It was not stopped: This task does not run any more";
    assert!(panel.has(Role::Label, notice));
    panel.click(Role::Button, "Dismiss");
    assert!(!panel.has(Role::Label, notice));

    for id in ["t1", "t2"] {
        panel.update(ended(id, "failed", ""));
    }
    panel.settle();
    assert!(!panel.has(Role::Group, "Background"));
}

#[test]
fn the_plan_is_over_the_message_while_the_turn_runs() {
    let mut panel = Panel::running();
    let plan = |status: &str| {
        json!({"sessionUpdate": "plan", "entries": [
            {"content": "Read", "status": "completed"},
            {"content": "Write", "status": status},
            {"content": "Test", "status": "pending"},
        ]})
    };
    panel.update(plan("in_progress"));
    panel.settle();
    assert!(!panel.has(Role::Group, "Plan"), "not twice");
    assert!(panel.has(Role::Label, "2 left"));
    panel.click(Role::Button, "Current: Write");
    assert!(panel.has(Role::Label, "✓ Read"));
    panel.update(plan("completed"));
    panel.settle();
    assert!(panel.has(Role::Button, "Current: Test"));

    panel.finish("end_turn");
    assert!(!panel.has(Role::Group, "Plan of the turn"));
    assert!(panel.has(Role::Label, "Plan · 2 of 3 done"));
    panel.click(Role::Button, "Plan");
    assert!(panel.has(Role::Label, "○ Test"));
}

#[test]
fn a_permission_shows_all_that_will_run_and_can_be_cancelled() {
    let mut panel = Panel::running();
    let script = "rm -rf build\nmake all";
    panel.update(command("c", script));
    panel.data.handle_event(permission(5, THREAD, "c", None));
    panel.settle();
    assert!(panel.has(Role::Label, script), "{:#?}", panel.names());
    panel.click(Role::Button, "Cancel");
    let outcome = json!({"outcome": "cancelled"});
    assert_eq!(panel.backend.answers(), [(5, outcome)]);
    assert!(!panel.has(Role::Button, "Yes"));
    assert!(panel.has(Role::Label, "Permission request cancelled"));
}

#[test]
fn an_older_message_is_written_anew() {
    let mut panel = Panel::ready();
    for (id, text) in [("m1", "first"), ("m2", "second")] {
        assert!(panel.data.send(text));
        panel.update(said_by_user(id, text));
        panel.settle();
        assert_eq!(panel.find(Role::Button, "Edit Message").len(), 0);
        panel.update(command(id, &format!("run {id}")));
        panel.update(message(&format!("answer to {text}")));
        panel.finish("end_turn");
    }
    panel.input.set("a draft".into());
    panel.data.edit_last_message();
    panel.settle();
    assert_eq!(panel.input.get(), "second");
    assert!(panel.has(Role::Group, "Editing a message"));
    assert!(panel.data.on_escape());
    panel.settle();
    assert_eq!(panel.input.get(), "a draft", "as it was");
    assert!(!panel.has(Role::Group, "Editing a message"));

    // What the bridge refuses is told, and nothing is lost.
    panel.data.edit_last_message();
    panel.input.set("another".into());
    panel.settle();
    panel.click(Role::Button, "Send");
    let why = "Claude does not remember this message any more, it cannot be edited";
    let refused = RpcError::new(-32002, why);
    let rewind = panel.backend.reply::<agent::Rewind>(Err(refused));
    assert_eq!(rewind.message, "m2");
    panel.settle();
    assert!(panel.has(Role::Label, why));
    assert_eq!(panel.input.get(), "another");
    assert!(panel.has(Role::Label, "answer to second"));

    // The thread may go on under another name.
    panel.click(Role::Button, "Send");
    let gone_back = agent::Rewound {
        thread: "s2".into(),
    };
    panel.backend.reply::<agent::Rewind>(Ok(gone_back));
    panel.settle();
    let (prompt, _) = panel.backend.take::<agent::Prompt>();
    assert_eq!(prompt.thread, "s2".into());
    assert_eq!(
        prompt.content,
        [bridge::session::ContentBlock::text("another")]
    );
    assert_eq!(panel.input.get(), "a draft");
    assert!(panel.has(Role::Label, "answer to first"));
    assert!(!panel.has(Role::Label, "answer to second"));
    assert!(panel.has(Role::Label, "another"));
    assert_eq!(panel.backend.waiting(), ["agent/threads"]);
}

#[test]
fn messages_and_the_whole_answer_are_copied() {
    let mut panel = Panel::running();
    panel.update(message("I will **look**"));
    panel.update(command("c", "ls"));
    panel.update(message("It is `a`"));
    panel.finish("end_turn");
    panel.click(Role::Button, "Copy Your Message");
    panel.click(Role::Button, "Copy Message");
    panel.click(Role::Button, "Copy Whole Answer");
    let whole = "I will **look**\n\nIt is `a`";
    assert_eq!(*panel.calls.copied.borrow(), ["hello", "It is `a`", whole]);
}

fn edited(id: &str, path: &str, old: &str, new: &str) -> Value {
    json!({
        "sessionUpdate": "tool_call", "toolCallId": id, "title": format!("Edit {path}"),
        "kind": "edit", "status": "completed", "content": [
            {"type": "diff", "path": path, "oldText": old, "newText": new},
        ],
    })
}

#[test]
fn a_turn_ends_with_the_files_it_has_changed() {
    let mut panel = Panel::running();
    let (a, b) = ("/work/project/src/a.rs", "/work/project/b.rs");
    panel.update(edited("1", a, "one", "two\nmore"));
    panel.update(edited("2", b, "x", "y"));
    panel.update(agent("s"));
    let inner = edited("3", a, "two", "three");
    panel.data.handle_event(update_in(THREAD, "s", inner));
    let mut failed = edited("4", "/work/project/c.rs", "x", "y");
    failed["status"] = json!("failed");
    panel.update(failed);
    panel.update(message("done"));
    panel.settle();
    assert!(!panel.has(Role::Group, "2 files changed"), "it still runs");

    panel.finish("end_turn");
    assert!(
        panel.has(Role::Group, "2 files changed"),
        "{:#?}",
        panel.names()
    );
    assert!(panel.has(Role::Label, "+4"), "of both files");
    panel.click(Role::Button, "Open b.rs");
    assert_eq!(panel.calls.opened.borrow()[0].0, PathBuf::from(b));
    panel.click(Role::Button, "Changes of src/a.rs");
    let news = |hunks: &[Hunk]| {
        let news = hunks.iter().map(|hunk| hunk.new.clone());
        news.collect::<Vec<_>>()
    };
    let shown = panel.calls.diffs.borrow()[0].clone();
    assert_eq!(news(&shown.hunks), ["two\nmore", "three"]);
    assert!(shown.later.is_empty());

    // What comes later is told, so that the text of this turn can be made.
    assert!(panel.data.send("more"));
    panel.update(edited("5", a, "three", "four"));
    panel.settle();
    panel.click(Role::Button, "Changes of src/a.rs");
    let shown = panel.calls.diffs.borrow()[1].clone();
    assert_eq!(news(&shown.hunks), ["two\nmore", "three"]);
    assert_eq!(news(&shown.later), ["four"]);
}

/// A great edit is closed, and opened it shows its start.
#[test]
fn a_great_edit_costs_little() {
    let mut panel = Panel::running();
    let text = |name: &str| {
        let lines = (0..6000).map(|line| format!("{name} {line}\n"));
        lines.collect::<String>()
    };
    panel.update(edited("1", "/tmp/a.rs", &text("old"), &text("new")));
    panel.settle();
    assert!(!panel.has(Role::Group, "Diff"));
    assert!(panel.has(Role::Label, "+6000"));
    assert!(panel.has(Role::Label, "−6000"));
    assert_eq!(panel.calls.highlighted.get(), 0);
    let before = panel.nodes().len();
    panel.click(Role::Button, "Edit /tmp/a.rs");
    assert!(panel.has(Role::Label, "… 11800 more lines"));
    assert!(panel.nodes().len() < before + 20);
}

/// The work for a thread of folded turns is that for what is near the viewport.
#[test]
fn thousands_of_folded_turns_build_only_what_is_near() {
    const TURNS: usize = 1500;
    let mut panel = Panel::new();
    panel.data.open_thread(Path::new(CWD), &"long".into());
    for turn in 0..TURNS {
        let asked = said_by_user(&format!("m{turn}"), &format!("question {turn}"));
        panel.data.handle_event(update("long", asked));
        for step in 0..6 {
            let id = format!("{turn}-{step}");
            let kind = if step % 2 == 0 { "execute" } else { "read" };
            let tool = call(&id, kind, &id, json!({}));
            panel.data.handle_event(update("long", tool));
            let done = ended(&id, "completed", "ok");
            panel.data.handle_event(update("long", done));
        }
        let answer = message(&format!("answer {turn}"));
        panel.data.handle_event(update("long", answer));
    }
    panel.backend.reply::<agent::Load>(Ok(opened("long")));
    panel.settle();
    let built = panel.calls.rendered.get();
    assert!(built < 80, "{built} messages are built");
    let nodes = panel.nodes().len();
    assert!(nodes < 500, "{nodes} nodes");

    assert!(panel.data.send("one more"));
    panel.settle();
    assert_eq!(panel.calls.rendered.get(), built + 1);
    panel
        .data
        .handle_event(update("long", message("the last answer")));
    panel.settle();
    assert_eq!(panel.calls.rendered.get(), built + 2);
    assert!(panel.shows("the last answer"));
}

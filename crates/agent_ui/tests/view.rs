//! The panel views on floem's headless harness: what the accessibility tree
//! contains in each state, and what clicks and keys do.

mod common;
#[path = "view/runs.rs"]
mod runs;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Once,
    time::Duration,
};

use agent_ui::{
    AgentPanelConfig, AgentPanelData, AgentPanelOptions, BridgeHelp, EditState,
    EntrySnapshot, FileEdit, Hunk, InputHandle, MarkdownArgs, TurnState,
    agent_panel,
};
use bridge::{Done, Event, RpcError, agent};
use common::{
    live::{LiveBridge, ui_events},
    *,
};
use floem::{
    IntoView, ViewId,
    accessibility::tree_update,
    accesskit::{Node, NodeId, Role},
    headless::HeadlessHarness,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate},
    ui_events::keyboard::{Code, Key, Modifiers, NamedKey},
    views::{Decorators, Label},
};
use serde_json::{Value, json};

fn register_fonts() {
    static FONTS: Once = Once::new();
    FONTS.call_once(|| {
        const SANS: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../extra/fonts/DejaVu/DejaVuSans.ttf"
        ));
        const MONO: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../extra/fonts/DejaVu/DejaVuSansMono.ttf"
        ));
        let mut fonts = floem::text::FONT_CONTEXT.lock();
        fonts.collection.register_fonts(SANS.to_vec().into(), None);
        fonts.collection.register_fonts(MONO.to_vec().into(), None);
    });
}

#[derive(Default)]
struct Calls {
    /// How often the text of a message was rendered.
    rendered: Cell<usize>,
    opened: RefCell<Vec<(PathBuf, Option<u32>)>>,
    diffs: RefCell<Vec<FileEdit>>,
    /// How often code was highlighted.
    highlighted: Cell<usize>,
    copied: RefCell<Vec<String>>,
    /// How often the settings were opened.
    settings: Cell<usize>,
}

/// What the window's view function hands back to the test.
type Built = Rc<RefCell<Option<(AgentPanelData, RwSignal<String>)>>>;

/// The panel in a headless window, with a recording backend.
struct Panel {
    harness: HeadlessHarness,
    data: AgentPanelData,
    calls: Rc<Calls>,
    backend: Rc<Recorder>,
    /// Text of the scripted input; unused with the default input.
    input: RwSignal<String>,
}

impl Panel {
    /// The panel with an input that is just a signal.
    fn new() -> Self {
        Self::build(true, None)
    }

    fn build(scripted_input: bool, set_up: Option<RwSignal<bool>>) -> Self {
        register_fonts();
        let calls = Rc::new(Calls::default());
        let built: Built = Rc::default();
        let slot = built.clone();
        let recorder = calls.clone();
        let backend = common::recorder();
        *backend.set_up.borrow_mut() = set_up;
        let requests = backend.clone();
        let harness = HeadlessHarness::open(
            move |_| {
                let data = AgentPanelData::new(
                    Scope::current(),
                    requests.clone(),
                    AgentPanelOptions::new(CWD),
                );
                let input = RwSignal::new(String::new());
                let (opened, diffs, copied) =
                    (recorder.clone(), recorder.clone(), recorder.clone());
                let rendered = recorder.clone();
                let highlighted = recorder.clone();
                let settings = recorder.clone();
                let config = AgentPanelConfig {
                    render_markdown: Rc::new(
                        move |MarkdownArgs { text, .. }| {
                            rendered.rendered.set(rendered.rendered.get() + 1);
                            Label::new(move || text.get())
                                .style(|s| s.text_wrap().min_width(0.0))
                                .into_any()
                        },
                    ),
                    input: scripted_input.then(|| InputHandle::from_signal(input)),
                    open_path: Rc::new(move |path, line| {
                        opened.opened.borrow_mut().push((path.to_path_buf(), line))
                    }),
                    open_diff: Rc::new(move |edit| {
                        diffs.diffs.borrow_mut().push(edit.clone())
                    }),
                    highlight: Rc::new(move |_, code| {
                        highlighted
                            .highlighted
                            .set(highlighted.highlighted.get() + 1);
                        vec![(0..code.len().min(3), floem::peniko::Color::BLACK)]
                    }),
                    copy: Rc::new(move |text| {
                        copied.copied.borrow_mut().push(text.to_string())
                    }),
                    bridge_help: Some(BridgeHelp {
                        settings: "[bridge]".to_string(),
                        open_settings: Rc::new(move || {
                            settings.settings.set(settings.settings.get() + 1)
                        }),
                    }),
                    ..AgentPanelConfig::default()
                };
                *slot.borrow_mut() = Some((data.clone(), input));
                agent_panel(data, config)
            },
            (420.0, 640.0),
        );
        let (data, input) = built.borrow_mut().take().expect("the view was built");
        let mut panel = Self {
            harness,
            data,
            calls,
            backend,
            input,
        };
        panel.settle();
        panel
    }

    /// The panel whose new thread is open as [`THREAD`].
    fn ready() -> Self {
        let mut panel = Self::new();
        panel.make_ready();
        panel
    }

    fn make_ready(&mut self) {
        self.data.start();
        self.backend.reply::<agent::New>(Ok(opened(THREAD)));
        self.settle();
    }

    /// A ready panel with a running turn started by the prompt `hello`.
    fn running() -> Self {
        let mut panel = Self::ready();
        assert!(panel.data.send("hello"));
        panel.settle();
        panel
    }

    /// Runs everything that is due, including the coalescing timer.
    fn settle(&mut self) {
        self.harness.settle().expect("the window settles");
        self.harness.advance_clock(Duration::from_millis(50));
        self.harness.settle().expect("the window settles");
    }

    fn update(&mut self, value: Value) {
        self.data.handle_event(update(THREAD, value));
    }

    fn finish(&mut self, reason: &str) {
        self.backend.reply::<agent::Prompt>(Ok(finished(reason)));
        self.settle();
    }

    fn press(&mut self, key: NamedKey, code: Code, modifiers: Modifiers) {
        self.harness.key_press(Key::Named(key), code, modifiers);
        self.settle();
    }

    fn nodes(&self) -> Vec<(NodeId, Node)> {
        tree_update(self.harness.root_id()).nodes
    }

    /// Nodes with `role` whose label or value is `name`.
    fn find(&self, role: Role, name: &str) -> Vec<(NodeId, Node)> {
        self.nodes()
            .into_iter()
            .filter(|(_, node)| {
                node.role() == role
                    && (node.label() == Some(name) || node.value() == Some(name))
            })
            .collect()
    }

    fn has(&self, role: Role, name: &str) -> bool {
        !self.find(role, name).is_empty()
    }

    fn one(&self, role: Role, name: &str) -> (NodeId, Node) {
        let mut found = self.find(role, name);
        assert_eq!(
            found.len(),
            1,
            "expected one {role:?} {name:?}; the tree has: {:#?}",
            self.names()
        );
        found.remove(0)
    }

    /// Role and name of every named node, for failure messages.
    fn names(&self) -> Vec<String> {
        self.nodes()
            .iter()
            .filter_map(|(_, node)| {
                let name = node.label().or(node.value())?;
                Some(format!("{:?} {name:?}", node.role()))
            })
            .collect()
    }

    fn is_disabled(&self, role: Role, name: &str) -> bool {
        self.one(role, name).1.is_disabled()
    }

    /// Clicks the middle of the node with a real pointer event.
    fn click(&mut self, role: Role, name: &str) {
        let (id, _) = self.one(role, name);
        let view = ViewId::from_accesskit_id(id).expect("a view behind the node");
        let center = view.visual_rect().center();
        self.harness.click(center.x, center.y);
        self.settle();
    }

    fn view_of(&self, role: Role, name: &str) -> ViewId {
        ViewId::from_accesskit_id(self.one(role, name).0).expect("a view")
    }
}

fn tool_call() -> Value {
    json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "t1",
        "title": "Edit /tmp/demo.txt",
        "kind": "edit",
        "status": "pending",
        "locations": [{"path": "/tmp/demo.txt", "line": 12}],
    })
}

#[test]
fn a_new_thread_waits_for_the_first_message() {
    let mut panel = Panel::new();
    assert!(panel.has(Role::Group, "Agent Panel"));
    assert!(panel.has(Role::Label, "Not started"));
    assert!(panel.has(Role::Label, "New Thread"));
    assert!(panel.has(Role::Label, "Ask the agent something to begin."));
    assert!(panel.is_disabled(Role::Button, "Send"));
    assert!(!panel.has(Role::Button, "Stop"));
    assert!(panel.backend.waiting().is_empty());

    panel.input.set("  ".into());
    panel.settle();
    assert!(panel.is_disabled(Role::Button, "Send"), "blank text");
    panel.input.set("explain this".into());
    panel.settle();
    panel.click(Role::Button, "Send");
    assert_eq!(panel.input.get(), "", "the input is cleared");
    assert!(panel.has(Role::Label, "Starting…"));
    assert!(panel.has(Role::Label, "Starting the agent…"));
    assert!(panel.has(Role::Label, "explain this"));
    assert!(!panel.has(Role::Label, "Ask the agent something to begin."));

    panel.backend.reply::<agent::New>(Ok(opened(THREAD)));
    panel.settle();
    let (prompt, _) = panel.backend.take::<agent::Prompt>();
    assert_eq!(
        prompt.content,
        [bridge::session::ContentBlock::text("explain this")]
    );
    assert!(panel.has(Role::Label, "Working…"));
    for button in ["Mode: Ask", "Model: Opus", "Effort: High"] {
        assert!(panel.has(Role::Button, button), "{button}");
    }
    // While the turn runs Stop replaces Send.
    assert!(!panel.has(Role::Button, "Send"));
    assert!(!panel.is_disabled(Role::Button, "Stop"));
}

#[test]
fn stop_and_escape_cancel_the_turn() {
    let mut panel = Panel::running();
    panel.click(Role::Button, "Stop");
    panel.backend.reply::<agent::Cancel>(Ok(Done {}));
    assert!(panel.has(Role::Label, "Stopping…"));
    assert!(panel.is_disabled(Role::Button, "Stop"));
    panel.finish("cancelled");
    assert!(panel.has(Role::Group, "Turn ended: cancelled"));
    assert!(panel.has(Role::Label, "Ready"));
    assert!(!panel.has(Role::Button, "Stop"));
    assert!(panel.has(Role::Button, "Send"));

    assert!(panel.data.send("again"));
    panel.settle();
    panel.view_of(Role::Button, "Stop").request_focus();
    panel.settle();
    panel.press(NamedKey::Escape, Code::Escape, Modifiers::empty());
    panel.backend.reply::<agent::Cancel>(Ok(Done {}));
}

#[test]
fn streamed_text_is_written_once_per_interval() {
    let mut panel = Panel::running();
    for chunk in ["Hello", " wo", "r", "ld"] {
        panel.update(message(chunk));
    }
    panel.harness.settle().unwrap();
    assert!(
        panel.has(Role::Group, "Agent message"),
        "the entry exists at once"
    );
    assert!(!panel.has(Role::Label, "Hello world"), "its text waits");
    panel.settle();
    assert!(panel.has(Role::Label, "Hello world"));

    // The end of the turn does not wait for the timer.
    panel.update(message("!"));
    panel
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    panel.harness.settle().unwrap();
    assert!(panel.has(Role::Label, "Hello world!"));
}

#[test]
fn entries_keep_their_views_while_the_transcript_grows() {
    let mut panel = Panel::running();
    panel.update(message("first"));
    panel.settle();
    let user = panel.view_of(Role::Group, "User message");
    let agent = panel.view_of(Role::Group, "Agent message");

    panel.update(message(" and more"));
    panel.update(tool_call());
    panel.update(message("after the tool"));
    panel.settle();
    assert_eq!(panel.find(Role::Group, "Agent message").len(), 2);
    assert_eq!(panel.view_of(Role::Group, "User message"), user);
    assert_eq!(
        ViewId::from_accesskit_id(panel.find(Role::Group, "Agent message")[0].0),
        Some(agent),
        "streaming and new entries do not rebuild an entry"
    );
    assert!(panel.has(Role::Label, "first and more"));
}

#[test]
fn copy_button_appears_when_the_message_is_complete() {
    let mut panel = Panel::running();
    panel.update(message("the answer"));
    panel.settle();
    assert!(!panel.has(Role::Button, "Copy Message"), "still streaming");

    panel.finish("end_turn");
    panel.click(Role::Button, "Copy Message");
    assert_eq!(*panel.calls.copied.borrow(), ["the answer"]);
}

#[test]
fn tool_card_is_named_by_title_and_status_and_opens_its_files() {
    let mut panel = Panel::running();
    panel.update(tool_call());
    panel.settle();
    assert!(panel.has(Role::Group, "Edit /tmp/demo.txt (pending)"));
    assert!(!panel.has(Role::Button, "Open /tmp/demo.txt"), "collapsed");

    panel.update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "status": "in_progress",
    }));
    panel.settle();
    assert!(panel.has(Role::Group, "Edit /tmp/demo.txt (in progress)"));
    assert!(!panel.has(Role::Group, "Edit /tmp/demo.txt (pending)"));

    panel.update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "status": "completed",
        "content": [
            {"type": "content", "content": {"type": "text", "text": "edited 1 line"}},
            {"type": "diff", "path": "/tmp/demo.txt", "oldText": "old\n", "newText": "new\n"},
        ],
    }));
    panel.settle();
    assert!(panel.has(Role::Group, "Edit /tmp/demo.txt (completed)"));

    // A short edit is open.
    assert!(panel.has(Role::Label, "edited 1 line"));
    assert!(panel.has(Role::Label, "- old"));
    assert!(panel.has(Role::Label, "+ new"));

    panel.click(Role::Button, "Open /tmp/demo.txt");
    assert_eq!(
        *panel.calls.opened.borrow(),
        [(PathBuf::from("/tmp/demo.txt"), Some(12))]
    );
    panel.click(Role::Button, "Open diff /tmp/demo.txt");
    assert_eq!(
        *panel.calls.diffs.borrow(),
        [FileEdit {
            path: PathBuf::from("/tmp/demo.txt"),
            hunks: vec![Hunk {
                old: Some("old\n".to_string()),
                new: "new\n".to_string(),
                line: Some(12),
            }],
            later: Vec::new(),
            state: EditState::Done,
        }]
    );

    // The header toggles the details.
    panel.click(Role::Button, "Edit /tmp/demo.txt");
    assert!(!panel.has(Role::Label, "edited 1 line"), "collapsed again");
}

#[test]
fn failed_tool_card_says_so() {
    let mut panel = Panel::running();
    panel.update(tool_call());
    panel.update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "t1",
        "status": "failed",
        "title": "Edit failed",
    }));
    panel.settle();
    assert!(panel.has(Role::Group, "Edit failed (failed)"));
    assert!(panel.has(Role::Button, "Edit failed"));
}

#[test]
fn clicking_a_permission_option_answers_the_request() {
    let mut panel = Panel::running();
    panel.update(tool_call());
    panel.data.handle_event(permission(5, THREAD, "t1", None));
    panel.settle();
    assert!(panel.has(Role::Label, "Permission required"));
    assert!(panel.has(Role::Label, "Waiting for you"));
    for name in ["Yes", "Always", "No"] {
        assert!(!panel.is_disabled(Role::Button, name));
    }
    panel.click(Role::Button, "Always");
    let outcome = json!({"outcome": "selected", "optionId": "allow_always"});
    assert_eq!(panel.backend.answers(), [(5, outcome)]);
    assert!(panel.has(Role::Label, "Allowed: Always"));
    for name in ["Yes", "Always", "No"] {
        assert!(!panel.has(Role::Button, name), "{name} is gone");
    }

    // A second request on the same card, dismissed by Stop.
    panel.data.handle_event(permission(6, THREAD, "t1", None));
    panel.settle();
    panel.click(Role::Button, "Stop");
    assert!(panel.has(Role::Label, "Permission request cancelled"));
    assert!(!panel.has(Role::Button, "Yes"));
    assert!(panel.backend.answers().is_empty());
}

#[test]
fn a_plan_is_open_to_be_read_and_approved() {
    let mut panel = Panel::running();
    panel.data.handle_event(asked(
        1,
        "agent/permission",
        json!({
            "thread": THREAD,
            "toolCall": {
                "toolCallId": "p", "title": "Plan", "kind": "switch_mode",
                "content": [{"type": "content", "content": {
                    "type": "text", "text": "Count it once",
                }}],
            },
            "options": [
                {"optionId": "auto", "name": "Yes", "kind": "allow_once"},
                {"optionId": "default", "name": "Yes, ask before edits", "kind": "allow_once"},
                {"optionId": "reject", "name": "No", "kind": "reject_once"},
            ],
        }),
    ));
    panel.settle();
    assert!(panel.has(Role::Label, "Count it once"));
    panel.click(Role::Button, "Yes, ask before edits");
    let outcome = json!({"outcome": "selected", "optionId": "default"});
    assert_eq!(panel.backend.answers(), [(1, outcome)]);
}

#[test]
fn what_a_subagent_asks_has_its_buttons_once() {
    let mut panel = Panel::running();
    let mut agent = tool_call();
    agent["toolCallId"] = json!("agent");
    agent["title"] = json!("Look around");
    panel.update(agent);
    let inner = tool_call();
    panel.data.handle_event(update_in(THREAD, "agent", inner));
    panel
        .data
        .handle_event(permission(5, THREAD, "t1", Some("agent")));
    panel.settle();
    panel.one(Role::Button, "Yes");
    panel.click(Role::Button, "Look around");
    assert_eq!(
        panel.find(Role::Group, "Run rm (pending)").len(),
        2,
        "in the card of the subagent too: {:#?}",
        panel.names()
    );
    panel.click(Role::Button, "Yes");
    assert_eq!(panel.backend.answers().len(), 1);
    panel.one(Role::Group, "Run rm (pending)");
}

#[test]
fn questions_are_answered_with_the_pointer_and_in_words() {
    let mut panel = Panel::running();
    panel.data.handle_event(questions(3, THREAD));
    panel.settle();
    assert!(panel.has(Role::Group, "Question"));
    assert!(panel.has(Role::Label, "Which currency?"));
    assert!(panel.is_disabled(Role::Button, "Submit"));
    assert!(!panel.has(Role::Label, "Which shops?"));
    panel.click(Role::Button, "EUR");
    assert!(panel.has(Role::Label, "Which shops?"), "the next one");
    panel.click(Role::Button, "Brno");
    panel.click(Role::Button, "Currency");
    assert!(panel.has(Role::Label, "Which currency?"), "back again");

    // The message is the answer while the agent asks.
    panel.input.set("Bitcoin".into());
    panel.settle();
    panel.click(Role::Button, "Send");
    assert!(panel.has(Role::Label, "Your answer: Bitcoin"));
    panel.click(Role::Button, "Submit");
    let answers = json!({"answers": {
        "Which currency?": "Bitcoin", "Which shops?": "Brno",
    }});
    assert_eq!(panel.backend.answers(), [(3, answers)]);
    assert!(!panel.has(Role::Button, "Submit"));
    assert!(panel.has(Role::Label, "Bitcoin"));

    panel.data.handle_event(questions(4, THREAD));
    panel.settle();
    panel.click(Role::Button, "Cancel");
    let cancelled = json!({"outcome": "cancelled"});
    assert_eq!(panel.backend.answers(), [(4, cancelled)]);
    assert!(panel.has(Role::Label, "Not answered"));
}

#[test]
fn the_example_of_an_answer_is_shown() {
    let mut panel = Panel::running();
    panel.data.handle_event(asked(
        3,
        "agent/question",
        json!({"thread": THREAD, "questions": [{
            "question": "Which layout?", "options": [
                {"label": "List", "preview": "one below another"},
                {"label": "Grid", "preview": "side by side"},
            ],
        }]}),
    ));
    panel.settle();
    assert!(panel.has(Role::Label, "one below another"));
    panel.click(Role::Button, "Grid");
    assert!(panel.has(Role::Label, "side by side"));
    assert!(!panel.has(Role::Label, "one below another"));
}

#[test]
fn thought_collapses_when_done_and_toggles() {
    let mut panel = Panel::running();
    panel.update(json!({
        "sessionUpdate": "agent_thought_chunk",
        "content": {"type": "text", "text": "pondering deeply"},
    }));
    panel.settle();
    assert!(panel.has(Role::Group, "Thought"));
    assert!(panel.has(Role::Label, "▾ Thinking…"));
    assert!(
        panel.has(Role::Label, "pondering deeply"),
        "open while streaming"
    );

    panel.update(message("done thinking"));
    panel.settle();
    assert!(panel.has(Role::Label, "▸ Thought"));
    assert!(
        !panel.has(Role::Label, "pondering deeply"),
        "collapsed when done"
    );

    panel.click(Role::Button, "Thought");
    assert!(panel.has(Role::Label, "pondering deeply"));
    assert!(panel.has(Role::Label, "▾ Thought"));
}

#[test]
fn plan_usage_and_turn_end_are_shown() {
    let mut panel = Panel::running();
    panel.update(json!({
        "sessionUpdate": "plan",
        "entries": [
            {"content": "Read the code", "priority": "high", "status": "completed"},
            {"content": "Fix the bug", "priority": "medium", "status": "in_progress"},
            {"content": "Write tests", "priority": "low", "status": "pending"},
        ],
    }));
    panel.update(
        json!({"sessionUpdate": "usage_update", "used": 170000, "size": 200000}),
    );
    panel.settle();
    panel.click(Role::Button, "Current: Fix the bug");
    assert!(panel.has(Role::Label, "✓ Read the code (high)"));
    assert!(panel.has(Role::Label, "● Fix the bug"));
    assert!(panel.has(Role::Label, "○ Write tests (low)"));
    let context = "Context: 170,000 / 200,000 tokens (85%)";
    assert!(panel.has(Role::ProgressIndicator, context));

    panel.update(json!({
        "sessionUpdate": "plan",
        "entries": [{"content": "Read the code", "status": "completed"}],
    }));
    panel.finish("max_tokens");
    assert_eq!(panel.find(Role::Group, "Plan").len(), 1);
    assert!(!panel.has(Role::Label, "● Fix the bug"));
    assert!(panel.has(Role::Group, "Turn ended: the token limit was reached"));
}

#[test]
fn what_the_thread_runs_with_is_chosen_under_the_message() {
    let mut panel = Panel::new();
    assert!(
        panel.has(Role::Button, "Model: Model"),
        "it is not known yet"
    );
    assert!(!panel.has(Role::Button, "Effort: Effort"));
    panel.click(Role::Button, "Model: Model");
    assert!(panel.has(Role::Label, "Starting the agent…"));
    let options = many_options();
    let opened = opened_with(THREAD, options.clone());
    panel.backend.reply::<agent::New>(Ok(opened));
    panel.settle();
    assert!(panel.has(Role::ListBox, "Model"));
    assert!(panel.has(Role::Label, "The most capable model"));
    let (_, current) = panel.one(Role::ListBoxOption, "Opus");
    assert_eq!(current.is_selected(), Some(true));

    panel.click(Role::ListBoxOption, "Haiku");
    assert!(!panel.has(Role::ListBox, "Model"));
    assert!(panel.has(Role::Button, "Model: Haiku"), "before the answer");
    assert!(
        !panel.has(Role::Button, "Effort: High"),
        "it was of the other model"
    );
    let asked = panel
        .backend
        .reply::<agent::Configure>(Ok(agent::Configured {
            options: agent::Options {
                model: "haiku".to_string(),
                efforts: Vec::new(),
                effort: None,
                ..options
            },
        }));
    assert_eq!(asked.model.as_deref(), Some("haiku"));
    panel.settle();
    assert!(panel.has(Role::Button, "Model: Haiku"));
    assert!(panel.has(Role::Button, "Mode: Ask"));
    assert!(panel.find(Role::Button, "Effort: Effort").is_empty());

    panel.click(Role::Button, "Mode: Ask");
    panel.click(Role::Button, "Mode: Ask");
    assert!(
        !panel.has(Role::ListBox, "Mode"),
        "the same button hides them"
    );
}

#[test]
fn the_account_of_a_new_thread_is_chosen_and_named() {
    let mut panel = Panel::new();
    panel.backend.profiles.borrow_mut().extend(["home", "work"]);
    assert!(!panel.has(Role::Button, "New Thread With Account"));
    panel.make_ready();
    assert!(panel.has(Role::Label, "Claude home"));
    panel.click(Role::Button, "New Thread With Account");
    assert!(panel.has(Role::ListBox, "Account"));
    panel.click(Role::ListBoxOption, "Claude work");
    panel.data.start();
    let new = panel.backend.reply::<agent::New>(Ok(opened("s2")));
    assert_eq!(new.profile.as_deref(), Some("work"));
    panel.settle();
    assert!(panel.has(Role::Label, "Claude work"));
    assert!(!panel.has(Role::Label, "Claude home"));
}

#[test]
fn the_use_of_the_account_is_a_ring_or_the_spend() {
    let week = agent::UsageWindow {
        kind: "seven_day".to_string(),
        used_percent: 64.0,
        resets_at: None,
        used: None,
        limit: None,
        currency: None,
    };
    let mut panel = Panel::new();
    *panel.backend.windows.borrow_mut() = Some(vec![week]);
    panel.make_ready();
    assert!(panel.has(Role::ProgressIndicator, "Weekly limit: 64%"));
    let asked = panel.backend.used.borrow().len();
    panel.harness.advance_clock(Duration::from_secs(301));
    panel.settle();
    let again = panel.backend.used.borrow().len();
    assert_eq!(again, asked + 1, "without a turn");

    let mut panel = Panel::new();
    *panel.backend.windows.borrow_mut() = Some(Vec::new());
    panel.make_ready();
    assert!(panel.find(Role::ProgressIndicator, "").is_empty());
    panel.update(json!({
        "sessionUpdate": "usage_update", "used": 5, "size": 10,
        "cost": {"amount": 0.42, "currency": "USD"},
    }));
    panel.settle();
    assert!(panel.has(Role::Label, "$0.42"));
}

#[test]
fn a_failed_start_offers_retry() {
    let mut panel = Panel::new();
    panel.data.start();
    let err = RpcError::new(-32000, "could not start `bun`: not found");
    panel.backend.reply::<agent::New>(Err(err));
    panel.settle();
    assert!(panel.has(Role::Label, "Failed"));
    let why = "The agent could not be started: could not start `bun`: not found";
    assert!(panel.has(Role::Label, why));
    panel.click(Role::Button, "Retry");
    assert_eq!(panel.backend.waiting(), ["agent/new"]);
    assert!(!panel.has(Role::Button, "Retry"));
}

#[test]
fn the_end_of_the_bridge_is_told_and_a_message_goes_on() {
    let mut panel = Panel::running();
    panel.update(message("half"));
    panel
        .backend
        .reply::<agent::Prompt>(Err(connection_closed()));
    panel.data.handle_event(Event::Exited {
        message: "The bridge ended unexpectedly".to_string(),
    });
    panel.settle();
    assert!(panel.has(Role::Label, "Stopped"));
    assert!(panel.has(Role::Group, "Error"));
    assert!(panel.has(Role::Label, "half"), "the transcript stays");
    let told = "The bridge ended unexpectedly. Send a message to go on.";
    assert!(panel.has(Role::Label, told));

    panel.input.set("go on".into());
    panel.settle();
    panel.click(Role::Button, "Send");
    panel.backend.reply::<agent::Load>(Ok(opened(THREAD)));
    panel.settle();
    assert!(!panel.has(Role::Label, told));
    assert!(panel.has(Role::Label, "Working…"));
    assert!(panel.has(Role::Label, "half"));
}

#[test]
fn threads_are_opened_renamed_and_archived_in_the_list() {
    let mut panel = Panel::running();
    panel.update(message("the first answer"));
    panel
        .data
        .handle_event(status(THREAD, "working", Some("first")));
    panel.settle();
    panel.click(Role::Button, "New Thread");
    assert!(!panel.has(Role::Label, "the first answer"));

    panel.click(Role::Button, "Show Threads");
    let page = agent::ThreadList {
        threads: vec![
            listed(THREAD, "first", "2026-07-02T00:00:00.000Z"),
            listed("old", "second", "2026-07-01T00:00:00.000Z"),
        ],
        next_cursor: None,
    };
    panel.backend.reply::<agent::Threads>(Ok(page));
    panel.data.handle_event(status(THREAD, "waiting", None));
    panel.settle();
    assert!(panel.has(Role::Group, "first (waiting)"));
    assert!(panel.has(Role::Group, "second (idle)"));
    panel.data.handle_event(status(THREAD, "idle", None));
    panel.settle();
    assert!(panel.has(Role::Group, "first (unread)"));

    panel.click(Role::Button, "Rename second");
    panel.harness.type_text("!");
    panel.press(NamedKey::Enter, Code::Enter, Modifiers::empty());
    let rename = panel.backend.reply::<agent::Rename>(Ok(Done {}));
    assert!(
        rename.title.contains("second") && rename.title.contains('!'),
        "{}",
        rename.title
    );
    panel.settle();
    panel.click(Role::Button, &format!("Archive {}", rename.title));
    panel.backend.reply::<agent::Archive>(Ok(Done {}));
    panel.settle();
    assert!(!panel.has(Role::Button, &rename.title));

    panel.click(Role::Button, "first");
    assert!(!panel.has(Role::ScrollView, "Threads"), "the list closes");
    assert!(panel.has(Role::Label, "the first answer"));
}

/// Loads the stored thread `id` with `pairs` of a question and an answer.
fn load(panel: &mut Panel, id: &str, pairs: usize) {
    panel.data.open_thread(Path::new(CWD), &id.into());
    for pair in 0..pairs {
        let question = format!("question {pair} of {id}");
        let asked = said_by_user(&format!("m{pair}"), &question);
        let lines = "\nline".repeat(pair % 7);
        let answer = message(&format!("answer {pair} of {id}{lines}"));
        panel.data.handle_event(update(id, asked));
        panel.data.handle_event(update(id, answer));
    }
    panel.backend.reply::<agent::Load>(Ok(opened(id)));
    panel.settle();
}

impl Panel {
    /// Whether the label with `text` is laid out and in the viewport.
    fn shows(&self, text: &str) -> bool {
        let transcript = self.view_of(Role::ScrollView, "Transcript");
        let labels = self.find(Role::Label, text);
        labels.iter().any(|(id, _)| {
            let view = ViewId::from_accesskit_id(*id).expect("a view");
            transcript
                .visual_rect()
                .contains(view.visual_rect_no_clip().center())
        })
    }

    fn scroll_up(&mut self, by: f64) {
        let transcript = self.view_of(Role::ScrollView, "Transcript");
        let center = transcript.visual_rect().center();
        self.harness.scroll_up(center.x, center.y, by);
        self.settle();
    }
}

/// The work for a long thread is that for what is near the viewport.
#[test]
fn a_thread_of_thousands_of_entries_builds_only_what_is_near() {
    const PAIRS: usize = 3000;
    let mut panel = Panel::new();
    load(&mut panel, "long", PAIRS);
    let built = panel.calls.rendered.get();
    assert!(built < 80, "{built} of {} entries are built", 2 * PAIRS);
    let nodes = panel.nodes().len();
    assert!(nodes < 500, "{nodes} nodes");
    assert!(panel.shows(&format!("question {} of long", PAIRS - 1)));

    // A message costs its own view, and its answer another.
    assert!(panel.data.send("one more"));
    panel.settle();
    panel
        .data
        .handle_event(update("long", message("the last answer")));
    panel.settle();
    assert_eq!(panel.calls.rendered.get(), built + 2);
    assert!(panel.shows("the last answer"));

    // A page up builds about a page.
    panel.scroll_up(600.0);
    let paged = panel.calls.rendered.get();
    assert!(paged < built + 40, "{} were built", paged - built);

    // Another thread and back.
    let place: Vec<_> = (0..PAIRS)
        .rev()
        .map(|pair| format!("question {pair} of long"))
        .filter(|question| panel.shows(question))
        .collect();
    assert!(!place.is_empty());
    load(&mut panel, "other", 5);
    assert!(panel.shows("question 4 of other"));
    let before = panel.calls.rendered.get();
    panel.data.open_thread(Path::new(CWD), &"long".into());
    panel.settle();
    let switched = panel.calls.rendered.get() - before;
    assert!(switched < 80, "{switched} were built");
    for question in &place {
        assert!(panel.shows(question), "{question} is where it was");
    }
    assert!(panel.has(Role::Button, "Jump to Latest"));
}

#[test]
fn an_entry_that_was_scrolled_away_keeps_its_view_for_a_while() {
    let mut panel = Panel::new();
    load(&mut panel, "long", 100);
    let last = "question 99 of long";
    let view = panel.view_of(Role::Label, last);
    for _ in 0..4 {
        panel.scroll_up(400.0);
    }
    assert!(!panel.has(Role::Label, last), "it is not laid out");
    panel.click(Role::Button, "Jump to Latest");
    assert_eq!(
        panel.view_of(Role::Label, last),
        view,
        "what is selected in it is still selected"
    );
}

#[test]
fn a_long_thread_can_be_scrolled_to_its_start() {
    let mut panel = Panel::new();
    load(&mut panel, "long", 100);
    let mut steps = 0;
    while !panel.shows("question 0 of long") {
        steps += 1;
        assert!(steps < 200, "the start is not reached");
        panel.scroll_up(200.0);
    }
    // Nothing is left above it.
    panel.scroll_up(200.0);
    let first = panel
        .view_of(Role::Label, "question 0 of long")
        .visual_rect();
    let transcript = panel.view_of(Role::ScrollView, "Transcript").visual_rect();
    assert!(
        first.y0 - transcript.y0 < 30.0,
        "{first:?} in {transcript:?}"
    );
}

#[test]
fn what_grows_above_the_viewport_moves_nothing_that_shows() {
    let mut panel = Panel::new();
    load(&mut panel, "long", 100);
    for _ in 0..5 {
        panel.scroll_up(400.0);
        let shown = (0..100)
            .map(|pair| format!("question {pair} of long"))
            .find(|question| panel.shows(question))
            .expect("a question");
        let top =
            |panel: &Panel| panel.view_of(Role::Label, &shown).visual_rect().y0;
        let before = top(&panel);
        // What is measured by now is measured; a tool call that ends far above or below
        // changes nothing here.
        panel.data.handle_event(update("long", message("more")));
        panel.settle();
        assert_eq!(top(&panel), before, "{shown}");
        panel.scroll_up(50.0);
        assert!((top(&panel) - before - 50.0).abs() < 1.0, "{shown}");
    }
}

#[test]
fn transcript_follows_the_end_until_the_user_scrolls_up() {
    let mut panel = Panel::ready();
    let turn = |panel: &mut Panel, turn: usize| {
        assert!(panel.data.send(&format!("question {turn}")));
        let answer = format!("answer {turn}\nwith\nseveral\nlines\nof\ntext");
        panel.update(message(&answer));
        panel.finish("end_turn");
    };
    for number in 0..12 {
        turn(&mut panel, number);
    }
    assert!(panel.shows("question 11"), "the last message is in view");
    assert!(!panel.has(Role::Button, "Jump to Latest"));

    panel.scroll_up(300.0);
    assert!(!panel.shows("question 11"), "scrolled away from the end");
    assert!(panel.has(Role::Button, "Jump to Latest"));
    // New content does not pull the view back.
    panel.update(message("something from the background"));
    panel.settle();
    assert!(panel.has(Role::Button, "Jump to Latest"));
    assert!(!panel.shows("something from the background"));

    panel.click(Role::Button, "Jump to Latest");
    assert!(panel.shows("something from the background"));
    assert!(!panel.has(Role::Button, "Jump to Latest"));
    // Following again: the next message stays in view.
    turn(&mut panel, 12);
    assert!(panel.shows("question 12"));

    // What the user sends is shown from wherever they are.
    panel.scroll_up(300.0);
    turn(&mut panel, 13);
    assert!(panel.shows("question 13"));
}

#[test]
fn default_input_sends_on_enter_and_breaks_the_line_on_shift_enter() {
    let mut panel = Panel::build(false, None);
    panel.make_ready();
    let input = panel
        .nodes()
        .into_iter()
        .find(|(_, node)| node.role() == Role::MultilineTextInput);
    let (input, _) = input.unwrap_or_else(|| panic!("{:#?}", panel.names()));
    ViewId::from_accesskit_id(input).unwrap().request_focus();
    panel.settle();

    panel.harness.type_text("one");
    panel.press(NamedKey::Enter, Code::Enter, Modifiers::SHIFT);
    panel.harness.type_text("two");
    panel.settle();
    assert!(panel.backend.waiting().is_empty());
    assert!(!panel.is_disabled(Role::Button, "Send"));

    panel.press(NamedKey::Enter, Code::Enter, Modifiers::empty());
    let thread = panel.data.active.get();
    let sent = EntrySnapshot::User("one\ntwo".into());
    assert_eq!(thread.snapshot(), [sent]);
    assert_eq!(thread.turn.get(), TurnState::Running);

    // A digit decides, and Escape cancels the turn.
    panel.data.handle_event(permission(1, THREAD, "t1", None));
    panel.settle();
    let digit = Key::Character("1".into());
    panel
        .harness
        .key_press(digit, Code::Digit1, Modifiers::empty());
    panel.settle();
    assert_eq!(panel.backend.answers().len(), 1);
    panel.press(NamedKey::Escape, Code::Escape, Modifiers::empty());
    panel.backend.reply::<agent::Cancel>(Ok(Done {}));
}

#[test]
fn without_a_bridge_the_panel_says_what_to_do() {
    let set_up = RwSignal::new(false);
    let mut panel = Panel::build(true, Some(set_up));
    assert!(panel.has(Role::Group, "No Bridge"));
    panel.click(Role::Button, "Copy Bridge Settings");
    assert_eq!(*panel.calls.copied.borrow(), ["[bridge]"]);
    panel.click(Role::Button, "Open Settings File");
    assert_eq!(panel.calls.settings.get(), 1);

    // Nothing is sent, and what is written stays.
    panel.data.focused();
    panel.input.set("hello".into());
    panel.settle();
    panel.click(Role::Button, "Send");
    assert!(panel.backend.waiting().is_empty());
    assert_eq!(panel.input.get(), "hello");
    assert!(panel.data.active.get().snapshot().is_empty());

    set_up.set(true);
    panel.settle();
    assert!(!panel.has(Role::Group, "No Bridge"));
    panel.click(Role::Button, "Send");
    assert_eq!(
        panel.backend.waiting(),
        [<agent::New as bridge::Method>::NAME]
    );
    assert_eq!(panel.input.get(), "");
}

/// The whole stack: views, model, the client of the bridge on its own threads and the fake bridge
/// as a process, with events crossing into the UI thread the way they do in an application.
#[test]
fn end_to_end_with_the_fake_bridge() {
    register_fonts();
    let built: Built = Rc::default();
    let slot = built.clone();
    let harness = HeadlessHarness::open(
        move |_| {
            let live: Rc<RefCell<Option<(Rc<LiveBridge>, AgentPanelData)>>> =
                Rc::default();
            let events = live.clone();
            let emit = ui_events(move |event| {
                let (bridge, data) = events.borrow().clone().expect("a panel");
                bridge.handle_event(event, &data);
            });
            let program = env!("CARGO_BIN_EXE_agent_ui_fake_bridge");
            let command = bridge::Command::new(program).args(["--agent", ""]);
            let cwd = std::env::temp_dir();
            let bridge = Rc::new(LiveBridge::new(command, cwd.clone(), emit));
            let data = AgentPanelData::new(
                Scope::current(),
                bridge.clone(),
                AgentPanelOptions::new(cwd),
            );
            *live.borrow_mut() = Some((bridge, data.clone()));
            let input = RwSignal::new(String::new());
            let config = AgentPanelConfig {
                input: Some(InputHandle::from_signal(input)),
                ..AgentPanelConfig::default()
            };
            *slot.borrow_mut() = Some((data.clone(), input));
            agent_panel(data, config)
        },
        (420.0, 640.0),
    );
    let (data, input) = built.borrow_mut().take().expect("the view was built");
    let mut panel = Panel {
        harness,
        data,
        calls: Rc::default(),
        backend: Rc::default(),
        input,
    };

    // Lets the UI thread take what the threads of the client have sent so far.
    fn until(panel: &mut Panel, what: &str, done: impl Fn(&Panel) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            panel.settle();
            if done(panel) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting until {what}; the tree has: {:#?}",
                panel.names()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    panel.data.focused();
    until(&mut panel, "the agent is ready", |panel| {
        panel.has(Role::Label, "Ready")
    });

    panel
        .input
        .set("+thought +chunks:3 +tool +permission +todo".into());
    panel.settle();
    panel.click(Role::Button, "Send");
    until(&mut panel, "permission is asked for", |panel| {
        panel.has(Role::Button, "Yes")
    });
    assert!(panel.has(Role::Label, "Waiting for you"));
    assert!(panel.has(Role::Button, "Stop"));
    assert!(panel.has(Role::Group, "npm test (completed)"));
    assert!(panel.has(Role::Group, "npm publish (pending)"));

    panel.click(Role::Button, "Yes");
    until(&mut panel, "the turn has ended", |panel| {
        panel.has(Role::Label, "Ready")
    });
    assert!(panel.has(Role::Label, "Allowed: Yes"));
    assert!(panel.has(Role::Group, "npm publish (completed)"));
    assert!(panel.has(Role::Label, "chunk 0chunk 1chunk 2"));
    assert!(panel.has(Role::Label, "answer: allow"));
    assert!(panel.has(Role::Group, "Plan"));
    assert!(panel.has(Role::Button, "Send"));
}

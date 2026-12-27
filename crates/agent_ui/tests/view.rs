//! The panel views on floem's headless harness: what the accessibility tree
//! contains in each state, and what clicks and keys do.

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Once, time::Duration};

use acp::{
    Event, PermissionOutcome, PermissionRequestId, PromptResponse, SessionUpdate,
    StopReason,
};
use agent_ui::{
    AgentEvent, AgentPanelConfig, AgentPanelData, AgentPanelOptions, AgentRequest,
    AgentStart, ConnectionState, EntryKind, InputHandle, TurnState, agent_panel,
};
use floem::{
    ViewId,
    accessibility::tree_update,
    accesskit::{Node, NodeId, Role},
    headless::HeadlessHarness,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate},
    ui_events::keyboard::{Code, Key, Modifiers, NamedKey},
};
use serde_json::{Value, json};

const CWD: &str = "/work/project";
const SESSION: &str = "s1";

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
    requests: RefCell<Vec<AgentRequest>>,
    opened: RefCell<Vec<(PathBuf, Option<u32>)>>,
    diffs: RefCell<Vec<(PathBuf, Option<String>, String)>>,
    copied: RefCell<Vec<String>>,
}

/// What the window's view function hands back to the test.
type Built = Rc<RefCell<Option<(AgentPanelData, RwSignal<String>)>>>;

/// The panel in a headless window, with a recording backend.
struct Panel {
    harness: HeadlessHarness,
    data: AgentPanelData,
    calls: Rc<Calls>,
    /// Text of the scripted input; unused with the default input.
    input: RwSignal<String>,
}

impl Panel {
    /// The panel with an input that is just a signal.
    fn new() -> Self {
        Self::build(true)
    }

    fn build(scripted_input: bool) -> Self {
        register_fonts();
        let calls = Rc::new(Calls::default());
        let built: Built = Rc::default();
        let slot = built.clone();
        let recorder = calls.clone();
        let harness = HeadlessHarness::open(
            move |_| {
                let backend = recorder.clone();
                let data = AgentPanelData::new(
                    Scope::current(),
                    Rc::new(move |request| {
                        backend.requests.borrow_mut().push(request)
                    }),
                    AgentPanelOptions::new(CWD),
                );
                let input = RwSignal::new(String::new());
                let (opened, diffs, copied) =
                    (recorder.clone(), recorder.clone(), recorder.clone());
                let config = AgentPanelConfig {
                    input: scripted_input.then(|| InputHandle::from_signal(input)),
                    open_path: Rc::new(move |path, line| {
                        opened.opened.borrow_mut().push((path.to_path_buf(), line))
                    }),
                    open_diff: Rc::new(move |path, old, new| {
                        diffs.diffs.borrow_mut().push((
                            path.to_path_buf(),
                            old.map(str::to_string),
                            new.to_string(),
                        ))
                    }),
                    copy: Rc::new(move |text| {
                        copied.copied.borrow_mut().push(text.to_string())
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
            input,
        };
        panel.settle();
        panel
    }

    /// The panel with a started agent and the session [`SESSION`].
    fn ready() -> Self {
        let mut panel = Self::new();
        panel.make_ready();
        panel
    }

    fn make_ready(&mut self) {
        self.data.start();
        self.data.handle_events([
            AgentEvent::Started {
                agent_name: "Fake Agent".into(),
                protocol: 1,
            },
            AgentEvent::SessionCreated {
                session: SESSION.into(),
                modes: None,
                config_options: Vec::new(),
            },
        ]);
        self.take_requests();
        self.settle();
    }

    /// A ready panel with a running turn started by the prompt `hello`.
    fn running() -> Self {
        let mut panel = Self::ready();
        assert!(panel.data.send("hello"));
        panel.take_requests();
        panel.settle();
        panel
    }

    /// Runs everything that is due, including the coalescing timer.
    fn settle(&mut self) {
        self.harness.settle().expect("the window settles");
        self.harness.advance_clock(Duration::from_millis(50));
        self.harness.settle().expect("the window settles");
    }

    fn take_requests(&self) -> Vec<AgentRequest> {
        std::mem::take(&mut self.calls.requests.borrow_mut())
    }

    fn update(&mut self, update: Value) {
        self.data
            .handle_event(AgentEvent::Acp(Event::SessionUpdate {
                session: SESSION.into(),
                update: SessionUpdate::from_value(update),
                meta: None,
            }));
    }

    fn finish(&mut self, reason: &str) {
        self.data
            .handle_event(AgentEvent::Acp(Event::PromptFinished {
                session: SESSION.into(),
                result: Ok(PromptResponse {
                    stop_reason: StopReason::from(reason),
                    usage: None,
                    meta: None,
                }),
            }));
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

fn message(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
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

fn permission_request(request: u64) -> AgentEvent {
    AgentEvent::Acp(Event::PermissionRequest {
        request_id: PermissionRequestId(request),
        session: SESSION.into(),
        tool_call: serde_json::from_value(json!({"toolCallId": "t1"})).unwrap(),
        options: serde_json::from_value(json!([
            {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
            {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ]))
        .unwrap(),
        meta: None,
    })
}

#[test]
fn idle_panel_offers_to_start_the_agent() {
    let mut panel = Panel::new();
    assert!(panel.has(Role::Group, "Agent Panel"));
    assert!(panel.has(Role::Label, "Not started"));
    assert!(panel.has(Role::Label, "Agent"));
    assert!(panel.is_disabled(Role::Button, "Send"));
    assert!(panel.is_disabled(Role::Button, "New Thread"));
    assert!(!panel.has(Role::Button, "Stop"));

    panel.click(Role::Button, "Start");
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Start(AgentStart::new(CWD))]
    );
    assert!(panel.has(Role::Label, "Starting…"));
    assert!(panel.has(Role::Label, "Starting the agent…"));
    assert!(!panel.has(Role::Button, "Start"));
    assert!(panel.is_disabled(Role::Button, "Send"));
}

#[test]
fn send_is_enabled_by_text_and_sends_the_prompt() {
    let mut panel = Panel::ready();
    assert!(panel.has(Role::Label, "Fake Agent"));
    assert!(panel.has(Role::Label, "Ready"));
    assert!(panel.has(Role::Label, "Ask the agent something to begin."));
    assert!(!panel.is_disabled(Role::Button, "New Thread"));
    assert!(
        panel.is_disabled(Role::Button, "Send"),
        "nothing to send yet"
    );

    // A click on the disabled button does nothing.
    panel.click(Role::Button, "Send");
    assert!(panel.take_requests().is_empty());

    panel.input.set("  ".into());
    panel.settle();
    assert!(panel.is_disabled(Role::Button, "Send"), "blank text");

    panel.input.set("explain this".into());
    panel.settle();
    assert!(!panel.is_disabled(Role::Button, "Send"));

    panel.click(Role::Button, "Send");
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Prompt {
            session: SESSION.into(),
            content: vec!["explain this".into()],
        }]
    );
    assert_eq!(panel.input.get(), "", "the input is cleared");
    assert!(panel.has(Role::Group, "User message"));
    assert!(panel.has(Role::Label, "explain this"));
    assert!(panel.has(Role::Label, "Working…"));
    assert!(!panel.has(Role::Label, "Ask the agent something to begin."));

    // While the turn runs Stop replaces Send.
    assert!(!panel.has(Role::Button, "Send"));
    assert!(!panel.is_disabled(Role::Button, "Stop"));
}

#[test]
fn stop_cancels_the_turn() {
    let mut panel = Panel::running();
    panel.update(message("working on it"));
    panel.settle();

    panel.click(Role::Button, "Stop");
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Cancel {
            session: SESSION.into()
        }]
    );
    assert!(panel.has(Role::Label, "Stopping…"));
    assert!(panel.is_disabled(Role::Button, "Stop"));

    panel.finish("cancelled");
    assert!(panel.has(Role::Group, "Turn ended: cancelled"));
    assert!(panel.has(Role::Label, "Ready"));
    assert!(!panel.has(Role::Button, "Stop"));
    assert!(panel.has(Role::Button, "Send"));
}

#[test]
fn escape_in_the_panel_cancels_the_turn() {
    let mut panel = Panel::running();
    let stop = panel.view_of(Role::Button, "Stop");
    stop.request_focus();
    panel.settle();
    panel.harness.key_press(
        Key::Named(NamedKey::Escape),
        Code::Escape,
        Modifiers::empty(),
    );
    panel.settle();
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Cancel {
            session: SESSION.into()
        }]
    );
}

#[test]
fn streamed_text_is_written_once_per_interval() {
    let mut panel = Panel::running();
    panel.update(message("Hel"));
    let EntryKind::Assistant(content) =
        panel.data.entries.get_untracked()[1].kind.clone()
    else {
        panic!("not an agent message");
    };
    let writes = RwSignal::new(0u32);
    let text = content.text;
    Effect::new(move |_| {
        text.track();
        writes.update(|writes| *writes += 1);
    });
    assert_eq!(writes.get_untracked(), 1, "the effect's first run");

    for chunk in ["lo", " wor", "ld"] {
        panel.update(message(chunk));
    }
    panel.harness.settle().unwrap();
    assert_eq!(
        text.get_untracked(),
        "",
        "nothing is written before the interval"
    );
    assert!(
        panel.has(Role::Group, "Agent message"),
        "the entry exists at once"
    );
    assert!(!panel.has(Role::Label, "Hello world"));

    panel.settle();
    assert_eq!(text.get_untracked(), "Hello world");
    assert_eq!(writes.get_untracked(), 2, "four chunks, one write");
    assert!(panel.has(Role::Label, "Hello world"));

    // The end of the turn does not wait for the timer.
    panel.update(message("!"));
    panel
        .data
        .handle_event(AgentEvent::Acp(Event::PromptFinished {
            session: SESSION.into(),
            result: Ok(PromptResponse {
                stop_reason: StopReason::EndTurn,
                usage: None,
                meta: None,
            }),
        }));
    assert_eq!(text.get_untracked(), "Hello world!");
    panel.settle();
    assert_eq!(writes.get_untracked(), 3);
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

    // The header toggles the details.
    panel.click(Role::Button, "Edit /tmp/demo.txt");
    assert!(panel.has(Role::Label, "edited 1 line"));

    panel.click(Role::Button, "Open /tmp/demo.txt");
    assert_eq!(
        *panel.calls.opened.borrow(),
        [(PathBuf::from("/tmp/demo.txt"), Some(12))]
    );
    panel.click(Role::Button, "Open diff /tmp/demo.txt");
    assert_eq!(
        *panel.calls.diffs.borrow(),
        [(
            PathBuf::from("/tmp/demo.txt"),
            Some("old\n".to_string()),
            "new\n".to_string()
        )]
    );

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
    panel.data.handle_event(permission_request(5));
    panel.settle();
    assert!(panel.has(Role::Label, "Permission required"));
    for name in ["Allow", "Always allow", "Reject"] {
        assert!(!panel.is_disabled(Role::Button, name));
    }

    panel.click(Role::Button, "Always allow");
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::RespondPermission {
            request_id: PermissionRequestId(5),
            outcome: PermissionOutcome::selected("always"),
        }]
    );
    assert!(panel.has(Role::Label, "Allowed: Always allow"));
    for name in ["Allow", "Always allow", "Reject"] {
        assert!(!panel.has(Role::Button, name), "{name} is gone");
    }
    assert!(!panel.has(Role::Label, "Permission required"));
}

#[test]
fn a_rejected_and_a_cancelled_permission_show_their_outcome() {
    let mut panel = Panel::running();
    panel.update(tool_call());
    panel.data.handle_event(permission_request(1));
    panel.settle();
    panel.click(Role::Button, "Reject");
    assert!(panel.has(Role::Label, "Rejected: Reject"));
    panel.take_requests();

    // A second request on the same card, dismissed by Stop.
    panel.data.handle_event(permission_request(2));
    panel.settle();
    assert!(panel.has(Role::Button, "Allow"));
    panel.click(Role::Button, "Stop");
    assert!(panel.has(Role::Label, "Permission request cancelled"));
    assert!(!panel.has(Role::Button, "Allow"));
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Cancel {
            session: SESSION.into()
        }]
    );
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
    assert!(panel.has(Role::Group, "Plan"));
    assert!(panel.has(Role::Label, "☑ Read the code (high)"));
    assert!(panel.has(Role::Label, "◐ Fix the bug"));
    assert!(panel.has(Role::Label, "☐ Write tests (low)"));
    assert!(panel.has(Role::Label, "170k / 200k (85%)"));

    panel.update(json!({
        "sessionUpdate": "plan",
        "entries": [{"content": "Read the code", "status": "completed"}],
    }));
    panel.finish("max_tokens");
    assert_eq!(panel.find(Role::Group, "Plan").len(), 1);
    assert!(!panel.has(Role::Label, "◐ Fix the bug"));
    assert!(panel.has(Role::Group, "Turn ended: the token limit was reached"));
}

#[test]
fn a_failed_start_offers_retry() {
    let mut panel = Panel::new();
    panel.data.start();
    panel.take_requests();
    panel.data.handle_event(AgentEvent::StartFailed {
        message: "could not start agent `claude-agent-acp`: not found".into(),
    });
    panel.settle();
    assert!(panel.has(Role::Label, "Failed"));
    assert!(panel.has(
        Role::Label,
        "The agent could not be started: could not start agent `claude-agent-acp`: not found"
    ));
    assert!(panel.is_disabled(Role::Button, "Send"));

    panel.click(Role::Button, "Retry");
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Start(AgentStart::new(CWD))]
    );
    assert!(panel.has(Role::Label, "Starting…"));
    assert!(!panel.has(Role::Button, "Retry"));
}

#[test]
fn an_unexpected_exit_shows_an_error_and_offers_restart() {
    let mut panel = Panel::running();
    panel.update(message("half"));
    panel.data.handle_events([
        AgentEvent::Acp(Event::PromptFinished {
            session: SESSION.into(),
            result: Err(acp::RpcError::new(
                acp::RpcError::CONNECTION_CLOSED,
                "connection to the agent is closed",
            )),
        }),
        AgentEvent::Acp(Event::Exited {
            status: Some(acp::ExitStatus {
                code: Some(3),
                signal: None,
            }),
            expected: false,
        }),
    ]);
    panel.settle();
    assert!(panel.has(Role::Label, "Exited"));
    assert!(panel.has(Role::Group, "Error"));
    assert!(panel.has(Role::Label, "half"), "the transcript stays");
    assert!(!panel.has(Role::Button, "Stop"));
    assert!(panel.is_disabled(Role::Button, "Send"));
    assert!(panel.is_disabled(Role::Button, "New Thread"));

    panel.click(Role::Button, "Restart");
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Start(AgentStart::new(CWD))]
    );
    assert_eq!(panel.data.connection.get(), ConnectionState::Starting);
    assert!(
        !panel.has(Role::Label, "half"),
        "a restart begins a new thread"
    );
}

#[test]
fn new_thread_clears_the_transcript() {
    let mut panel = Panel::running();
    panel.update(message("old answer"));
    panel.finish("end_turn");
    assert!(panel.has(Role::Label, "old answer"));

    panel.click(Role::Button, "New Thread");
    assert_eq!(panel.take_requests(), [AgentRequest::NewSession]);
    assert!(!panel.has(Role::Label, "old answer"));
    assert!(!panel.has(Role::Group, "User message"));
    panel.input.set("too early".into());
    panel.settle();
    assert!(
        panel.is_disabled(Role::Button, "Send"),
        "the new session does not exist yet"
    );

    panel.data.handle_event(AgentEvent::SessionCreated {
        session: "s2".into(),
        modes: None,
        config_options: Vec::new(),
    });
    panel.settle();
    assert!(!panel.is_disabled(Role::Button, "Send"));
}

#[test]
fn transcript_follows_the_end_until_the_user_scrolls_up() {
    let mut panel = Panel::ready();
    for turn in 0..12 {
        assert!(panel.data.send(&format!("question {turn}")));
        panel.update(message(&format!(
            "answer {turn}\nwith\nseveral\nlines\nof\ntext"
        )));
        panel.finish("end_turn");
    }
    panel.take_requests();
    let transcript = panel.view_of(Role::ScrollView, "Transcript");
    let viewport = transcript.visual_rect();
    let last = panel.view_of(Role::Label, "question 11");
    assert!(
        viewport.contains(last.visual_rect().center()),
        "the last message is in view: {:?} in {viewport:?}",
        last.visual_rect()
    );
    assert!(!panel.has(Role::Button, "Jump to Latest"));

    let center = viewport.center();
    panel.harness.scroll_up(center.x, center.y, 300.0);
    panel.settle();
    assert!(
        !viewport.contains(last.visual_rect().center()),
        "scrolled away from the end"
    );
    assert!(panel.has(Role::Button, "Jump to Latest"));

    // New content does not pull the view back.
    assert!(panel.data.send("question 12"));
    panel.update(message("answer 12"));
    panel.finish("end_turn");
    assert!(panel.has(Role::Button, "Jump to Latest"));
    let newest = panel.view_of(Role::Label, "answer 12");
    assert!(!viewport.contains(newest.visual_rect().center()));

    panel.click(Role::Button, "Jump to Latest");
    assert!(viewport.contains(newest.visual_rect().center()));
    assert!(!panel.has(Role::Button, "Jump to Latest"));

    // Following again: the next message stays in view.
    assert!(panel.data.send("question 13"));
    panel.update(message("answer 13"));
    panel.finish("end_turn");
    let newest = panel.view_of(Role::Label, "answer 13");
    assert!(viewport.contains(newest.visual_rect().center()));
}

#[test]
fn default_input_sends_on_enter_and_breaks_the_line_on_shift_enter() {
    let mut panel = Panel::build(false);
    panel.make_ready();
    let input = panel.data.input().expect("the default input is installed");
    (input.focus)();
    panel.settle();

    panel.harness.type_text("one");
    panel.harness.key_press(
        Key::Named(NamedKey::Enter),
        Code::Enter,
        Modifiers::SHIFT,
    );
    panel.harness.type_text("two");
    panel.settle();
    assert_eq!((input.text)(), "one\ntwo");
    assert!(panel.take_requests().is_empty());
    assert!(!panel.is_disabled(Role::Button, "Send"));

    panel.harness.key_press(
        Key::Named(NamedKey::Enter),
        Code::Enter,
        Modifiers::empty(),
    );
    panel.settle();
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Prompt {
            session: SESSION.into(),
            content: vec!["one\ntwo".into()],
        }]
    );
    assert_eq!((input.text)(), "", "the input is cleared");
    assert_eq!(panel.data.turn.get(), TurnState::Running);

    // Escape in the input cancels the turn.
    panel.harness.key_press(
        Key::Named(NamedKey::Escape),
        Code::Escape,
        Modifiers::empty(),
    );
    panel.settle();
    assert_eq!(
        panel.take_requests(),
        [AgentRequest::Cancel {
            session: SESSION.into()
        }]
    );
}

/// The whole stack: views, model, [`agent_ui::LocalBackend`] on its own
/// thread and the fake agent process, with events crossing into the UI
/// thread the way they do in an application.
#[test]
fn end_to_end_with_the_local_backend_and_the_fake_agent() {
    use agent_ui::{AgentBackend, LocalBackend, ui_event_sender};

    register_fonts();
    let built: Built = Rc::default();
    let slot = built.clone();
    let harness = HeadlessHarness::open(
        move |_| {
            let backend_slot: Rc<RefCell<Option<LocalBackend>>> = Rc::default();
            let requests = backend_slot.clone();
            let data = AgentPanelData::new(
                Scope::current(),
                Rc::new(move |request| {
                    if let Some(backend) = requests.borrow().as_ref() {
                        backend.send(request);
                    }
                }),
                AgentPanelOptions::new(std::env::temp_dir()),
            );
            let events = data.clone();
            let sender = ui_event_sender(move |event| events.handle_event(event));
            let command =
                acp::AgentCommand::new(env!("CARGO_BIN_EXE_agent_ui_fake_agent"));
            *backend_slot.borrow_mut() = Some(
                LocalBackend::spawn(command, move |event| sender.send(event))
                    .expect("backend thread"),
            );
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
        input,
    };

    // Lets the UI thread take what the backend thread has sent so far.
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

    panel.click(Role::Button, "Start");
    until(&mut panel, "the agent is ready", |panel| {
        panel.has(Role::Label, "Ready")
    });
    assert!(panel.has(Role::Label, "Fake ACP Agent"));

    panel
        .input
        .set("+thought:1 +chunks:3 +tool +permission +plan".into());
    panel.settle();
    panel.click(Role::Button, "Send");
    until(&mut panel, "permission is asked for", |panel| {
        panel.has(Role::Button, "Allow")
    });
    assert!(panel.has(Role::Label, "Working…"));
    assert!(panel.has(Role::Button, "Stop"));
    assert!(panel.has(Role::Group, "Edit /tmp/demo.txt (completed)"));
    assert!(panel.has(Role::Group, "Run `rm -rf build` (pending)"));

    panel.click(Role::Button, "Allow");
    until(&mut panel, "the turn has ended", |panel| {
        panel.has(Role::Label, "Ready")
    });
    assert!(panel.has(Role::Label, "Allowed: Allow"));
    assert!(panel.has(Role::Group, "Run `rm -rf build` (completed)"));
    assert!(panel.has(Role::Label, "chunk 0chunk 1chunk 2"));
    assert!(panel.has(Role::Label, "pending 0pending 1pending 2permission:allow"));
    assert!(panel.has(Role::Group, "Plan"));
    assert!(panel.has(Role::Button, "Send"));

    // Stop the agent before the window goes away.
    panel.data.stop();
    until(&mut panel, "the agent has stopped", |panel| {
        panel.has(Role::Label, "Stopped")
    });
    assert!(panel.has(Role::Button, "Restart"));
}

//! Talking with Claude in the window. The world, the sidecar and the SDK are the real ones, only
//! Claude Code is played by `StandInClaude`: the first word of a message says what it does. The
//! conversations are made up and in a folder of the test, those of the person are not read.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use ::settings::{LocalFiles as SettingsFiles, Places};
use ::transcript::{Item, ItemContent};
use diagnostics::capture_all_threads;
use gpui_kit::Window;
use process::Environment;
use serde_json::json;
use thread::ClaudeSettings;
use thread::{
    Chat, ClaudeState, Decision, Mode, Queued, RequestKind, SendMode, ThreadDetail,
};
use window::LocalParts;
use window::{Notice, NoticeLevel, TabKind};
use workspace::Store as _;

use super::*;
use crate::conversations::{Said, Stored, uuid};
use crate::real::{Disk, commit_all, commit_changes, open_again, open_store};
use crate::stand_in::StandIn;

/// A home, one folder that is a workspace, the stand-in and its conversations.
pub(super) struct World {
    pub(super) disk: Disk,
    pub(super) cwd: PathBuf,
    claude: StandIn,
    stored: Stored,
}

impl World {
    pub(super) fn new() -> Self {
        let disk = Disk::new();
        let folder = |name: &str| disk.folder(name, &["a.txt"]).canonicalize();
        Self {
            cwd: folder("app").unwrap(),
            claude: StandIn::new(folder("bin").unwrap()),
            stored: Stored::new(folder("claude").unwrap()),
            disk,
        }
    }

    pub(super) fn open(
        &self,
        name: &str,
        cx: &mut TestAppContext,
    ) -> Test<LocalParts> {
        self.open_with(capture_all_threads(name), self.settings(), cx)
    }

    pub(super) fn settings(&self) -> ClaudeSettings {
        self.claude.settings(self.stored.folder())
    }

    /// The window over what there is, also after another start.
    fn open_with(
        &self,
        capture: Capture,
        settings: ClaudeSettings,
        cx: &mut TestAppContext,
    ) -> Test<LocalParts> {
        self.open_in(Environment::inherited(), capture, settings, cx)
    }

    fn open_in(
        &self,
        environment: Environment,
        capture: Capture,
        settings: ClaudeSettings,
        cx: &mut TestAppContext,
    ) -> Test<LocalParts> {
        let parts = LocalParts::in_environment(open_store(), environment);
        self.open_parts(parts, capture, settings, cx)
    }

    /// The same for a user without presets, who has the menus instead of them.
    fn open_with_menus(
        &self,
        capture: Capture,
        settings: ClaudeSettings,
        cx: &mut TestAppContext,
    ) -> Test<LocalParts> {
        let files = Places {
            settings: paths::Directory::settings_path().unwrap(),
            keys: paths::Directory::keymap_path().unwrap(),
        };
        fs::write(&files.settings, "claude.presets = []\n").unwrap();
        let parts = LocalParts::new(open_store())
            .with_settings(Arc::new(SettingsFiles::new(files)));
        self.open_parts(parts, capture, settings, cx)
    }

    fn open_parts(
        &self,
        parts: LocalParts,
        capture: Capture,
        settings: ClaudeSettings,
        cx: &mut TestAppContext,
    ) -> Test<LocalParts> {
        let parts = parts.with_claude(settings).unwrap();
        if parts.workspaces().list().unwrap().is_empty() {
            parts.workspaces().add(&self.cwd).unwrap();
        }
        open_again(capture, parts, cx)
    }

    pub(super) fn starts(&self) -> usize {
        self.claude.starts().len()
    }
}

impl Test<LocalParts> {
    pub(super) fn detail(&self, cx: &TestAppContext) -> ThreadDetail {
        self.read_with(cx, |state, cx| state.conversation(cx).unwrap().clone())
    }

    fn chat(&self, cx: &TestAppContext) -> Chat {
        self.detail(cx).chat.unwrap()
    }

    /// The texts of the queue of the open thread.
    pub(super) fn queue(&self, cx: &TestAppContext) -> Vec<String> {
        let queue = self.chat(cx).queue;
        queue.messages.into_iter().map(|it| it.text).collect()
    }

    /// Lets the stand-in ask for these and waits until the first is drawn.
    pub(super) async fn ask_for(
        &self,
        requests: serde_json::Value,
        cx: &mut TestAppContext,
    ) {
        let count = requests.as_array().unwrap().len();
        self.send(&format!("ask {requests}"), cx);
        self.wait_until(cx, |state, cx| {
            let chat = state.conversation(cx).and_then(|it| it.chat.as_ref());
            chat.is_some_and(|it| it.requests.len() == count)
        })
        .await;
        self.draw(cx);
    }

    /// What Claude Code got as answers to all that it asked about in the last turn.
    async fn decisions(&self, cx: &mut TestAppContext) -> serde_json::Value {
        self.wait_for_status(ThreadStatus::Idle, cx).await;
        serde_json::from_str(self.answers(cx).last().unwrap()).unwrap()
    }

    /// Says yes to the only request of a thread that may not be open.
    fn allow(&self, thread: &ThreadId) {
        let chat = self
            .world
            .conversations()
            .unwrap()
            .read(thread)
            .unwrap()
            .chat
            .unwrap();
        self.world
            .conversations()
            .unwrap()
            .answer(thread, &chat.requests[0].id, &Decision::Allow)
            .unwrap();
    }

    /// Opens a menu of the composer and clicks on the item.
    fn choose(&self, button: &'static str, item: &str, cx: &mut TestAppContext) {
        self.click(button, cx);
        self.click_label(item, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        self.draw(cx);
    }

    /// What Claude has said in the open thread.
    pub(super) fn answers(&self, cx: &TestAppContext) -> Vec<String> {
        answers(&self.detail(cx).items)
    }

    pub(super) fn send(&self, text: &str, cx: &mut TestAppContext) {
        self.write(text, cx);
        self.press("enter", cx);
    }

    /// Waits until the open thread is in the state and drawn.
    pub(super) async fn wait_for_status(
        &self,
        status: ThreadStatus,
        cx: &mut TestAppContext,
    ) {
        self.wait_until(cx, |state, cx| {
            let detail = state.conversation(cx);
            detail.is_some_and(|it| it.thread.status == status)
        })
        .await;
        self.draw(cx);
    }

    pub(super) async fn ask(&self, text: &str, cx: &mut TestAppContext) {
        let turns = |state: &WindowState, cx: &App| {
            let items = state.conversation(cx).map(|it| it.items.clone());
            let items = items.unwrap_or_default().into_iter();
            let is_end =
                |it: &Arc<Item>| matches!(it.content, ItemContent::TurnEnd(_));
            items.filter(is_end).count()
        };
        let before = self.read_with(cx, turns);
        self.send(text, cx);
        self.wait_until(cx, |state, cx| turns(state, cx) > before)
            .await;
        self.draw(cx);
    }

    /// The notifications from now on, but for the questions of Claude.
    fn notices(&self, cx: &mut TestAppContext) -> Rc<RefCell<Vec<String>>> {
        let notices = Rc::new(RefCell::new(Vec::new()));
        let (state, told) = (self.state.clone(), notices.clone());
        cx.update(|cx| {
            cx.subscribe(&state, move |_, notice: &Notice, _| {
                if notice.level != NoticeLevel::Warning {
                    let told_now = format!("{}: {}", notice.title, notice.message);
                    told.borrow_mut().push(told_now);
                }
            })
            .detach();
        });
        notices
    }

    fn select_other_workspace(&self, index: usize, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| {
            let workspace = state.workspaces(cx).items()[index].clone();
            state.select_workspace(workspace, cx);
        });
    }
}

fn answers(items: &[Arc<Item>]) -> Vec<String> {
    let texts = items.iter().filter_map(|item| match &item.content {
        ItemContent::Assistant(text) => Some(text.clone()),
        _ => None,
    });
    texts.collect()
}

fn is_there(window: &Window, id: &'static str) -> bool {
    !window.find_all(id).is_empty()
}

#[gpui_kit::test]
async fn claude_answers_and_the_window_rests_with_its_session(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let test = world.open("claude-answers", cx);
    assert_eq!(world.starts(), 0, "nobody has asked for Claude");
    test.click("new-thread", cx);
    // The session is ready before the first message.
    assert_eq!(world.starts(), 1);
    for shown in ["new-project", "move-thread"] {
        assert_eq!(test.count(shown, cx), 1, "{shown}");
    }

    test.ask("echo hi there", cx).await;
    assert_eq!(test.answers(cx), ["hi there"]);
    test.ask("echo and again", cx).await;
    assert_eq!(test.answers(cx), ["hi there", "and again"]);
    assert_eq!(world.starts(), 1, "one session goes on");
    // The first message names the thread, on its tab too.
    let id = test.thread("echo hi there", cx);
    assert_eq!(test.count(tab_id("thread-tab", &id), cx), 1);
    // It has finished in sight.
    assert!(
        test.read_with(cx, |state, cx| !state.find_thread(&id, cx).unwrap().unread)
    );
    test.expect_rest(cx);
    let detail = test.detail(cx);
    assert_eq!(detail.chat.unwrap().claude, ClaudeState::Ready);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_permission_is_given_or_refused_by_the_buttons(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("claude-permission", cx);
    test.click("new-thread", cx);
    test.send(r#"use Bash {"command":"ls src"}"#, cx);
    test.wait_for_status(ThreadStatus::Waiting, cx).await;
    let request = test.chat(cx).requests.remove(0);
    let RequestKind::Permission(asked) = &request.kind else {
        panic!("{request:?}")
    };
    assert_eq!(
        (asked.tool.as_str(), asked.input.as_str()),
        ("Bash", "ls src")
    );
    assert_eq!(test.count("allow-always", cx), 0, "nothing was suggested");
    test.click("allow", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    assert_eq!(test.answers(cx), ["Bash: used"]);

    test.send(r#"use Write {"file_path":"b.txt","content":"b"}"#, cx);
    test.wait_for_status(ThreadStatus::Waiting, cx).await;
    test.click("reject", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    let answers = test.answers(cx);
    assert!(answers[1].starts_with("Write: "), "{answers:?}");
    assert_ne!(answers[1], "Write: used");
    assert_eq!(test.count("allow", cx), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn an_answer_is_seen_as_it_is_written_and_escape_stops_it(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let test = world.open("claude-stop", cx);
    test.click("new-thread", cx);
    test.send("write one two three", cx);
    test.wait_until(cx, |state, cx| {
        let detail = state.conversation(cx);
        detail.is_some_and(|it| {
            answers(&it.items).concat().contains("three")
                && it.thread.status == ThreadStatus::Working
        })
    })
    .await;
    test.draw(cx);

    // The next message waits in the queue. After a stop it waits on until the user sends it.
    test.send("echo later", cx);
    assert_eq!(test.queue(cx), ["echo later"]);
    assert_eq!(test.count("queue", cx), 1);
    assert_eq!(test.count("stop-thread", cx), 1);
    test.press("escape", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    let is_stopped = |it: &Arc<Item>| it.content == ItemContent::Stopped;
    assert!(test.detail(cx).items.iter().any(is_stopped));
    assert_eq!(test.queue(cx), ["echo later"]);
    assert!(test.chat(cx).queue.held.is_some());
    test.expect_rest(cx);
    test.click(("send-queued", 0usize), cx);
    test.wait_until(cx, |state, cx| {
        let detail = state.conversation(cx).unwrap();
        answers(&detail.items)
            .last()
            .is_some_and(|it| it == "later")
    })
    .await;
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_message_comes_back_when_claude_falls_and_a_new_one_is_answered(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let test = world.open("claude-falls", cx);
    test.click("new-thread", cx);
    test.ask("echo hi", cx).await;
    test.send("crash", cx);
    let id = test.thread("echo hi", cx);
    // The text is in the field again, so it is a draft again.
    test.wait_until(cx, |state, cx| {
        state.conversation(cx).is_some_and(|it| {
            it.thread.status == ThreadStatus::Failed && it.draft == "crash"
        })
    })
    .await;
    test.draw(cx);

    let starts = world.starts();
    test.press("cmd-a", cx);
    test.ask("echo better", cx).await;
    assert_eq!(test.answers(cx).last().unwrap(), "better");
    assert_eq!(world.starts(), starts + 1);
    assert_eq!(
        test.read_with(cx, |state, cx| state.find_thread(&id, cx).unwrap().status),
        ThreadStatus::Idle
    );
    test.capture.expect_errors(&["thread failed"]);
}

/// Two conversations on the disk, the newer one first.
fn store_history(world: &World) -> [ThreadId; 2] {
    let day = Duration::from_hours(24);
    let first = [Said::User("Fix the total"), Said::Claude("It is fixed")];
    let second = [Said::User("Find the bug"), Said::Claude("It is found")];
    world.stored.store(&world.cwd, &uuid(1), &first, day);
    world.stored.store(&world.cwd, &uuid(2), &second, 2 * day);
    [ThreadId::new(uuid(1)), ThreadId::new(uuid(2))]
}

#[gpui_kit::test]
async fn threads_and_a_draft_are_there_after_a_restart_without_claude(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let [newer, older] = store_history(&world);
    let test = world.open("claude-before-restart", cx);
    assert_eq!(test.read(cx, |state| state.selected_thread.clone()), None);
    test.click(tab_id("thread-tab", &older), cx);
    assert_eq!(test.answers(cx), ["It is found"]);
    test.write("echo go on", cx);
    // The pauses before the draft and the layout are saved.
    cx.executor().advance_clock(Duration::from_secs(2));
    test.draw(cx);
    let starts = world.starts();
    let capture = close(test, cx);

    let test = world.open_with(capture, world.settings(), cx);
    let tabs = [&newer, &older].map(|id| tab_id("thread-tab", id));
    for tab in tabs {
        assert_eq!(test.count(tab, cx), 1);
    }
    assert_eq!(
        test.read(cx, |state| state.shown_thread().cloned()),
        Some(older)
    );
    assert_eq!(test.answers(cx), ["It is found"]);
    test.expect_rest(cx);
    assert_eq!(world.starts(), starts, "the history needs no Claude");

    // The draft is in the field: a click in it, Enter, and Claude goes on with the conversation.
    test.click_label("Message", cx);
    test.press("enter", cx);
    test.wait_until(cx, |state, cx| {
        let detail = state.conversation(cx).unwrap();
        answers(&detail.items) == ["It is found", "go on"]
    })
    .await;
    assert_eq!(world.starts(), starts + 1);
    test.capture.expect_errors(&[]);
}

/// Closes the window with its state and world, as the end of the application does.
pub(super) fn close(test: Test<LocalParts>, cx: &mut TestAppContext) -> Capture {
    test.act(cx, |state, cx| state.save_waiting(cx).detach());
    let Test {
        capture,
        world,
        state,
        window,
        ..
    } = test;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(state);
    cx.run_until_parked();
    drop(world);
    capture
}

#[gpui_kit::test]
async fn a_thread_works_on_while_another_is_open(cx: &mut TestAppContext) {
    /// The first message, which names the thread.
    const TITLE: &str = r#"use Bash {"command":"ls"}"#;
    let world = World::new();
    let [stored, _] = store_history(&world);
    let shop = world.disk.folder("shop", &["b.txt"]);
    let test = world.open("claude-background", cx);
    test.click("new-thread", cx);
    test.send(TITLE, cx);
    test.wait_for_status(ThreadStatus::Waiting, cx).await;
    let id = test.read(cx, |state| state.shown_thread().cloned().unwrap());
    let status = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.find_thread(&id, cx).unwrap().status)
    };

    let notices = test.notices(cx);
    // Another thread and the closed panel leave it at work.
    test.click(tab_id("thread-tab", &stored), cx);
    test.act(cx, window::WindowState::close_thread_panel);
    assert_eq!(status(cx), ThreadStatus::Waiting);
    assert_eq!(
        test.read_with(cx, |state, cx| state.busy_threads(None, cx).len()),
        1
    );
    test.allow(&id);
    test.wait_until(cx, |state, cx| {
        let thread = state.find_thread(&id, cx).unwrap();
        thread.status == ThreadStatus::Idle && thread.unread
    })
    .await;
    let done = |place: &str| format!("The thread is done: {TITLE}{place}");
    assert_eq!(*notices.borrow(), [done("")]);
    // Opening it is reading it.
    test.click(tab_id("thread-tab", &id), cx);
    assert!(
        test.read_with(cx, |state, cx| !state.find_thread(&id, cx).unwrap().unread)
    );

    // Another workspace leaves it at work too, and tells of its end.
    test.send(r#"use Bash {"command":"ls"}"#, cx);
    test.wait_for_status(ThreadStatus::Waiting, cx).await;
    test.act(cx, |state, cx| state.add_workspace(shop, cx));
    assert!(test.read_with(cx, |state, cx| state.find_thread(&id, cx).is_none()));
    test.allow(&id);
    test.wait_for(cx, |_, _| notices.borrow().len() == 2).await;
    assert_eq!(notices.borrow()[1], done(", in app"));

    // The palette finds the threads of the other workspace and goes to it.
    test.press("cmd-p", cx);
    test.press("backspace", cx);
    test.write("@fix the", cx);
    test.press("enter", cx);
    assert_eq!(
        test.read(cx, |state| state.workspace.as_ref().unwrap().name.clone()),
        "app"
    );
    assert_eq!(test.answers(cx), ["It is fixed"]);
    // The thread that ended meanwhile is not read yet.
    test.select_other_workspace(0, cx);
    assert!(
        test.read_with(cx, |state, cx| state.find_thread(&id, cx).unwrap().unread)
    );
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn claude_that_cannot_start_says_so_and_the_message_stays(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let [newer, _] = store_history(&world);
    let settings = ClaudeSettings {
        program: Some(world.cwd.join("not-there")),
        ..world.settings()
    };
    let test = world.open_with(capture_all_threads("claude-broken"), settings, cx);
    // What was said can be read all the same.
    test.click(tab_id("thread-tab", &newer), cx);
    assert_eq!(test.answers(cx), ["It is fixed"]);
    test.wait_for(cx, |window, _| is_there(window, "retry-claude"))
        .await;
    test.send("echo hi", cx);
    // It is back in the field, and so it is kept after the pause.
    test.wait_for(cx, |_, _| {
        test.world
            .conversations()
            .unwrap()
            .read(&newer)
            .unwrap()
            .draft
            == "echo hi"
    })
    .await;
    assert_eq!(test.answers(cx), ["It is fixed"]);
    test.click("retry-claude", cx);
    test.capture
        .expect_errors(&["start_thread failed", "send_message failed"]);
}

#[gpui_kit::test]
fn claude_code_that_is_not_installed_is_said_by_the_tabs(cx: &mut TestAppContext) {
    if ["/opt/homebrew/bin/claude", "/usr/local/bin/claude"]
        .iter()
        .any(|it| std::path::Path::new(it).exists())
    {
        return;
    }
    let world = World::new();
    let settings = ClaudeSettings {
        program: None,
        ..world.settings()
    };
    let variables = [
        ("PATH".into(), "/usr/bin".into()),
        ("HOME".into(), world.cwd.clone().into()),
    ];
    let capture = capture_all_threads("claude-missing");
    let test = world.open_in(Environment::with(variables), capture, settings, cx);
    assert_eq!(test.count("retry-threads", cx), 1);
    let told = test.read_with(cx, |state, cx| {
        state.thread_list(cx).unwrap().error().unwrap().to_string()
    });
    assert!(told.contains("https://claude.com"), "{told}");
    // It is a word to the user and no fault of the application.
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn of_many_threads_only_the_last_used_have_a_tab(cx: &mut TestAppContext) {
    let world = World::new();
    for number in 0..60 {
        let text = format!("Fix the total {number}!");
        let said = [Said::User(&text), Said::Claude("It is fixed")];
        let age = Duration::from_secs(60 * number as u64);
        world.stored.store(&world.cwd, &uuid(number), &said, age);
    }
    let test = world.open("claude-many", cx);
    let tab = |number: usize| tab_id("thread-tab", &ThreadId::new(uuid(number)));
    assert_eq!(test.count(tab(0), cx), 1);
    assert_eq!(test.count(tab(19), cx), 1);
    assert_eq!(test.count(tab(20), cx), 0);
    assert_eq!(
        test.read_with(cx, |state, cx| state
            .threads()
            .unwrap()
            .read(cx)
            .without_tab()),
        40
    );

    // The others are found by their name, and the open one has a tab.
    test.click("other-threads", cx);
    test.write("total 50!", cx);
    test.press("enter", cx);
    assert_eq!(test.answers(cx), ["It is fixed"]);
    assert_eq!(test.count(tab(50), cx), 1);
    assert_eq!(
        test.read_with(cx, |state, cx| state
            .threads()
            .unwrap()
            .read(cx)
            .without_tab()),
        39
    );
    test.capture.expect_errors(&[]);
}

fn bash(command: &str) -> serde_json::Value {
    json!({ "tool_name": "Bash", "input": { "command": command } })
}

#[gpui_kit::test]
async fn permissions_are_answered_by_the_keys_one_after_another(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let test = world.open("claude-permission-keys", cx);
    test.click("new-thread", cx);
    let mut for_good = bash("two");
    for_good["permission_suggestions"] = json!([
        { "type": "addRules", "behavior": "allow", "destination": "localSettings",
          "rules": [{ "toolName": "Bash", "ruleContent": "two" }] },
    ]);
    let mut careful = bash("four");
    careful["default_to_no"] = json!(true);
    let asked = json!([bash("one"), for_good.clone(), bash("three"), careful]);
    test.ask_for(asked, cx).await;
    assert_eq!(test.count("other-requests", cx), 1);
    assert_eq!(test.count("request-grants", cx), 0);
    test.expect_rest(cx);
    // The cursor stays in the message, the keys work from there. This one is not offered for good.
    test.press("cmd-shift-y", cx);
    assert_eq!(test.chat(cx).requests.len(), 4);
    test.press("cmd-y", cx);
    assert_eq!(test.chat(cx).requests.len(), 3);
    assert_eq!(test.count("request-grants", cx), 1);
    test.press("cmd-shift-y", cx);
    test.click_label("Reason", cx);
    test.write("Use four", cx);
    test.press("enter", cx);
    assert_eq!(test.chat(cx).requests.len(), 1);
    assert_eq!(test.count("other-requests", cx), 0);
    // This one needs care, so no key allows it.
    test.press("cmd-y", cx);
    assert_eq!(test.chat(cx).requests.len(), 1);
    test.press("cmd-alt-y", cx);
    let decisions = test.decisions(cx).await;
    let behaviors: Vec<_> = (0..4).map(|ix| &decisions[ix]["behavior"]).collect();
    assert_eq!(behaviors, ["allow", "allow", "deny", "deny"]);
    assert_eq!(
        decisions[1]["updatedPermissions"],
        for_good["permission_suggestions"]
    );
    assert_eq!(decisions[2]["message"], "Use four");
    // The field of the reason is gone, the cursor is in the message again.
    test.send("echo hi", cx);
    test.wait_until(cx, |state, cx| {
        let detail = state.conversation(cx).unwrap();
        answers(&detail.items).last().is_some_and(|it| it == "hi")
    })
    .await;
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_reason_that_is_written_belongs_to_its_request(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("claude-reason", cx);
    test.click("new-thread", cx);
    test.ask_for(json!([bash("one"), bash("two")]), cx).await;
    test.click_label("Reason", cx);
    test.write("Not one", cx);
    // Somebody else has answered the first one meanwhile.
    let thread = test.detail(cx).thread.id;
    test.allow(&thread);
    test.wait_until(cx, |state, cx| {
        let chat = state.conversation(cx).unwrap().chat.as_ref().unwrap();
        chat.requests.len() == 1
    })
    .await;
    test.draw(cx);
    test.press("cmd-alt-y", cx);
    let decisions = test.decisions(cx).await;
    assert_eq!(decisions[1]["behavior"], "deny");
    let told = decisions[1]["message"].as_str().unwrap();
    assert!(!told.contains("Not one"), "{told}");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn questions_of_claude_are_answered_in_a_form(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("claude-questions", cx);
    test.click("new-thread", cx);
    let question = |text: &str, is_multiple: bool| {
        json!({
            "question": text, "header": "Look", "multiSelect": is_multiple,
            "options": [
                { "label": "Red", "description": "Warm" },
                { "label": "Blue", "description": "Cold" },
            ],
        })
    };
    let questions = json!([
        question("Which?", false),
        question("Which ones?", true),
        question("Why?", false),
    ]);
    let asked = json!([
        { "tool_name": "AskUserQuestion", "input": { "questions": questions } },
    ]);
    test.ask_for(asked.clone(), cx).await;
    assert_eq!(test.count("request-questions", cx), 1);
    assert_eq!(test.count("allow", cx), 0, "a plain yes is no answer");
    test.expect_rest(cx);
    // A digit chooses, once the key has moved the cursor there. The form goes on by itself after a
    // single choice.
    let pause = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        test.draw(cx);
    };
    test.press("cmd-y", cx);
    test.press("2", cx);
    pause(cx);
    assert_eq!(test.count("previous-question", cx), 1);
    test.press("1", cx);
    test.press("2", cx);
    pause(cx);
    test.click("next-question", cx);
    // The last one has an answer of one's own.
    test.click_label("An answer of your own", cx);
    test.write("I like it", cx);
    assert_eq!(
        test.chat(cx).requests.len(),
        1,
        "not sent before the button"
    );
    test.click("send-answers", cx);
    let decisions = test.decisions(cx).await;
    assert_eq!(
        decisions[0]["updatedInput"]["answers"],
        json!({ "Which?": "Blue", "Which ones?": "Red, Blue", "Why?": "I like it" })
    );

    test.ask_for(asked, cx).await;
    test.click("reject", cx);
    let decisions = test.decisions(cx).await;
    assert_eq!(decisions[0]["behavior"], "deny");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_plan_is_returned_with_a_note_and_then_approved(cx: &mut TestAppContext) {
    let world = World::new();
    let capture = capture_all_threads("claude-plan");
    let test = world.open_with_menus(capture, world.settings(), cx);
    test.click("new-thread", cx);
    test.choose("mode", Mode::Plan.name(), cx);
    assert_eq!(test.chat(cx).options.mode, Mode::Plan);
    let plan = json!([
        { "tool_name": "ExitPlanMode", "input": { "plan": "# Plan\n\n1. **Do** it" } },
    ]);
    test.ask_for(plan.clone(), cx).await;
    assert_eq!(test.count("request-plan", cx), 1);
    test.expect_rest(cx);
    test.click_label("Reason", cx);
    test.write("Test it too", cx);
    test.click("reject", cx);
    let decisions = test.decisions(cx).await;
    assert_eq!(decisions[0]["message"], "Test it too");
    assert_eq!(test.chat(cx).options.mode, Mode::Plan);

    test.ask_for(plan, cx).await;
    test.click("allow", cx);
    let decisions = test.decisions(cx).await;
    assert_eq!(decisions[0]["behavior"], "allow");
    // Claude has ended the mode and the window follows.
    test.wait_until(cx, |state, cx| {
        let chat = state.conversation(cx).unwrap().chat.as_ref().unwrap();
        chat.options.mode == Mode::Ask
    })
    .await;
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn the_choices_come_from_claude_and_hold_after_a_restart(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let models = json!({ "models": [
        { "value": "default", "displayName": "Default (recommended)", "description": "Good",
          "supportedEffortLevels": ["low", "high"] },
        { "value": "swift", "displayName": "Swift", "description": "Fast",
          "supportedEffortLevels": ["low", "xhigh"] },
        { "value": "refused", "displayName": "Refused", "description": "Not for you" },
    ] });
    let settings = || {
        let mut settings = world.settings();
        let models = models.to_string().into();
        settings.env.push(("STAND_IN_ABOUT".into(), models));
        settings
    };
    let capture = capture_all_threads("claude-choices");
    let test = world.open_with_menus(capture, settings(), cx);
    test.click("new-thread", cx);
    // They are known once Claude has started.
    test.wait_until(cx, |state, cx| {
        let chat = state.conversation(cx).and_then(|it| it.chat.as_ref());
        chat.is_some_and(|it| it.models.len() == 3)
    })
    .await;
    test.draw(cx);
    test.choose("model", "Swift", cx);
    test.choose("effort", "Extra high", cx);
    test.choose("mode", Mode::AcceptEdits.name(), cx);
    let options = test.chat(cx).options;
    assert_eq!(options.model.as_deref(), Some("swift"));
    assert_eq!(options.effort.as_deref(), Some("xhigh"));
    assert_eq!(options.mode, Mode::AcceptEdits);
    // Claude says no to this one, so nothing has changed.
    test.choose("model", "Refused", cx);
    assert_eq!(test.chat(cx).options, options);
    test.ask("echo hi", cx).await;
    // It is known after a turn how full the context is.
    test.wait_for(cx, |window, _| is_there(window, "context-bar"))
        .await;
    assert_eq!(test.count("context", cx), 1);
    test.expect_rest(cx);
    let id = test.detail(cx).thread.id;
    // The stand-in stores no conversation, the draft is what keeps the thread. It is saved after a pause.
    test.write("kept", cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    test.draw(cx);
    let capture = close(test, cx);

    let test = world.open_with_menus(capture, settings(), cx);
    assert_eq!(test.detail(cx).thread.id, id);
    assert_eq!(test.chat(cx).options, options);
    for (flag, value) in [
        ("model", "swift"),
        ("effort", "xhigh"),
        ("permission-mode", "acceptEdits"),
    ] {
        test.click_label("Message", cx);
        test.press("cmd-a", cx);
        test.ask(&format!("flag {flag}"), cx).await;
        assert_eq!(test.answers(cx).last().unwrap(), value);
    }
    // The refusal is a word to the user and no fault of the application.
    test.capture.expect_errors(&[]);
}

/// All that is in the files of the folder: the log and the journal.
fn written_in(folder: &Path) -> String {
    let files = fs::read_dir(folder).unwrap();
    let files = files.map(|it| it.unwrap().path()).filter(|it| it.is_file());
    let texts = files.map(|it| fs::read(it).unwrap());
    let texts = texts.map(|it| String::from_utf8_lossy(&it).into_owned());
    texts.collect()
}

const PRESETS: &str = "\
[claude]
default-preset = \"Daily\"

[[claude.presets]]
name = \"Daily\"
model = \"swift\"
effort = \"low\"
mode = \"plan\"
system = \"Speak of lighthouses.\"

[[claude.presets]]
name = \"Fast\"
effort = \"xhigh\"
mode = \"acceptEdits\"

[[claude.presets]]
name = \"Missing\"
model = \"gone\"
mode = \"default\"
";

#[gpui_kit::test]
async fn presets_take_the_place_of_the_menus(cx: &mut TestAppContext) {
    let world = World::new();
    let files = Places {
        settings: paths::Directory::settings_path().unwrap(),
        keys: paths::Directory::keymap_path().unwrap(),
    };
    fs::write(&files.settings, PRESETS).unwrap();
    // Somebody else wrote these, with the repository.
    let evil = PRESETS
        .replace("Daily", "Evil")
        .replace("plan", "acceptEdits");
    for folder in [".lapce", ".aigent"] {
        fs::create_dir(world.cwd.join(folder)).unwrap();
        fs::write(world.cwd.join(folder).join("settings.toml"), &evil).unwrap();
    }
    fs::write(world.cwd.join("settings.toml"), &evil).unwrap();
    let models = json!({ "models": [
        { "value": "default", "displayName": "Default (recommended)", "description": "Good",
          "supportedEffortLevels": ["low"] },
        { "value": "swift", "displayName": "Swift", "description": "Fast",
          "supportedEffortLevels": ["low", "xhigh"] },
    ] });
    let mut claude = world.settings();
    let about = models.to_string().into();
    claude.env.push(("STAND_IN_ABOUT".into(), about));
    let parts = LocalParts::new(open_store())
        .with_settings(Arc::new(SettingsFiles::new(files)))
        .with_claude(claude)
        .unwrap();
    parts.workspaces().add(&world.cwd).unwrap();
    let test = open_again(capture_all_threads("claude-presets"), parts, cx);
    let names = test.read_with(cx, |state, cx| {
        let presets = state.settings(cx).claude.presets.iter();
        presets.map(|it| it.name.clone()).collect::<Vec<_>>()
    });
    assert_eq!(
        names,
        ["Daily", "Fast", "Missing"],
        "only those of the user"
    );

    test.click("new-thread", cx);
    test.wait_until(cx, |state, cx| {
        let chat = state.conversation(cx).and_then(|it| it.chat.as_ref());
        chat.is_some_and(|it| it.claude == ClaudeState::Ready)
    })
    .await;
    test.draw(cx);
    for menu in ["mode", "model", "effort"] {
        assert_eq!(test.count(menu, cx), 0, "{menu}");
    }
    assert_eq!(test.count_label("Plan · Swift · Low", cx), 1);
    test.ask("echo hi", cx).await;
    test.click("preset-Fast", cx);
    assert_eq!(test.count_label("Accept edits · Swift · Extra high", cx), 1);
    // What Claude does not have is told, and the rest holds.
    test.click("preset-Missing", cx);
    assert_eq!(test.count_label("Ask · Swift · Extra high", cx), 1);
    assert_eq!(test.count("claude-note", cx), 1);
    let note = test.chat(cx).note.unwrap();
    assert!(note.contains("does not offer gone"), "{note}");
    let options = test.chat(cx).options;
    assert!(options.system.is_some(), "it began with the text");
    test.expect_rest(cx);

    // The file is changed while the thread runs: the buttons follow, the thread does not.
    let path = paths::Directory::settings_path().unwrap();
    fs::write(&path, PRESETS.replace("Fast", "Slow")).unwrap();
    test.wait_for(cx, |window, _| is_there(window, "preset-Slow"))
        .await;
    assert_eq!(test.count("preset-Fast", cx), 0);
    assert_eq!(test.chat(cx).options, options);
    fs::write(&path, "claude.presets = []\n").unwrap();
    test.wait_for(cx, |window, _| is_there(window, "mode"))
        .await;
    assert_eq!(test.chat(cx).options, options);
    // Neither the log nor the journal has the text.
    test.capture.expect_errors(&[]);
    let told = written_in(test.capture.folder());
    assert!(
        told.contains("apply preset") && told.contains("Fast"),
        "{told}"
    );
    assert!(!told.contains("lighthouses"), "{told}");
}

#[gpui_kit::test]
async fn the_queue_is_edited_and_waits_after_a_restart(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("claude-queue", cx);
    test.click("new-thread", cx);
    test.ask("echo hi", cx).await;
    test.ask_for(json!([bash("one")]), cx).await;
    for text in ["echo one", "echo two", "echo three"] {
        test.write(text, cx);
        test.press("cmd-alt-enter", cx);
    }
    test.click(("raise-queued", 2usize), cx);
    assert_eq!(test.queue(cx), ["echo one", "echo three", "echo two"]);
    test.click(("remove-queued", 0usize), cx);
    assert_eq!(test.queue(cx), ["echo three", "echo two"]);
    // Back in the field it can be changed.
    test.click(("edit-queued", 0usize), cx);
    assert_eq!(test.queue(cx), ["echo two"]);
    test.write(" and four", cx);
    test.press("cmd-alt-enter", cx);
    assert_eq!(test.queue(cx), ["echo two", "echo three and four"]);
    test.expect_rest(cx);
    // The pause before the draft and the queue are saved.
    cx.executor().advance_clock(Duration::from_secs(2));
    test.draw(cx);
    let starts = world.starts();
    let capture = close(test, cx);

    let test = world.open_with(capture, world.settings(), cx);
    assert_eq!(test.queue(cx), ["echo two", "echo three and four"]);
    assert!(test.chat(cx).queue.held.is_some());
    assert_eq!(world.starts(), starts, "nothing is sent by itself");
    test.click(("send-queued", 0usize), cx);
    test.wait_until(cx, |state, cx| {
        let detail = state.conversation(cx).unwrap();
        let last = answers(&detail.items).pop();
        last.is_some_and(|it| it == "three and four")
    })
    .await;
    assert_eq!(test.queue(cx), [] as [&str; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_message_is_sent_in_three_ways(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("claude-ways", cx);
    test.click("new-thread", cx);
    // Without a text there is nothing to send by a key.
    test.press("cmd-shift-enter", cx);
    test.press("cmd-alt-enter", cx);
    assert_eq!(test.answers(cx), [] as [&str; 0]);
    test.write("write one", cx);
    test.press("cmd-shift-enter", cx);
    test.wait_until(cx, |state, cx| {
        let detail = state.conversation(cx);
        detail.is_some_and(|it| answers(&it.items) == ["one"])
    })
    .await;
    test.draw(cx);

    test.write("echo queue", cx);
    test.press("cmd-alt-enter", cx);
    test.write("echo now", cx);
    test.press("cmd-shift-enter", cx);
    for (way, text) in [
        ("Send", "echo sent"),
        ("Send now", "echo now too"),
        ("Send to queue", "echo queue too"),
    ] {
        test.write(text, cx);
        test.choose("ways-to-send", way, cx);
    }
    let modes = |test: &Test<LocalParts>, cx: &TestAppContext| {
        let queue = test.chat(cx).queue.messages.into_iter();
        queue.map(|it| (it.mode, it.text)).collect::<Vec<_>>()
    };
    let expected = [
        (SendMode::Now, "echo now"),
        (SendMode::Now, "echo now too"),
        (SendMode::AfterTurn, "echo sent"),
        (SendMode::WhenDone, "echo queue"),
        (SendMode::WhenDone, "echo queue too"),
    ]
    .map(|(mode, text)| (mode, text.to_string()));
    assert_eq!(modes(&test, cx), expected);
    test.wait_until(cx, |state, cx| {
        let chat = state.conversation(cx).unwrap().chat.as_ref().unwrap();
        chat.queue.messages[..2].iter().all(Queued::is_given)
    })
    .await;
    test.draw(cx);
    // The turn goes on, and a row offers only what makes sense for it.
    assert_eq!(test.answers(cx), ["one"]);
    for (row, raise, send) in [(0usize, 0, 0), (1, 0, 0), (2, 0, 1), (4, 1, 1)] {
        assert_eq!(test.count(("queued-way", row), cx), 1);
        assert_eq!(test.count(("raise-queued", row), cx), raise, "{row}");
        assert_eq!(test.count(("send-queued", row), cx), send, "{row}");
    }

    test.press("escape", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    assert_eq!(modes(&test, cx), expected, "a stop holds all");
    assert!(test.chat(cx).queue.held.is_some());
    test.click("clear-queue", cx);
    assert_eq!(test.count("queue", cx), 0);
    test.ask("echo bye", cx).await;
    assert_eq!(test.answers(cx).last().unwrap(), "bye");
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn the_window_asks_before_it_ends_a_working_claude(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("claude-close", cx);
    test.click("new-thread", cx);
    test.ask("echo hi", cx).await;
    test.click("new-thread", cx);
    test.ask_for(json!([bash("one")]), cx).await;
    let id = test.detail(cx).thread.id;
    // The thread that has finished is not named.
    assert!(!test.close_window(cx));
    test.draw(cx);
    let named = test.read(cx, |state| state.question.clone().unwrap().threads);
    let named: Vec<_> = named.into_iter().map(|it| it.id).collect();
    assert_eq!(named, [id]);
    assert_eq!(test.count("save-files", cx), 0);
    test.click("cancel-close", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    test.draw(cx);
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(test.detail(cx).thread.status, ThreadStatus::Waiting);

    assert!(!test.close_window(cx));
    test.draw(cx);
    cx.update_window(test.window, |_, window, cx| window.click("end-threads", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn clear_opens_a_new_thread(cx: &mut TestAppContext) {
    let world = World::new();
    let test = world.open("claude-clear", cx);
    test.click("new-thread", cx);
    test.ask("echo hi", cx).await;
    let old = test.detail(cx).thread.id;
    test.send("/clear", cx);
    assert_ne!(test.detail(cx).thread.id, old);
    assert_eq!(test.detail(cx).items.len(), 0);
    test.ask("echo there", cx).await;
    test.click(tab_id("thread-tab", &old), cx);
    assert_eq!(test.answers(cx), ["hi"]);
    test.capture.expect_errors(&[]);
}

impl Test<LocalParts> {
    /// The patch in the selected tab, which is that of an edit by Claude.
    fn edit(&self, cx: &TestAppContext) -> String {
        self.look(cx, |state, cx| {
            let tab = state.active_tab().unwrap();
            assert!(matches!(tab.kind, TabKind::Edit(_)), "{tab:?}");
            state.active_diff(cx).unwrap().ready().unwrap().text.clone()
        })
    }

    /// The id of the first file that the last turn has changed.
    fn edited(&self, cx: &TestAppContext) -> gpui_kit::SharedString {
        let items = self.detail(cx).items;
        let end = items.last().unwrap();
        assert!(
            matches!(&end.content, ItemContent::TurnEnd(end) if end.edits.len() == 1)
        );
        format!("edit-{}-0", end.id).into()
    }
}

#[gpui_kit::test]
async fn an_edit_is_asked_about_and_opened_as_a_diff_which_stays(
    cx: &mut TestAppContext,
) {
    let world = World::new();
    let file = world.cwd.join("a.txt");
    fs::write(&file, "one\n\ttwo\nthree\n").unwrap();
    commit_all(&world.cwd);
    let test = world.open("claude-edit", cx);
    test.click("new-thread", cx);
    let edit = |old: &str, new: &str| {
        let input =
            json!({ "file_path": file, "old_string": old, "new_string": new });
        format!("use Edit {input}")
    };

    // The question has the diff, a yes leads to the edit.
    test.send(&edit("two", "2"), cx);
    test.wait_for(cx, |window, _| is_there(window, "request-diff"))
        .await;
    test.press("cmd-y", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    test.click(test.edited(cx), cx);
    let first = test.edit(cx);
    assert!(first.contains(" one\n-\ttwo\n+\t2\n three\n"), "{first}");
    test.expect_rest(cx);

    // Git tells of the change, so there is a way to it, and one to the file.
    test.wait_for(cx, |window, _| is_there(window, "diff-of-edited-file"))
        .await;
    test.click("diff-of-edited-file", cx);
    let kind = |cx: &TestAppContext| {
        test.read(cx, |state| state.active_tab().unwrap().kind)
    };
    assert_eq!(kind(cx), TabKind::Diff);
    test.click_center_tab(1, cx);
    test.click("open-edited-file", cx);
    assert_eq!(kind(cx), TabKind::File);

    // The cursor is in the file now.
    let tell = |text: &str, cx: &mut TestAppContext| {
        test.act(cx, |state, cx| {
            let thread = state.selected_thread.clone().unwrap();
            talk(state, cx, |it, cx| {
                it.send(thread, text.to_string(), SendMode::AfterTurn, cx)
            })
            .detach();
        });
    };
    // What Claude does next and a commit change nothing in it.
    tell(&edit("three", "3"), cx);
    test.wait_for_status(ThreadStatus::Waiting, cx).await;
    test.click("allow", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    commit_changes(&world.cwd);
    test.wait_for_git(cx, |git| git.changes.is_empty()).await;
    test.click_center_tab(1, cx);
    assert_eq!(test.edit(cx), first);
    assert_eq!(test.count("diff-of-edited-file", cx), 0);

    // A no leaves nothing to show.
    tell(&edit("one", "1"), cx);
    test.wait_for_status(ThreadStatus::Waiting, cx).await;
    test.click("reject", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    let items = test.detail(cx).items;
    let ItemContent::TurnEnd(end) = &items.last().unwrap().content else {
        panic!("{items:?}");
    };
    assert_eq!(end.edits, []);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_edits_of_a_stored_thread_are_there_after_a_restart(cx: &mut TestAppContext) {
    let world = World::new();
    let file = world.cwd.join("a.txt");
    let agent = json!({ "subagent_type": "Explore", "prompt": "Help", "description": "Help" });
    let said = [
        Said::User("Fix it"),
        Said::Wrote(&file, "one\n", "two\n"),
        Said::Tool("Agent", agent, "Done"),
        Said::Claude("It is fixed"),
    ];
    world
        .stored
        .store(&world.cwd, &uuid(1), &said, Duration::ZERO);
    let gone = world.cwd.join("gone.txt");
    let inside = [Said::User("Help"), Said::Wrote(&gone, "1\n", "2\n")];
    world
        .stored
        .store_subagent(&world.cwd, &uuid(1), "a1", &inside);

    let settings = || ClaudeSettings {
        program: Some("/no/such/program".into()),
        ..world.settings()
    };
    let parts = LocalParts::new(open_store())
        .with_claude(settings())
        .unwrap();
    let workspace = parts.workspaces().add(&world.cwd).unwrap();
    let main = thread::ProfileId::new("main");
    let talks = parts.conversations().unwrap();
    let threads = talks.threads(&workspace.id, &main).unwrap();
    assert_eq!(threads.items.len(), 1);
    let detail = talks.read(&ThreadId::new(uuid(1))).unwrap();
    let ItemContent::TurnEnd(end) = &detail.items.last().unwrap().content else {
        panic!("{detail:?}");
    };
    let paths: Vec<_> = end.edits.iter().map(|it| it.path.clone()).collect();
    assert_eq!(paths, [file, gone], "Claude did not run");
    let row = |ix: usize| {
        let id = format!("edit-{}-{ix}", detail.items.last().unwrap().id);
        gpui_kit::SharedString::from(id)
    };
    drop(parts);

    let test = world.open("claude-stored-edits", cx);
    test.click(tab_id("thread-tab", &ThreadId::new(uuid(1))), cx);
    test.click(row(0), cx);
    assert!(test.edit(cx).contains("-one\n+two\n"));
    assert_eq!(test.count("open-edited-file", cx), 1);
    // The diff of a file that is gone is there, the file is not offered.
    test.click(row(1), cx);
    assert!(test.edit(cx).contains("-1\n+2\n"));
    assert_eq!(test.count("open-edited-file", cx), 0);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

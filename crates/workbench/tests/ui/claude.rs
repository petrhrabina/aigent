//! Talking with Claude in the window. The backend, the sidecar and the SDK are the real ones, only
//! Claude Code is played by `StandInClaude`: the first word of a message says what it does. The
//! conversations are made up and in a folder of the test, those of the person are not read.

use std::cell::RefCell;
use std::path::PathBuf;

use app_state::{Notice, NoticeLevel};
use backend::{ClaudeSettings, LocalBackend};
use diagnostics::capture_all_threads;
use domain::{Backend as _, ClaudeState, Item, ItemContent, ThreadDetail};
use gpui_kit::Window;

use super::*;
use crate::conversations::{Conversations, Said, uuid};
use crate::real::{Disk, open_again, open_store};
use crate::stand_in::StandIn;

/// A home, one folder that is a workspace, the stand-in and its conversations.
struct World {
    disk: Disk,
    cwd: PathBuf,
    claude: StandIn,
    stored: Conversations,
}

impl World {
    fn new() -> Self {
        let disk = Disk::new();
        let folder = |name: &str| disk.folder(name, &["a.txt"]).canonicalize();
        Self {
            cwd: folder("app").unwrap(),
            claude: StandIn::new(folder("bin").unwrap()),
            stored: Conversations::new(folder("claude").unwrap()),
            disk,
        }
    }

    fn open(&self, name: &str, cx: &mut TestAppContext) -> Test<LocalBackend> {
        self.open_with(capture_all_threads(name), self.settings(), cx)
    }

    fn settings(&self) -> ClaudeSettings {
        self.claude.settings(self.stored.folder())
    }

    /// The window over what there is, also after another start.
    fn open_with(
        &self,
        capture: Capture,
        settings: ClaudeSettings,
        cx: &mut TestAppContext,
    ) -> Test<LocalBackend> {
        let backend = LocalBackend::new(open_store())
            .with_claude(settings)
            .unwrap();
        if backend.workspaces().unwrap().items.is_empty() {
            backend.add_workspace(&self.cwd).unwrap();
        }
        open_again(capture, backend, cx)
    }

    fn starts(&self) -> usize {
        self.claude.starts().len()
    }
}

impl Test<LocalBackend> {
    fn detail(&self, cx: &TestAppContext) -> ThreadDetail {
        self.read(cx, |state| state.thread.ready().unwrap().clone())
    }

    /// What Claude has said in the open thread.
    fn answers(&self, cx: &TestAppContext) -> Vec<String> {
        answers(&self.detail(cx).items)
    }

    fn send(&self, text: &str, cx: &mut TestAppContext) {
        self.write(text, cx);
        self.press("enter", cx);
    }

    /// Waits until the open thread is in the state and drawn.
    async fn wait_for_status(&self, status: ThreadStatus, cx: &mut TestAppContext) {
        self.wait_for(cx, |_, state| {
            let detail = state.thread.ready();
            detail.is_some_and(|it| it.thread.status == status)
        })
        .await;
        self.draw(cx);
    }

    async fn ask(&self, text: &str, cx: &mut TestAppContext) {
        let turns = |state: &AppState| {
            let items = state.thread.ready().map(|it| it.items.clone());
            let items = items.unwrap_or_default().into_iter();
            let is_end =
                |it: &Arc<Item>| matches!(it.content, ItemContent::TurnEnd(_));
            items.filter(is_end).count()
        };
        let before = self.read(cx, turns);
        self.send(text, cx);
        self.wait_for(cx, |_, state| turns(state) > before).await;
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
            let workspace = state.workspaces.items()[index].clone();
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
    // What the backend cannot do yet has no buttons.
    for hidden in ["mode", "model", "effort", "new-project", "move-thread"] {
        assert_eq!(test.count(hidden, cx), 0, "{hidden}");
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
    assert!(test.read(cx, |state| !state.find_thread(&id).unwrap().unread));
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
    let request = test.detail(cx).chat.unwrap().request.unwrap();
    assert_eq!(request.tool, "Bash");
    assert!(request.input.contains("ls src"), "{request:?}");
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
    test.wait_for(cx, |_, state| {
        let detail = state.thread.ready();
        detail.is_some_and(|it| {
            answers(&it.items).concat().contains("three")
                && it.thread.status == ThreadStatus::Working
        })
    })
    .await;
    test.draw(cx);

    // Without a queue the next message waits in the field.
    test.send("echo later", cx);
    assert_eq!(test.count("send-message", cx), 0);
    assert_eq!(test.count("stop-thread", cx), 1);
    test.press("escape", cx);
    test.wait_for_status(ThreadStatus::Idle, cx).await;
    let is_stopped = |it: &Arc<Item>| it.content == ItemContent::Stopped;
    assert!(test.detail(cx).items.iter().any(is_stopped));
    test.press("enter", cx);
    test.wait_for(cx, |_, state| {
        let detail = state.thread.ready().unwrap();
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
    test.wait_for(cx, |_, state| {
        state.thread.ready().is_some_and(|it| {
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
        test.read(cx, |state| state.find_thread(&id).unwrap().status),
        ThreadStatus::Idle
    );
    test.capture.expect_errors(&["thread failed"]);
}

/// Two conversations on the disk, the newer one first.
fn store_history(world: &World) -> [ThreadId; 2] {
    let day = Duration::from_secs(24 * 60 * 60);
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
    test.wait_for(cx, |_, state| {
        let detail = state.thread.ready().unwrap();
        answers(&detail.items) == ["It is found", "go on"]
    })
    .await;
    assert_eq!(world.starts(), starts + 1);
    test.capture.expect_errors(&[]);
}

/// Closes the window with its state and backend, as the end of the application does.
fn close(test: Test<LocalBackend>, cx: &mut TestAppContext) -> Capture {
    test.act(cx, |state, cx| state.save_waiting(cx).detach());
    let Test {
        capture,
        backend,
        state,
        window,
        ..
    } = test;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(state);
    cx.run_until_parked();
    drop(backend);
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
        test.read(cx, |state| state.find_thread(&id).unwrap().status)
    };

    let notices = test.notices(cx);
    // Another thread and the closed panel leave it at work.
    test.click(tab_id("thread-tab", &stored), cx);
    test.act(cx, |state, cx| state.close_thread_panel(cx));
    assert_eq!(status(cx), ThreadStatus::Waiting);
    assert_eq!(test.read(cx, |state| state.busy_threads(None).len()), 1);
    let request = test.backend.thread(&id).unwrap().chat.unwrap().request;
    test.backend
        .answer_permission(&id, &request.unwrap().id, true)
        .unwrap();
    test.wait_for(cx, |_, state| {
        let thread = state.find_thread(&id).unwrap();
        thread.status == ThreadStatus::Idle && thread.unread
    })
    .await;
    let done = |place: &str| format!("The thread is done: {TITLE}{place}");
    assert_eq!(*notices.borrow(), [done("")]);
    // Opening it is reading it.
    test.click(tab_id("thread-tab", &id), cx);
    assert!(test.read(cx, |state| !state.find_thread(&id).unwrap().unread));

    // Another workspace leaves it at work too, and tells of its end.
    test.send(r#"use Bash {"command":"ls"}"#, cx);
    test.wait_for_status(ThreadStatus::Waiting, cx).await;
    test.act(cx, |state, cx| state.add_workspace(shop, cx));
    assert!(test.read(cx, |state| state.find_thread(&id).is_none()));
    let request = test.backend.thread(&id).unwrap().chat.unwrap().request;
    test.backend
        .answer_permission(&id, &request.unwrap().id, true)
        .unwrap();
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
    assert!(test.read(cx, |state| state.find_thread(&id).unwrap().unread));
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
        test.backend.thread(&newer).unwrap().draft == "echo hi"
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
    // SAFETY: the test has a process of its own and no other thread reads the environment yet.
    unsafe {
        std::env::set_var("PATH", "/usr/bin");
        std::env::set_var("HOME", &world.cwd);
    }
    let settings = ClaudeSettings {
        program: None,
        ..world.settings()
    };
    let capture = capture_all_threads("claude-missing");
    let test = world.open_with(capture, settings, cx);
    assert_eq!(test.count("retry-threads", cx), 1);
    let told = test.read(cx, |state| state.threads.error().unwrap().to_string());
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
    assert_eq!(test.read(cx, |state| state.threads_without_tab()), 40);

    // The others are found by their name, and the open one has a tab.
    test.click("other-threads", cx);
    test.write("total 50!", cx);
    test.press("enter", cx);
    assert_eq!(test.answers(cx), ["It is fixed"]);
    assert_eq!(test.count(tab(50), cx), 1);
    assert_eq!(test.read(cx, |state| state.threads_without_tab()), 39);
    test.capture.expect_errors(&[]);
}

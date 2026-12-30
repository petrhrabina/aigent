//! Threads over the whole way to Claude Code, which `StandInClaude` plays: the backend, the sidecar and
//! the SDK are the real ones. Nothing is paid for and the conversations of the person are not read.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "threads/controls.rs"]
mod controls;
#[path = "support/conversations.rs"]
mod conversations;
#[path = "support/stand_in.rs"]
mod stand_in;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use backend::{ClaudeSettings, LocalBackend};
use conversations::{Conversations, Said, uuid};
use domain::{
    Backend, BackendError, BackendEvent, Chat, ClaudeState, Decision, ErrorKind,
    Feature, ItemContent, NewThread, Permission, ProfileId, Request, RequestKind,
    Thread, ThreadDetail, ThreadId, ThreadStatus, WorkspaceId,
};
use process::Environment;
use serde_json::json;
use stand_in::StandIn;
use store::Store;
use workspace::Store as _;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(30);

/// Folders of a test. A backend over them can be opened again, as after a restart.
struct World {
    folder: tempfile::TempDir,
    claude: StandIn,
    stored: Conversations,
}

/// One run of the application over a world.
struct Test {
    backend: LocalBackend,
    workspace: WorkspaceId,
    cwd: PathBuf,
    events: mpsc::Receiver<BackendEvent>,
}

impl World {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        fs::create_dir(root.join("app")).unwrap();
        Self {
            claude: StandIn::new(root.join("bin")),
            stored: Conversations::new(root.join("claude")),
            folder,
        }
    }

    fn cwd(&self) -> PathBuf {
        self.folder.path().canonicalize().unwrap().join("app")
    }

    fn settings(&self) -> ClaudeSettings {
        self.claude.settings(self.stored.folder())
    }

    fn open(&self) -> Test {
        self.open_with(self.settings())
    }

    fn open_with(&self, settings: ClaudeSettings) -> Test {
        self.open_in(Environment::inherited(), settings)
    }

    fn open_in(&self, environment: Environment, settings: ClaudeSettings) -> Test {
        let store = Store::open(&self.folder.path().join("aigent.db")).unwrap();
        let backend = LocalBackend::new(store)
            .with_environment(environment)
            .with_claude(settings)
            .unwrap();
        let cwd = self.cwd();
        let known = backend.workspaces().list().unwrap().pop();
        let workspace =
            known.unwrap_or_else(|| backend.workspaces().add(&cwd).unwrap());
        let (sender, events) = mpsc::channel();
        let heard = backend.events();
        thread::spawn(move || {
            for event in futures::executor::block_on_stream(heard) {
                if sender.send(event).is_err() {
                    return;
                }
            }
        });
        Test {
            backend,
            workspace: workspace.id,
            cwd,
            events,
        }
    }
}

impl Test {
    fn list(&self) -> Vec<Thread> {
        let profile = ProfileId::new("main");
        let listing = self.backend.threads(&self.workspace, &profile).unwrap();
        assert_eq!(listing.problems, []);
        listing.items
    }

    fn titles(&self) -> Vec<String> {
        self.list().into_iter().map(|it| it.title).collect()
    }

    /// A new thread in sight, as the button makes it.
    fn create(&self) -> ThreadId {
        let new = NewThread {
            workspace: self.workspace.clone(),
            profile: ProfileId::new("main"),
        };
        let thread = self.backend.create_thread(&new).unwrap();
        self.backend.watch_thread(Some(&thread.id));
        thread.id
    }

    fn detail(&self, id: &ThreadId) -> ThreadDetail {
        self.backend.thread(id).unwrap()
    }

    fn chat(&self, id: &ThreadId) -> Chat {
        self.detail(id).chat.unwrap()
    }

    fn status(&self, id: &ThreadId) -> ThreadStatus {
        self.detail(id).thread.status
    }

    /// What was said, one line for each item.
    fn said(&self, id: &ThreadId) -> Vec<String> {
        let items = self.detail(id).items;
        let line = |content: &ItemContent| match content {
            ItemContent::User(text) => format!("user: {text}"),
            ItemContent::Assistant(text) => format!("claude: {text}"),
            ItemContent::Tool(tool) => format!("{}: {:?}", tool.name, tool.state),
            ItemContent::Subagent(agent) => {
                format!("agent: {} inside", agent.items.len())
            }
            ItemContent::TurnEnd(end) => format!("{:?}", end.outcome),
            ItemContent::Error(text) => format!("error: {text}"),
            other => format!("{other:?}"),
        };
        items.iter().map(|it| line(&it.content)).collect()
    }

    fn send(&self, id: &ThreadId, text: &str) {
        self.backend.send_message(id, text).unwrap();
    }

    /// Sends a message and waits for the end of its turn.
    fn ask(&self, id: &ThreadId, text: &str) {
        self.send(id, text);
        self.wait(id, |it| !matches!(it.thread.status, ThreadStatus::Working));
    }

    fn wait(&self, id: &ThreadId, is_there: impl Fn(&ThreadDetail) -> bool) {
        until(|| is_there(&self.detail(id)), || self.said(id));
    }

    fn wait_for_request(&self, id: &ThreadId) -> Request {
        self.wait(id, |it| it.thread.status == ThreadStatus::Waiting);
        self.chat(id).requests.remove(0)
    }

    fn answer(&self, id: &ThreadId, request: &Request, decision: &Decision) {
        self.backend
            .answer_request(id, &request.id, decision)
            .unwrap();
    }

    /// Answers and waits for the end of the turn.
    fn decide(&self, id: &ThreadId, request: &Request, decision: &Decision) {
        self.answer(id, request, decision);
        self.wait(id, |it| it.thread.status == ThreadStatus::Idle);
    }

    /// The next event that is a change of the state of a thread in the list.
    fn next_state(&self) -> Thread {
        loop {
            let event = self.events.recv_timeout(LIMIT).unwrap();
            if let BackendEvent::ThreadListed { thread, was, .. } = event
                && was != thread.status
            {
                return thread;
            }
        }
    }

    fn returned(&self) -> String {
        loop {
            let event = self.events.recv_timeout(LIMIT).unwrap();
            if let BackendEvent::MessageReturned { text, .. } = event {
                return text;
            }
        }
    }
}

fn until<T: std::fmt::Debug>(
    mut is_there: impl FnMut() -> bool,
    state: impl Fn() -> T,
) {
    let started = Instant::now();
    while !is_there() {
        assert!(started.elapsed() < LIMIT, "it did not come: {:?}", state());
        thread::sleep(Duration::from_millis(5));
    }
}

fn is_running(pid: u32) -> bool {
    let kill = Environment::inherited()
        .command("kill")
        .args(["-0", &pid.to_string()])
        .output();
    kill.unwrap().status.success()
}

fn wait_for_end(pid: u32) {
    until(|| !is_running(pid), || pid);
}

fn parent_of(pid: u32) -> String {
    let asked = Environment::inherited()
        .command("ps")
        .args(["-o", "ppid=", "-p", &pid.to_string()])
        .output();
    let said = String::from_utf8(asked.unwrap().stdout).unwrap();
    said.trim().to_string()
}

fn kill(pid: &str) {
    let done = Environment::inherited()
        .command("kill")
        .args(["-9", pid])
        .status()
        .unwrap();
    assert!(done.success());
}

fn permission(request: &Request) -> &Permission {
    match &request.kind {
        RequestKind::Permission(permission) => permission,
        other => panic!("{other:?}"),
    }
}

/// No without a reason.
fn no() -> Decision {
    Decision::Deny(String::new())
}

fn refusal(result: domain::Result<()>) -> BackendError {
    let error = result.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused, "{error}");
    error
}

#[test]
fn a_message_is_answered_and_its_thread_is_listed() {
    let world = World::new();
    let test = world.open();
    assert!(test.backend.offers(Feature::Threads));
    assert_eq!(test.list(), []);

    let id = test.create();
    assert_eq!(test.chat(&id).claude, ClaudeState::Off);
    assert!(world.claude.starts().is_empty(), "nobody has asked for it");
    test.backend.start_thread(&id).unwrap();
    test.backend.start_thread(&id).unwrap();
    assert_eq!(test.chat(&id).claude, ClaudeState::Ready);
    // Nobody has written anything to it, so there is no need of another one.
    assert_eq!(test.create(), id);

    test.ask(&id, "  echo hi\nthere ");
    let expected = ["user: echo hi\nthere", "claude: hi\nthere", "Done"];
    assert_eq!(test.said(&id), expected);
    assert_eq!(test.titles(), ["echo hi there"]);
    test.ask(&id, "echo more");
    assert_eq!(test.said(&id).len(), 6);
    assert_eq!(world.claude.starts().len(), 1);

    // The list hears of each change of the state.
    let statuses = [ThreadStatus::Working, ThreadStatus::Idle].repeat(2);
    for status in statuses {
        let thread = test.next_state();
        assert_eq!((&thread.id, thread.status), (&id, status));
        assert!(!thread.unread, "it is in sight");
    }
    let other = test.create();
    assert_ne!(other, id);
    refusal(test.backend.send_message(&other, " \n"));
    refusal(test.backend.stop_thread(&other));
}

#[test]
fn a_permission_is_allowed_or_denied_by_its_id() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    // The stand-in really writes it.
    let file = test.cwd.join("a.rs");
    let path = file.display();
    test.send(
        &id,
        &format!("use Edit {{\"file_path\":\"{path}\",\"new_string\":\"b\"}}"),
    );
    let first = test.wait_for_request(&id);
    assert_eq!(permission(&first).tool, "Edit");
    assert_eq!(permission(&first).input, format!("{path}\n+ b"));
    assert_eq!(permission(&first).cwd, test.cwd);
    // An answer to something else cannot say yes to it, nor can one of another kind.
    let answer = |id: &ThreadId, request: &str, decision: Decision| {
        refusal(test.backend.answer_request(id, request, &decision))
    };
    answer(&id, "another", Decision::Allow);
    answer(&id, &first.id, Decision::AllowAlways);
    answer(&id, &first.id, Decision::Answers(Vec::new()));
    let archive = refusal(test.backend.set_thread_archived(&id, true));
    assert!(archive.message.contains("stop it first"));
    assert_eq!(test.status(&id), ThreadStatus::Waiting);
    assert!(!file.exists());
    test.decide(&id, &first, &Decision::Allow);
    assert_eq!(
        test.said(&id)[1..],
        ["Edit: Done", "claude: Edit: used", "Done"]
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "b");

    test.send(&id, "use Bash {\"command\":\"rm -r /\"}");
    let second = test.wait_for_request(&id);
    assert_eq!(permission(&second).input, "rm -r /");
    assert_ne!(second.id, first.id);
    answer(&id, &first.id, Decision::Allow);
    test.decide(&id, &second, &no());
    let said = test.said(&id);
    assert_eq!(said[5], "Bash: Failed");
    assert!(said[6].contains("did not allow"), "{said:?}");
    // The stand-in tells what it got: nothing but asking about everything.
    test.ask(&id, "flag permission-mode");
    assert_eq!(test.said(&id)[9], "claude: default");
}

#[test]
fn an_answer_is_seen_while_it_is_written_and_stops() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.send(&id, "write one two three");
    test.wait(&id, |it| it.items.len() == 2 && it.items[1].time.is_none());
    until(
        || test.said(&id)[1] == "claude: one two three",
        || test.said(&id),
    );
    assert_eq!(test.status(&id), ThreadStatus::Working);
    let busy = test.backend.busy_threads();
    assert_eq!(busy.len(), 1);
    assert_eq!((&busy[0].0, &busy[0].1.id), (&test.workspace, &id));

    test.backend.stop_thread(&id).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    let said = test.said(&id);
    assert_eq!(said[1..], ["claude: one two three", "Stopped", "Stopped"]);
    assert_eq!(test.backend.busy_threads(), []);
    // Asking stops too, and what was asked is no longer valid.
    test.send(&id, "use Bash {\"command\":\"ls\"}");
    let request = test.wait_for_request(&id);
    test.backend.stop_thread(&id).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    let late = test
        .backend
        .answer_request(&id, &request.id, &Decision::Allow);
    refusal(late);
    test.ask(&id, "echo again");
    assert_eq!(world.claude.starts().len(), 1);
}

#[test]
fn a_message_that_claude_has_not_taken_comes_back() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.ask(&id, "echo first");
    test.send(&id, "crash");
    assert_eq!(test.returned(), "crash");
    let detail = test.detail(&id);
    assert_eq!(detail.thread.status, ThreadStatus::Failed);
    assert_eq!(detail.draft, "crash");
    assert_eq!(detail.chat.unwrap().claude, ClaudeState::Off);
    let said = test.said(&id);
    assert!(
        said[3].contains("The next message starts it again"),
        "{said:?}"
    );
    assert_eq!((said.len(), said[4].as_str()), (5, "Failed"));

    // What was written comes back after the end of the application too.
    drop(test);
    let test = world.open();
    assert_eq!(test.list()[0].id, id);
    assert_eq!(test.detail(&id).draft, "crash");
    test.backend.set_draft(&id, "").unwrap();
    test.ask(&id, "echo second");
    assert_eq!(world.claude.starts().len(), 2);
    assert_eq!(test.detail(&id).draft, "");
}

#[test]
fn after_a_fall_in_the_middle_of_an_answer_all_starts_again() {
    let world = World::new();
    let test = world.open();
    let other = test.create();
    test.ask(&other, "echo hi");
    let id = test.create();
    test.send(&id, "write one two");
    test.wait(&id, |it| it.items.len() == 2);
    // The sidecar, which all the threads share.
    kill(&parent_of(world.claude.starts()[0]));
    test.wait(&id, |it| it.thread.status == ThreadStatus::Failed);
    let said = test.said(&id);
    assert_eq!(said[..2], ["user: write one two", "claude: one two"]);
    assert!(said[2].starts_with("error: Claude has ended"), "{said:?}");
    // The one that did nothing has lost nothing, so there is no error in it.
    test.wait(&other, |it| {
        it.chat.as_ref().unwrap().claude == ClaudeState::Off
    });
    assert_eq!(test.status(&other), ThreadStatus::Idle);
    assert_eq!(test.said(&other).len(), 3);

    test.ask(&id, "echo on");
    test.ask(&other, "echo on");
    assert_eq!(test.said(&id)[4..], ["user: echo on", "claude: on", "Done"]);
    assert_eq!(test.said(&other).len(), 6);
    assert_eq!(test.list().len(), 2);
}

/// Three conversations on the disk: an old one with a subagent, a newer one, and one of another folder.
fn store_history(world: &World) -> [ThreadId; 2] {
    let (cwd, stored) = (world.cwd(), &world.stored);
    let agent = json!({ "subagent_type": "Explore", "prompt": "Look", "description": "Look" });
    let old = [
        Said::User("Find it\nplease"),
        Said::Tool("Agent", agent, "It is there"),
        Said::Claude("Found"),
    ];
    stored.store(&cwd, &uuid(1), &old, Duration::from_secs(3600));
    let inside = [Said::User("Look"), Said::Claude("I look")];
    stored.store_subagent(&cwd, &uuid(1), "a1", &inside);
    let newer = [Said::User("Fix it"), Said::Claude("Fixed")];
    stored.store(&cwd, &uuid(2), &newer, Duration::from_secs(60));
    stored.store(Path::new("/elsewhere"), &uuid(3), &newer, Duration::ZERO);
    [1, 2].map(|number| ThreadId::new(uuid(number)))
}

#[test]
fn threads_and_their_history_are_read_without_claude_code() {
    let world = World::new();
    let [old, newer] = store_history(&world);
    let settings = || ClaudeSettings {
        program: Some("/no/such/program".into()),
        ..world.settings()
    };
    let test = world.open_with(settings());
    assert_eq!(test.titles(), ["Fix it", "Find it please"]);
    assert!(test.list().iter().all(|it| !it.unread && !it.archived));
    let detail = test.detail(&old);
    assert_eq!(detail.chat.unwrap().claude, ClaudeState::Off);
    assert_eq!(
        test.said(&old),
        [
            "user: Find it\nplease",
            "agent: 1 inside",
            "claude: Found",
            "Done"
        ]
    );
    test.backend.set_draft(&newer, "And then").unwrap();
    let fresh = test.create();
    test.backend.set_draft(&fresh, "A new thing").unwrap();

    // Claude Code is asked for only now, and what was written is not lost by it.
    let error = test.backend.send_message(&old, "Go on").unwrap_err();
    assert_eq!(error.message, "Claude cannot start");
    let detail = test.detail(&old);
    assert_eq!((detail.items.len(), detail.draft.as_str()), (4, "Go on"));
    let ClaudeState::Failed(shown) = detail.chat.unwrap().claude else {
        panic!("{error}")
    };
    assert_eq!(shown, error);
    drop(test);

    let test = world.open_with(settings());
    assert_eq!(test.titles(), ["New thread", "Fix it", "Find it please"]);
    for (id, draft) in [
        (&old, "Go on"),
        (&newer, "And then"),
        (&fresh, "A new thing"),
    ] {
        assert_eq!(test.detail(id).draft, draft);
    }
}

#[test]
fn a_workspace_that_comes_back_has_its_drafts() {
    let world = World::new();
    let [_, newer] = store_history(&world);
    let test = world.open();
    test.list();
    test.backend.set_draft(&newer, "And then").unwrap();
    let fresh = test.create();
    test.backend.set_draft(&fresh, "A new thing").unwrap();
    test.send(&fresh, "write it");
    test.wait(&fresh, |it| it.items.len() == 2);
    let pid = world.claude.starts()[0];

    let removed = test.backend.workspaces().remove(&test.workspace).unwrap();
    test.backend.forget_workspace(&removed);
    wait_for_end(pid);
    assert_eq!(test.backend.busy_threads(), []);
    assert_eq!(
        test.backend.thread(&newer).unwrap_err().kind,
        ErrorKind::NotFound
    );
    drop(test);
    let test = world.open();
    // The conversation of the stand-in is not on the disk, the draft of its thread is.
    assert_eq!(test.titles(), ["New thread", "Fix it", "Find it please"]);
    assert_eq!(test.detail(&newer).draft, "And then");
    assert_eq!(test.detail(&fresh).draft, "A new thing");
}

#[test]
fn a_thread_nobody_looks_at_finishes_unread_and_its_claude_is_closed() {
    let world = World::new();
    let [old, newer] = store_history(&world);
    let test = world.open_with(ClaudeSettings {
        idle: Duration::from_millis(300),
        ..world.settings()
    });
    test.list();
    // One that was only looked at is closed as soon as nobody does.
    test.backend.watch_thread(Some(&old));
    test.backend.start_thread(&old).unwrap();
    test.backend.watch_thread(Some(&newer));
    wait_for_end(world.claude.starts()[0]);

    // One that works goes on, also when nobody looks at it.
    test.send(&newer, "use Bash {\"command\":\"ls\"}");
    let request = test.wait_for_request(&newer);
    test.backend.watch_thread(None);
    thread::sleep(Duration::from_millis(600));
    let pid = world.claude.starts()[1];
    assert!(is_running(pid));
    test.answer(&newer, &request, &Decision::Allow);
    until(|| test.list()[0].unread, || test.list());
    assert_eq!(test.list()[0].id, newer);
    // After a while it is closed, and its history is read from the disk again.
    wait_for_end(pid);
    assert_eq!(test.said(&newer), ["user: Fix it", "claude: Fixed", "Done"]);
    drop(test);

    let test = world.open();
    assert!(test.list()[0].unread, "a restart does not read it");
    test.backend.watch_thread(Some(&newer));
    until(|| !test.list()[0].unread, || test.list());
    // In sight, it stays.
    test.backend.start_thread(&newer).unwrap();
    test.ask(&newer, "echo hi");
    thread::sleep(Duration::from_millis(600));
    assert!(is_running(world.claude.starts()[2]));
    assert!(!test.list()[0].unread);
}

#[test]
fn a_thread_is_renamed_archived_and_found_deleted() {
    let world = World::new();
    let [old, newer] = store_history(&world);
    let test = world.open();
    test.list();
    test.backend.rename_thread(&old, "  The search ").unwrap();
    refusal(test.backend.rename_thread(&old, " "));
    test.backend.set_thread_archived(&newer, true).unwrap();
    drop(test);

    let test = world.open();
    let list = test.list();
    let of = |id: &ThreadId| list.iter().find(|it| it.id == *id).unwrap().clone();
    assert_eq!(
        (of(&old).title.as_str(), of(&old).archived),
        ("The search", false)
    );
    assert!(of(&newer).archived);
    test.backend.set_thread_archived(&newer, false).unwrap();
    assert!(!test.detail(&newer).thread.archived);

    // One that nobody has written to has no archive to be in.
    let fresh = test.create();
    test.backend.rename_thread(&fresh, "Later").unwrap();
    assert_eq!(test.detail(&fresh).thread.title, "Later");
    test.backend.set_thread_archived(&fresh, true).unwrap();
    assert_eq!(
        test.backend.thread(&fresh).unwrap_err().kind,
        ErrorKind::NotFound
    );

    // Somebody else deletes it, such as Claude Code after a month.
    fs::remove_file(world.stored.file(&world.cwd(), old.as_str())).unwrap();
    for error in [
        test.backend.thread(&old).unwrap_err(),
        test.backend.send_message(&old, "Go on").unwrap_err(),
        test.backend.rename_thread(&old, "Gone").unwrap_err(),
    ] {
        assert_eq!(error.kind, ErrorKind::NotFound);
        assert!(error.message.contains("Start a new thread"), "{error}");
    }
    // Its text is kept, so the thread is too.
    let ids: Vec<_> = test.list().into_iter().map(|it| it.id).collect();
    assert_eq!(ids, [newer]);
    drop(test);
    assert_eq!(world.open().detail_of_draft("Go on"), 1);
}

impl Test {
    /// How many threads have this draft.
    fn detail_of_draft(&self, draft: &str) -> usize {
        let threads = self.list().into_iter();
        threads
            .filter(|it| self.detail(&it.id).draft == draft)
            .count()
    }
}

#[test]
fn what_keeps_claude_from_starting_is_said() {
    let world = World::new();
    let mut settings = world.settings();
    settings.env.push(("STAND_IN_REFUSES".into(), "1".into()));
    let test = world.open_with(settings);
    let id = test.create();
    let error = test.backend.start_thread(&id).unwrap_err();
    assert_eq!(error.message, "Claude cannot start");
    assert!(error.causes()[0].contains("Refused to start"), "{error:?}");
    fs::remove_dir(&test.cwd).unwrap();
    let error = refusal(test.backend.start_thread(&id));
    assert!(error.message.contains("is not on the disk"), "{error}");
}

#[test]
fn claude_code_that_is_not_installed_is_no_fault() {
    let world = World::new();
    if ["/opt/homebrew/bin/claude", "/usr/local/bin/claude"]
        .iter()
        .any(|it| Path::new(it).exists())
    {
        return;
    }
    let settings = ClaudeSettings {
        program: None,
        ..world.settings()
    };
    let variables = [
        ("PATH".into(), "/usr/bin".into()),
        ("HOME".into(), world.folder.path().into()),
    ];
    let test = world.open_in(Environment::with(variables), settings);
    let profile = ProfileId::new("main");
    let error = test.backend.threads(&test.workspace, &profile).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused);
    assert!(error.message.contains("https://claude.com"), "{error}");
}

#[test]
fn a_command_in_the_background_is_work_too() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let tasks = |count: usize| {
        let tasks = vec![json!({ "task_id": "t", "task_type": "shell" }); count];
        json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": tasks })
    };
    test.ask(&id, &format!("raw {}", tasks(1)));
    // The turn is over, but a command runs, and the end of Claude would end it.
    assert_eq!(test.status(&id), ThreadStatus::Idle);
    assert_eq!(test.backend.busy_threads().len(), 1);
    test.ask(&id, &format!("raw {}", tasks(0)));
    assert_eq!(test.backend.busy_threads(), []);
}

#[test]
fn claude_ends_with_the_backend() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.send(&id, "write one");
    test.wait(&id, |it| it.items.len() == 2);
    let claude = world.claude.starts()[0];
    let sidecar = parent_of(claude).parse().unwrap();
    drop(test);
    wait_for_end(claude);
    wait_for_end(sidecar);
}

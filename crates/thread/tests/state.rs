//! The threads of the window, over conversations that answer at once.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use ::thread::{
    Attention, Chat, ChatOption, ChatOptions, ClaudeState, Conversations, Decision,
    Error, Event, Moment, News, Preset, Profile, ProfileId, Queue, SendMode, Thread,
    ThreadDetail, ThreadId, ThreadStatus, Threads,
};
use futures::channel::mpsc::UnboundedReceiver;
use git::Patch;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use loadable::{Listing, Loadable};
use project::ProjectId;
use transcript::{FileEdit, Item, ItemContent, ItemId};
use workspace::{Workspace, WorkspaceId};
use worktree::WorktreeId;

/// Two accounts with two threads in each, whose Claude does not run. What the tests here do not ask about
/// it does not know.
#[derive(Default)]
struct Talks {
    news: events::Sender<News>,
    /// What was said in each of them.
    said: Mutex<Vec<&'static str>>,
    /// Those whose Claude was to start.
    started: Mutex<Vec<ThreadId>>,
    /// What the thread `b` of each workspace does, also when nobody was told of it.
    status: Mutex<Option<ThreadStatus>>,
    /// What is told after the next list is read and before it comes to who has asked.
    late: Mutex<Option<News>>,
    /// The same after a conversation is read.
    late_read: Mutex<Vec<News>>,
}

fn thread(profile: &str, name: &str) -> Thread {
    Thread {
        id: ThreadId::new(format!("{profile}-{name}")),
        profile: ProfileId::new(profile),
        title: name.to_string(),
        cwd: "/app".into(),
        project: None,
        status: ThreadStatus::Idle,
        created: SystemTime::UNIX_EPOCH,
        modified: SystemTime::UNIX_EPOCH,
        archived: false,
        unread: false,
    }
}

const HERE: &str = "no test here asks for it";

impl Conversations for Talks {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.news.subscribe()
    }

    fn profiles(&self) -> Result<Vec<Profile>, Error> {
        let profiles = ["main", "work"].map(|name| Profile {
            id: ProfileId::new(name),
            name: name.to_string(),
        });
        Ok(profiles.into())
    }

    fn threads(
        &self,
        _: &WorkspaceId,
        profile: &ProfileId,
    ) -> Result<Listing<Thread, Error>, Error> {
        let mut threads = ["a", "b"].map(|name| thread(profile.as_str(), name));
        if let Some(status) = *self.status.lock().unwrap() {
            threads[1].status = status;
        }
        if let Some(news) = self.late.lock().unwrap().take() {
            self.news.send(&news);
        }
        Ok(Vec::from(threads).into())
    }

    fn read(&self, id: &ThreadId) -> Result<ThreadDetail, Error> {
        let (profile, name) = id.as_str().split_once('-').unwrap();
        let said = self.said.lock().unwrap();
        let items = said.iter().enumerate().map(|(index, text)| {
            Arc::new(Item {
                id: ItemId::new(format!("{index}")),
                time: None,
                content: ItemContent::Assistant(text.to_string()),
            })
        });
        for news in self.late_read.lock().unwrap().drain(..) {
            self.news.send(&news);
        }
        Ok(ThreadDetail {
            thread: thread(profile, name),
            items: items.collect(),
            chat: Some(Chat {
                options: ChatOptions::default(),
                models: Arc::default(),
                context: None,
                requests: Vec::new(),
                queue: Queue::default(),
                moment: Moment::default(),
                claude: ClaudeState::Off,
                note: None,
            }),
            draft: String::new(),
        })
    }

    fn watch(&self, _: Option<&ThreadId>) {}

    fn start(&self, id: &ThreadId) -> Result<(), Error> {
        self.started.lock().unwrap().push(id.clone());
        Ok(())
    }

    fn keep_draft(&self, _: &ThreadId, _: &str) -> Result<(), Error> {
        Ok(())
    }

    fn busy(&self) -> Vec<(WorkspaceId, Thread)> {
        Vec::new()
    }

    fn add(
        &self,
        _: &WorkspaceId,
        _: &ProfileId,
        _: Option<&Preset>,
    ) -> Result<Thread, Error> {
        unreachable!("{HERE}")
    }

    fn of_worktree(
        &self,
        _: &WorkspaceId,
        _: &WorktreeId,
        _: &ProfileId,
        _: Option<&Preset>,
    ) -> Result<Thread, Error> {
        unreachable!("{HERE}")
    }

    fn retitle(&self, _: &ThreadId, _: &str) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn put_away(&self, _: &ThreadId, _: bool) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn move_to(&self, _: &ThreadId, _: Option<&ProjectId>) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn send(&self, _: &ThreadId, _: &str, _: SendMode) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn stop(&self, _: &ThreadId) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn answer(&self, _: &ThreadId, _: &str, _: &Decision) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn choose(&self, _: &ThreadId, _: &ChatOption) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn apply(&self, _: &ThreadId, _: &Preset) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn take_queued(&self, _: &ThreadId, _: u64) -> Result<String, Error> {
        unreachable!("{HERE}")
    }

    fn clear_queue(&self, _: &ThreadId) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn raise_queued(&self, _: &ThreadId, _: u64) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn send_queued(&self, _: &ThreadId, _: u64) -> Result<(), Error> {
        unreachable!("{HERE}")
    }

    fn patch(
        &self,
        _: &Path,
        _: &str,
        _: &FileEdit,
    ) -> Result<Patch, transcript::Error> {
        unreachable!("{HERE}")
    }

    fn forget(&self, _: &WorkspaceId) {}
}

/// The threads of a workspace, whose list was read.
fn shown(cx: &mut TestAppContext) -> (Arc<Talks>, Entity<Threads>) {
    let talks = Arc::new(Talks::default());
    let threads = cx.new(|cx| Threads::new(talks.clone(), cx));
    threads.update(cx, |it, cx| it.show(Some(WorkspaceId::new("app")), cx));
    cx.run_until_parked();
    (talks, threads)
}

fn open(threads: &Entity<Threads>, id: &str, cx: &mut TestAppContext) {
    threads.update(cx, |it, cx| it.open(Some(ThreadId::new(id)), cx));
}

/// The thread whose conversation is in sight, `None` while it is read.
fn in_sight(threads: &Entity<Threads>, cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| match threads.read(cx).detail() {
        Loadable::Ready(detail) => Some(detail.thread.id.to_string()),
        _ => None,
    })
}

#[gpui_kit::test]
fn another_account_has_its_own_threads(cx: &mut TestAppContext) {
    let (_, threads) = shown(cx);
    let listed = |cx: &TestAppContext| {
        cx.read(|cx| {
            let threads = threads.read(cx).list().items().iter();
            threads.map(|it| it.id.to_string()).collect::<Vec<_>>()
        })
    };
    assert_eq!(listed(cx), ["main-a", "main-b"]);
    open(&threads, "main-a", cx);
    cx.run_until_parked();
    threads.update(cx, |it, cx| {
        let work = it.profiles().items()[1].clone();
        it.select(work, cx);
    });
    assert_eq!(in_sight(&threads, cx), None, "it is of the other account");
    cx.run_until_parked();
    assert_eq!(listed(cx), ["work-a", "work-b"]);
}

/// The user would answer another conversation than the one that is open.
#[gpui_kit::test]
fn a_thread_that_is_being_opened_does_not_show_the_last_one(
    cx: &mut TestAppContext,
) {
    let (_, threads) = shown(cx);
    open(&threads, "main-a", cx);
    cx.run_until_parked();
    assert_eq!(in_sight(&threads, cx).as_deref(), Some("main-a"));
    open(&threads, "main-b", cx);
    assert_eq!(in_sight(&threads, cx), None);
    cx.run_until_parked();
    assert_eq!(in_sight(&threads, cx).as_deref(), Some("main-b"));
    // One that is read again stays in sight meanwhile.
    open(&threads, "main-b", cx);
    assert_eq!(in_sight(&threads, cx).as_deref(), Some("main-b"));
}

#[gpui_kit::test]
fn the_first_letter_of_a_message_starts_claude(cx: &mut TestAppContext) {
    let (talks, threads) = shown(cx);
    open(&threads, "main-a", cx);
    cx.run_until_parked();
    let started = |text: &str, cx: &mut TestAppContext| {
        let (id, text) = (ThreadId::new("main-a"), text.to_string());
        threads.update(cx, |it, cx| it.keep_draft(id, text, cx));
        cx.run_until_parked();
        talks.started.lock().unwrap().len()
    };
    assert_eq!(started(" ", cx), 0);
    assert_eq!(started(" a", cx), 1);
}

#[gpui_kit::test]
fn what_claude_says_is_told_once(cx: &mut TestAppContext) {
    let (talks, threads) = shown(cx);
    open(&threads, "main-a", cx);
    cx.run_until_parked();
    let mut events = cx.events(&threads);
    let mut told = |cx: &mut TestAppContext| {
        talks.news.send(&News::Changed(ThreadId::new("main-a")));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(30));
        cx.run_until_parked();
        let told = std::iter::from_fn(|| events.try_recv().ok());
        let told = told.filter(|it| matches!(it, Event::Said)).count();
        let items = cx.read(|cx| {
            let detail = threads.read(cx).detail().ready();
            detail.unwrap().items.len()
        });
        (told, items)
    };
    assert_eq!(told(cx), (0, 0), "nothing was said");
    talks.said.lock().unwrap().push("one");
    assert_eq!(told(cx), (1, 1));
    talks.said.lock().unwrap().push("two");
    assert_eq!(told(cx), (1, 2));
    assert_eq!(told(cx), (0, 2));
    *talks.said.lock().unwrap() = vec!["one", "another"];
    assert_eq!(told(cx), (1, 2));
}

fn workspace(name: &str) -> Workspace {
    Workspace {
        id: WorkspaceId::new(name),
        name: name.to_string(),
        label: name.to_string(),
        cwd: format!("/{name}").into(),
        missing: false,
    }
}

/// The window knows of `app`, which is in sight, and of these.
fn know(threads: &Entity<Threads>, others: &[&str], cx: &mut TestAppContext) {
    let names = ["app"].iter().chain(others);
    let workspaces = names.map(|it| workspace(it)).collect();
    threads.update(cx, |it, cx| it.know(workspaces, cx));
}

fn attention_of(
    threads: &Entity<Threads>,
    workspace: &str,
    cx: &TestAppContext,
) -> Option<Attention> {
    cx.read(|cx| threads.read(cx).attention_of(&WorkspaceId::new(workspace)))
}

/// The thread `b` of the workspace does something else now.
fn told(workspace: &str, status: ThreadStatus) -> News {
    News::Listed {
        workspace: WorkspaceId::new(workspace),
        thread: Thread {
            status,
            ..thread("main", "b")
        },
        was: ThreadStatus::Idle,
    }
}

#[gpui_kit::test]
fn the_state_of_threads_out_of_sight_is_known(cx: &mut TestAppContext) {
    let (talks, threads) = shown(cx);
    // News of a workspace whose list was not read are no list.
    talks.news.send(&told("shop", ThreadStatus::Failed));
    cx.run_until_parked();
    assert_eq!(attention_of(&threads, "shop", cx), None);

    *talks.status.lock().unwrap() = Some(ThreadStatus::Working);
    know(&threads, &["shop"], cx);
    cx.run_until_parked();
    let working = Some(Attention::Working);
    assert_eq!(attention_of(&threads, "shop", cx), working);
    talks.news.send(&told("shop", ThreadStatus::Waiting));
    cx.run_until_parked();
    let waiting = Some(Attention::Waiting);
    assert_eq!(attention_of(&threads, "shop", cx), waiting);
    assert_eq!(attention_of(&threads, "app", cx), None);

    // The palette reads the same lists.
    *talks.status.lock().unwrap() = Some(ThreadStatus::Failed);
    threads.update(cx, Threads::look_elsewhere);
    cx.run_until_parked();
    let failed = Some(Attention::Failed);
    assert_eq!(attention_of(&threads, "shop", cx), failed);
    cx.read(|cx| {
        let elsewhere = threads.read(cx).elsewhere();
        assert_eq!(elsewhere.len(), 1, "the one in sight is not elsewhere");
        assert_eq!(elsewhere[0].0.name, "shop");
        assert_eq!(elsewhere[0].1.len(), 2);
    });
}

#[gpui_kit::test]
fn a_folder_that_is_missing_is_not_read(cx: &mut TestAppContext) {
    let (talks, threads) = shown(cx);
    *talks.status.lock().unwrap() = Some(ThreadStatus::Working);
    let mut shop = workspace("shop");
    shop.missing = true;
    threads.update(cx, |it, cx| it.know(vec![shop.clone()], cx));
    cx.run_until_parked();
    assert_eq!(attention_of(&threads, "shop", cx), None);
    shop.missing = false;
    threads.update(cx, |it, cx| it.know(vec![shop], cx));
    cx.run_until_parked();
    let working = Some(Attention::Working);
    assert_eq!(attention_of(&threads, "shop", cx), working);
}

/// The row of threads would blink.
#[gpui_kit::test]
fn a_workspace_that_is_known_is_shown_at_once(cx: &mut TestAppContext) {
    let (talks, threads) = shown(cx);
    know(&threads, &["shop"], cx);
    cx.run_until_parked();
    for name in ["shop", "app"] {
        *talks.status.lock().unwrap() = None;
        threads.update(cx, Threads::read_list);
        cx.run_until_parked();
        let mut events = cx.events(&threads);
        *talks.status.lock().unwrap() = Some(ThreadStatus::Failed);
        threads.update(cx, |it, cx| {
            it.show(Some(WorkspaceId::new(name)), cx);
            assert_eq!(it.list().ready().map(Vec::len), Some(2));
        });
        // It is read again all the same, and who waits for the list hears of it.
        cx.run_until_parked();
        let failed = Some(Attention::Failed);
        assert_eq!(attention_of(&threads, name, cx), failed);
        let events = std::iter::from_fn(|| events.try_recv().ok());
        let listed = events.filter(|it| matches!(it, Event::Listed)).count();
        assert_eq!(listed, 1);
    }
}

/// The panel would blink with each look elsewhere.
#[gpui_kit::test]
fn the_open_conversation_is_here_at_once_after_a_return(cx: &mut TestAppContext) {
    let (_, threads) = shown(cx);
    know(&threads, &["shop"], cx);
    let go_to = |name: &str, cx: &mut TestAppContext| {
        let workspace = Some(WorkspaceId::new(name));
        threads.update(cx, |it, cx| it.show(workspace, cx));
        in_sight(&threads, cx)
    };
    open(&threads, "main-a", cx);
    cx.run_until_parked();
    assert_eq!(go_to("shop", cx), None);
    cx.run_until_parked();
    assert_eq!(go_to("app", cx).as_deref(), Some("main-a"));
    // Another one is not shown in its place.
    open(&threads, "main-b", cx);
    assert_eq!(in_sight(&threads, cx), None);
    cx.run_until_parked();
    assert_eq!(go_to("shop", cx), None);

    // What is gone is not kept, nor that of another account.
    open(&threads, "main-a", cx);
    cx.run_until_parked();
    go_to("app", cx);
    know(&threads, &[], cx);
    assert_eq!(go_to("shop", cx), None);
    know(&threads, &["shop"], cx);
    go_to("app", cx);
    open(&threads, "main-b", cx);
    cx.run_until_parked();
    go_to("shop", cx);
    threads.update(cx, |it, cx| {
        let work = it.profiles().items()[1].clone();
        it.select(work, cx);
    });
    assert_eq!(go_to("app", cx), None);
}

#[gpui_kit::test]
fn another_account_and_a_removal_forget_what_was_known(cx: &mut TestAppContext) {
    let (talks, threads) = shown(cx);
    *talks.status.lock().unwrap() = Some(ThreadStatus::Working);
    know(&threads, &["shop", "blog"], cx);
    cx.run_until_parked();
    let working = Some(Attention::Working);
    assert_eq!(attention_of(&threads, "shop", cx), working);

    know(&threads, &["blog"], cx);
    assert_eq!(attention_of(&threads, "shop", cx), None);
    assert_eq!(attention_of(&threads, "blog", cx), working);

    *talks.status.lock().unwrap() = Some(ThreadStatus::Waiting);
    threads.update(cx, |it, cx| {
        let work = it.profiles().items()[1].clone();
        it.select(work, cx);
        assert!(it.list().ready().is_none());
    });
    assert_eq!(attention_of(&threads, "blog", cx), None);
    // Those of the other account are read by themselves, and news of the last one do not mix with them.
    cx.run_until_parked();
    talks.news.send(&told("blog", ThreadStatus::Failed));
    cx.run_until_parked();
    let waiting = Some(Attention::Waiting);
    assert_eq!(attention_of(&threads, "blog", cx), waiting);
    assert_eq!(attention_of(&threads, "app", cx), waiting);
    assert_eq!(attention_of(&threads, "shop", cx), None);
}

/// The list was read before the news and comes after them.
#[gpui_kit::test]
fn a_list_does_not_take_back_what_was_told_while_it_was_read(
    cx: &mut TestAppContext,
) {
    let (talks, threads) = shown(cx);
    *talks.status.lock().unwrap() = Some(ThreadStatus::Working);
    // Which of the two comes first is by chance.
    for round in 0..30 {
        let name = format!("shop-{round}");
        let waits = told(&name, ThreadStatus::Waiting);
        *talks.late.lock().unwrap() = Some(waits);
        know(&threads, &[&name], cx);
        cx.run_until_parked();
        let waiting = Some(Attention::Waiting);
        assert_eq!(attention_of(&threads, &name, cx), waiting);

        // The same of the one in sight.
        let status = [ThreadStatus::Waiting, ThreadStatus::Failed][round % 2];
        *talks.late.lock().unwrap() = Some(told("app", status));
        threads.update(cx, Threads::read_list);
        cx.run_until_parked();
        let expected = [Attention::Waiting, Attention::Failed][round % 2];
        assert_eq!(attention_of(&threads, "app", cx), Some(expected));
    }
}

/// Nobody reads the conversation again once its panel is closed, so the older state would stay.
#[gpui_kit::test]
fn a_conversation_does_not_take_back_what_was_told_while_it_was_read(
    cx: &mut TestAppContext,
) {
    let (talks, threads) = shown(cx);
    // Which of the two comes first is by chance.
    for _ in 0..30 {
        *talks.late_read.lock().unwrap() = vec![
            News::Changed(ThreadId::new("main-b")),
            told("app", ThreadStatus::Failed),
        ];
        open(&threads, "main-b", cx);
        cx.run_until_parked();
        threads.update(cx, |it, cx| it.open(None, cx));
        cx.run_until_parked();
        let failed = Some(Attention::Failed);
        assert_eq!(attention_of(&threads, "app", cx), failed);
        threads.update(cx, Threads::read_list);
        cx.run_until_parked();
        assert_eq!(attention_of(&threads, "app", cx), None);
    }
}

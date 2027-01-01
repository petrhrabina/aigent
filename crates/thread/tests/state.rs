//! The threads of the window, over conversations that answer at once.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use ::thread::{
    Chat, ChatOption, ChatOptions, ClaudeState, Conversations, Decision, Error,
    Event, News, Profile, ProfileId, Queue, Thread, ThreadDetail, ThreadId,
    ThreadStatus, Threads,
};
use futures::channel::mpsc::UnboundedReceiver;
use git::Patch;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use loadable::{Listing, Loadable};
use project::ProjectId;
use transcript::{FileEdit, Item, ItemContent, ItemId};
use workspace::WorkspaceId;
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
        let threads = ["a", "b"].map(|name| thread(profile.as_str(), name));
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
        Ok(ThreadDetail {
            thread: thread(profile, name),
            items: items.collect(),
            chat: Some(Chat {
                options: ChatOptions::default(),
                models: Arc::default(),
                context: None,
                requests: Vec::new(),
                queue: Queue::default(),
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

    fn add(&self, _: &WorkspaceId, _: &ProfileId) -> Result<Thread, Error> {
        unreachable!("{HERE}")
    }

    fn of_worktree(
        &self,
        _: &WorkspaceId,
        _: &WorktreeId,
        _: &ProfileId,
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

    fn send(&self, _: &ThreadId, _: &str) -> Result<(), Error> {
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

    fn take_queued(&self, _: &ThreadId, _: u64) -> Result<String, Error> {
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

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use db::Database;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use diagnostics::{Capture, capture};
use document::{Copies, Document, FileId, News};
use document::{CopyError, DocumentOrigin, Saved};
use fake_world::{FakeWorld, long_conversation};
use git::Changed;
use gpui_kit::{App, AppContext as _, Context, Entity, TestAppContext};
use page::{Scope, Source as _};
use project::ProjectId;
use search::{Contents, End, FileMatches, Found, Id, Names, Query};
use serde_json::{Value, json};
use thread::{Attention, Conversations, SendMode, ThreadId, ThreadStatus, Threads};
use transcript::FileEdit;
use window::{
    Answer, CloseWindow, Layout, LocalStore, Notice, NoticeLevel, Panel, PanelSizes,
    Store, TabKind, View, WindowPlace, WindowState,
};
use workflow::{State, WorkflowId};
use workspace::Workspace;
use worktree::{Store as _, Worktree};

struct Test {
    capture: Capture,
    world: Arc<FakeWorld>,
    state: Entity<WindowState>,
}

fn start(name: &str, cx: &mut TestAppContext) -> Test {
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    start_with(capture(name), world, Layout::default(), cx)
}

fn start_with(
    capture: Capture,
    world: Arc<FakeWorld>,
    layout: Layout,
    cx: &mut TestAppContext,
) -> Test {
    let state = cx.new(|cx| {
        let diagnostics = capture.diagnostics.clone();
        WindowState::new(world.parts(), diagnostics, layout, cx)
    });
    cx.run_until_parked();
    Test {
        capture,
        world,
        state,
    }
}

impl Test {
    /// Does an action and waits until everything is loaded.
    fn act(
        &self,
        cx: &mut TestAppContext,
        action: impl FnOnce(&mut WindowState, &mut gpui_kit::Context<WindowState>),
    ) {
        self.state.update(cx, action);
        cx.run_until_parked();
    }

    /// As `read`, for what is in an entity of a part.
    fn look<T>(
        &self,
        cx: &TestAppContext,
        read: impl FnOnce(&WindowState, &gpui_kit::App) -> T,
    ) -> T {
        cx.read(|cx| read(self.state.read(cx), cx))
    }

    /// What the search in contents says.
    fn contents<T>(
        &self,
        cx: &TestAppContext,
        read: impl FnOnce(&Contents) -> T,
    ) -> T {
        self.look(cx, |state, cx| {
            read(state.search().unwrap().contents.read(cx))
        })
    }

    /// What the search in names says.
    fn names<T>(&self, cx: &TestAppContext, read: impl FnOnce(&Names) -> T) -> T {
        self.look(cx, |state, cx| read(state.search().unwrap().names.read(cx)))
    }

    /// Searches in contents.
    fn search(&self, query: Query, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| {
            let contents = state.search().unwrap().contents.clone();
            contents.update(cx, |it, cx| it.search(query, cx));
        });
    }

    /// Searches for a text, as the palette does.
    fn search_plain(&self, text: &str, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| {
            let contents = state.search().unwrap().contents.clone();
            contents.update(cx, |it, cx| it.search_plain(text.into(), cx));
        });
    }

    /// Finds files, as the palette does.
    fn find_files(&self, query: &str, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| {
            let names = state.search().unwrap().names.clone();
            names.update(cx, |it, cx| it.find(query.into(), cx));
        });
    }

    fn workspaces(&self, cx: &TestAppContext) -> Vec<Workspace> {
        cx.read(|cx| self.state.read(cx).workspaces(cx).items().to_vec())
    }

    /// As [`Self::read`], for what is in the parts of the application.
    fn read_with<T>(
        &self,
        cx: &TestAppContext,
        read: impl FnOnce(&WindowState, &App) -> T,
    ) -> T {
        cx.read(|cx| read(self.state.read(cx), cx))
    }

    fn read<T>(
        &self,
        cx: &TestAppContext,
        read: impl FnOnce(&WindowState) -> T,
    ) -> T {
        cx.read(|cx| read(self.state.read(cx)))
    }

    fn select_workspace(&self, index: usize, cx: &mut TestAppContext) {
        let workspace = self.workspaces(cx)[index].clone();
        self.act(cx, |state, cx| state.select_workspace(workspace, cx));
    }

    /// Stops the threads of the mock world, so that nobody is asked about them.
    fn stop_threads(&self, cx: &mut TestAppContext) {
        for (_, thread) in Conversations::busy(self.world.as_ref()) {
            Conversations::stop(self.world.as_ref(), &thread.id).unwrap();
        }
        cx.run_until_parked();
    }

    /// The first one of the repository in sight.
    fn worktree(&self, cx: &TestAppContext) -> Worktree {
        self.read_with(cx, |state, cx| state.worktrees(cx).items()[0].clone())
    }

    /// Opens the first worktree of the repository in sight. Its tab is then the next one.
    fn open_worktree(&self, cx: &mut TestAppContext) -> Worktree {
        let worktree = self.worktree(cx);
        let (cwd, main) = (worktree.cwd.clone(), self.cwd(cx));
        self.act(cx, |state, cx| state.open_worktree(cwd, main, None, cx));
        assert_eq!(self.cwd(cx), worktree.cwd);
        worktree
    }

    /// The thread that runs in the folder.
    fn thread_in(&self, cwd: &Path, cx: &TestAppContext) -> ThreadId {
        self.read_with(cx, |state, cx| {
            let mut threads = state.all_threads(cx).iter();
            threads.find(|it| it.cwd == cwd).unwrap().id.clone()
        })
    }

    fn project(&self, name: &str, cx: &TestAppContext) -> ProjectId {
        self.read_with(cx, |state, cx| {
            let project =
                state.projects(cx).items().iter().find(|it| it.name == name);
            project.unwrap().id.clone()
        })
    }

    /// Opens the first page of a project.
    fn open_project(&self, name: &str, cx: &mut TestAppContext) -> View {
        let scope = Scope::Project(self.project(name, cx));
        let page = self.world.folder(&scope, "").unwrap().remove(0);
        self.act(cx, |state, cx| state.open_page(scope, page, cx));
        self.read(cx, |state| state.view.clone())
    }
}

/// Changes the threads as their view does.
fn talk<R>(
    state: &WindowState,
    cx: &mut Context<WindowState>,
    change: impl FnOnce(&mut Threads, &mut Context<Threads>) -> R,
) -> R {
    let threads = state.threads().expect("there is a Claude").clone();
    threads.update(cx, change)
}

#[gpui_kit::test]
fn everything_of_the_first_workspace_is_loaded(cx: &mut TestAppContext) {
    let test = start("state-loads", cx);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.workspace.as_ref().unwrap().name, "aigent");
        assert_eq!(state.projects(cx).items().len(), 4);
        assert_eq!(state.workflows().unwrap().read(cx).list().items().len(), 3);
        assert!(state.thread_list(cx).unwrap().ready().is_some());
        assert_eq!(state.view, View::Overview);
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn what_the_threads_of_all_workspaces_want_is_known_after_a_start(
    cx: &mut TestAppContext,
) {
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    let capture = capture("state-attention");
    let notices = Rc::new(RefCell::new(Vec::new()));
    let state = cx.new(|cx| {
        let diagnostics = capture.diagnostics.clone();
        WindowState::new(world.parts(), diagnostics, Layout::default(), cx)
    });
    cx.update(|cx| {
        let notices = notices.clone();
        cx.subscribe(&state, move |_, notice: &Notice, _| {
            notices.borrow_mut().push(notice.title.clone());
        })
        .detach();
    });
    cx.run_until_parked();
    let test = Test {
        capture,
        world,
        state,
    };
    let attention = |index: usize, cx: &TestAppContext| {
        let id = test.workspaces(cx)[index].id.clone();
        test.read_with(cx, |state, cx| state.attention_of(&id, cx))
    };
    assert_eq!(attention(1, cx), Some(Attention::Working));
    assert_eq!(attention(4, cx), None);
    // The threads of one workspace cannot be loaded and one of another is damaged. Nobody has asked for them.
    assert_eq!(attention(2, cx), None);
    assert_eq!(*notices.borrow(), [] as [String; 0]);
    test.capture.expect_errors(&[]);

    // The one that works ends out of sight.
    let builders = test.workspaces(cx)[1].id.clone();
    let busy = Conversations::busy(test.world.as_ref());
    let (_, thread) = busy.iter().find(|(of, _)| *of == builders).unwrap();
    for (status, expected) in [
        (ThreadStatus::Waiting, Attention::Waiting),
        (ThreadStatus::Idle, Attention::Done),
    ] {
        let items = long_conversation(3);
        test.world.give_items(&thread.id, items, status).unwrap();
        cx.run_until_parked();
        assert_eq!(attention(1, cx), Some(expected));
    }

    // One that is added later is known too.
    test.act(cx, |state, cx| state.add_workspace("/code/shop".into(), cx));
    test.select_workspace(0, cx);
    let shop = test.workspaces(cx)[6].id.clone();
    test.read_with(cx, |state, cx| {
        let threads = state.threads().unwrap().read(cx);
        assert!(threads.elsewhere().iter().any(|(it, _)| it.id == shop));
    });
}

#[gpui_kit::test]
fn failure_is_kept_shown_and_written_with_what_led_to_it(cx: &mut TestAppContext) {
    let test = start("state-fails", cx);
    test.select_workspace(2, cx);
    let error = test
        .read_with(cx, |state, cx| {
            state.thread_list(cx).unwrap().error().cloned()
        })
        .unwrap();
    assert_eq!(error.to_string(), "The threads cannot be loaded");

    let problem = test.capture.diagnostics.problems().pop().unwrap();
    let actions = problem.record["actions"].as_array().unwrap();
    assert_eq!(actions.last().unwrap()["message"], "select workspace");
    assert_eq!(actions.last().unwrap()["fields"]["detail"], "phpilot");
    assert_eq!(problem.record["state"]["workspace"], "phpilot");
    assert_eq!(problem.record["error"].as_array().unwrap().len(), 3);
    assert_eq!(problem.record["spans"][0]["fields"]["operation"], "threads");

    // The second attempt succeeds and the error goes away.
    test.act(cx, WindowState::retry_threads);
    assert!(test.read_with(cx, |state, cx| {
        state.thread_list(cx).unwrap().ready().is_some()
    }));
    test.capture
        .expect_errors(&["The threads cannot be loaded"]);
}

#[gpui_kit::test]
fn damaged_thread_is_reported_once_and_the_others_are_shown(
    cx: &mut TestAppContext,
) {
    let test = start("state-partial", cx);
    test.select_workspace(1, cx);
    test.act(cx, |state, cx| talk(state, cx, Threads::read_list));
    let problems = test.capture.diagnostics.problems();
    assert_eq!(problems.len(), 1);
    assert_eq!((problems[0].level(), problems[0].repeated), ("WARN", 0));
    assert!(!test.read_with(cx, |state, cx| state.all_threads(cx).is_empty()));
}

#[gpui_kit::test]
fn project_is_created_and_opened(cx: &mut TestAppContext) {
    let test = start("state-project", cx);
    test.act(cx, |state, cx| {
        state
            .create_project("Returns".into(), "No task yet".into(), cx)
            .detach();
    });
    // Its first page is in the center, and the panel has the tree with it.
    let scope = Scope::Project(test.project("Returns", cx));
    test.read(cx, |state| {
        let (of, id) = state.page_in_sight().unwrap();
        assert_eq!((of, id), (&scope, "about-the-project.mdx"));
        assert_eq!(state.panel, Panel::Pages);
        assert!(!state.is_sidebar_collapsed);
    });

    // The rules refuse the same name, that is only a warning.
    test.act(cx, |state, cx| {
        state
            .create_project("returns".into(), String::new(), cx)
            .detach();
    });
    let problem = test.capture.diagnostics.problems().pop().unwrap();
    assert_eq!(problem.level(), "WARN");
    assert!(problem.summary().contains("already exists"));

    test.act(cx, window::WindowState::go_home);
    test.read(cx, |state| {
        assert_eq!(state.view, View::Overview);
        assert_eq!(state.page_in_sight(), None);
    });
}

#[gpui_kit::test]
fn failed_run_is_written_and_kept_in_the_history(cx: &mut TestAppContext) {
    let test = start("state-run", cx);
    test.select_workspace(1, cx);
    test.act(cx, |state, cx| {
        state.open_workflow(WorkflowId::new("release"), cx);
        let release = WorkflowId::new("release");
        state.start_run(release, None, 100.0, cx).unwrap().detach();
    });
    let run = test
        .read_with(cx, |state, cx| state.open_run_id(cx).cloned())
        .unwrap();
    let run_state = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.find_run(&run, cx).unwrap().state)
    };
    assert_eq!(run_state(cx), State::Running);

    test.world.skip(Duration::from_secs(60));
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert_eq!(run_state(cx), State::Failed);
    test.capture.expect_errors(&["the workflow Release failed"]);
}

#[gpui_kit::test]
fn a_run_out_of_sight_is_told_of_once_and_one_in_sight_is_not(
    cx: &mut TestAppContext,
) {
    let test = start("state-run-notice", cx);
    let told = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let told = told.clone();
        cx.subscribe(&test.state, move |_, notice: &Notice, _| {
            told.borrow_mut().push(notice.title.clone());
        })
        .detach();
    });
    test.select_workspace(1, cx);
    let release = WorkflowId::new("release");
    let run = |cx: &mut TestAppContext| {
        let release = release.clone();
        test.act(cx, |state, cx| {
            state.open_workflow(release.clone(), cx);
            state.start_run(release, None, 100.0, cx).unwrap().detach();
        });
    };
    let end = |cx: &mut TestAppContext| {
        test.world.skip(Duration::from_secs(60));
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        let titles = std::mem::take(&mut *told.borrow_mut());
        titles.iter().filter(|it| *it == "Release failed").count()
    };
    told.borrow_mut().clear();
    run(cx);
    assert_eq!(end(cx), 0);
    test.read_with(cx, |state, cx| {
        let run = state.shown_run(cx).unwrap();
        assert_eq!(run.state, State::Failed);
        assert!(
            state
                .workflows()
                .unwrap()
                .read(cx)
                .whole()
                .ready()
                .is_some()
        );
    });
    run(cx);
    test.act(cx, window::WindowState::go_home);
    assert_eq!(end(cx), 1);
    // Also from another workspace.
    run(cx);
    test.select_workspace(0, cx);
    assert_eq!(end(cx), 1);
    test.capture.expect_errors(&["the workflow Release failed"]);
}

#[gpui_kit::test]
fn a_new_worktree_is_a_workspace_with_threads_of_its_own(cx: &mut TestAppContext) {
    let test = start("state-worktree", cx);
    let threads = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.all_threads(cx).to_vec())
    };
    let before = threads(cx);
    test.act(cx, |state, cx| {
        state
            .add_worktree("second-try".into(), None, None, cx)
            .detach();
    });
    // It stands right after its repository, and another click does not open it again.
    let after = "aigent second-try* builders phpilot zed-fork gpui chat-scroll";
    assert_eq!(workspaces(&test, cx), after);
    let (main, open) = (
        test.workspaces(cx)[0].clone(),
        test.workspaces(cx)[1].clone(),
    );
    assert_eq!((&open.main, open.owner()), (&main.cwd, &main.id));
    for _ in 0..2 {
        test.state.update(cx, |state, cx| {
            state.open_worktree(open.cwd.clone(), main.cwd.clone(), None, cx);
        });
    }
    cx.run_until_parked();
    assert_eq!(workspaces(&test, cx), after);

    // What is of the repository is the same here.
    test.read_with(cx, |state, cx| {
        assert_eq!(state.projects(cx).items().len(), 4);
        assert_eq!(state.workflows().unwrap().read(cx).list().items().len(), 3);
    });
    assert_eq!(threads(cx), []);
    test.act(cx, WindowState::create_thread);
    let new = threads(cx).remove(0);
    assert_eq!(new.cwd, open.cwd);
    assert_eq!(
        test.read(cx, |it| it.shown_thread().cloned()),
        Some(new.id.clone())
    );
    test.select_workspace(0, cx);
    assert_eq!(threads(cx), before);

    // Out of the list its thread is at the repository.
    test.act(cx, |state, cx| state.remove_workspace(open.id.clone(), cx));
    assert!(threads(cx).iter().any(|it| it.id == new.id));
    assert!(test.read_with(cx, |state, cx| {
        state
            .closed_worktrees(cx)
            .iter()
            .any(|it| it.cwd == open.cwd)
    }));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_thread_is_in_the_tab_of_its_folder_and_never_in_two(cx: &mut TestAppContext) {
    let test = start("state-threads-divided", cx);
    let all = test.read_with(cx, |state, cx| state.all_threads(cx).to_vec());
    let worktree = test.worktree(cx);
    let inside = test.thread_in(&worktree.cwd, cx);
    let attention = |index: usize, cx: &TestAppContext| {
        let id = test.workspaces(cx)[index].id.clone();
        test.read_with(cx, |state, cx| state.attention_of(&id, cx))
    };
    // The tab is not there, so a click on the thread opens it.
    test.act(cx, |state, cx| state.open_thread(inside.clone(), cx));
    assert_eq!(test.cwd(cx), worktree.cwd);
    assert_eq!(test.workspaces(cx).len(), 7);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.shown_thread(), Some(&inside));
        assert_eq!(state.conversation(cx).unwrap().thread.id, inside);
    });
    let ids = |index: usize, cx: &mut TestAppContext| {
        test.select_workspace(index, cx);
        test.read_with(cx, |state, cx| {
            let threads = state.all_threads(cx).iter();
            threads.map(|it| it.id.clone()).collect::<Vec<_>>()
        })
    };
    let [main, own] = [0, 1].map(|index| ids(index, cx));
    assert_eq!(own, std::slice::from_ref(&inside));
    assert_eq!(main.len() + own.len(), all.len());
    assert!(!main.contains(&inside));
    // Each tab says only what its own threads want.
    assert_eq!(attention(1, cx), Some(Attention::Waiting));
    test.world
        .give_items(&inside, long_conversation(3), ThreadStatus::Idle)
        .unwrap();
    cx.run_until_parked();
    assert_eq!(attention(1, cx), None);
    assert_eq!(attention(0, cx), Some(Attention::Failed));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_thread_made_while_the_list_is_read_stays_open(cx: &mut TestAppContext) {
    let test = start("state-thread-made", cx);
    // The order of the two in the background is by chance.
    for _ in 0..30 {
        let before = test.read_with(cx, |state, _| state.shown_thread().cloned());
        test.act(cx, |state, cx| {
            state.create_thread(cx);
            talk(state, cx, Threads::read_list);
        });
        test.read_with(cx, |state, cx| {
            let shown = state.shown_thread().expect("the new thread is open");
            assert_ne!(Some(shown), before.as_ref());
            assert!(state.find_thread(shown, cx).is_some());
        });
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn answer_is_read_until_it_ends_and_a_failure_is_written(cx: &mut TestAppContext) {
    let test = start("state-chat", cx);
    test.act(cx, window::WindowState::create_thread);
    let thread = test.read_with(cx, |state, cx| {
        state.conversation(cx).unwrap().thread.id.clone()
    });
    let status = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            state.find_thread(&thread, cx).unwrap().status
        })
    };
    let pass = |cx: &mut TestAppContext| {
        test.world.skip(Duration::from_secs(60));
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    };

    let send = |text: &'static str, cx: &mut TestAppContext| {
        let thread = thread.clone();
        test.act(cx, move |state, cx| {
            talk(state, cx, |it, cx| {
                it.send(thread, text.into(), SendMode::AfterTurn, cx)
            })
            .detach();
        });
    };
    send("Fix the total", cx);
    assert_eq!(status(cx), ThreadStatus::Working);
    pass(cx);
    assert_eq!(status(cx), ThreadStatus::Idle);
    // It finished before the user's eyes, so it has no mark.
    assert!(test.read_with(cx, |state, cx| {
        state.all_threads(cx).iter().all(|it| !it.unread)
    }));
    test.capture.expect_errors(&[]);

    send("Now fail", cx);
    pass(cx);
    assert_eq!(status(cx), ThreadStatus::Failed);
    test.capture.expect_errors(&["the thread failed"]);
}

#[gpui_kit::test]
fn the_tools_of_a_worktree_work_in_its_folder(cx: &mut TestAppContext) {
    let test = start("state-tools-worktree", cx);
    let branch = |cx: &TestAppContext| {
        test.look(cx, |state, cx| state.git_status(cx).unwrap().branch.clone())
    };
    assert_eq!(branch(cx).as_deref(), Some("macos-only"));
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));

    let worktree = test.open_worktree(cx);
    test.look(cx, |state, cx| {
        assert_eq!(state.git_status(cx).unwrap().changes.len(), 4);
        assert!(state.tabs.is_empty(), "the file is of the repository");
    });
    assert_eq!(branch(cx).as_deref(), Some("remove-acp"));
    test.act(cx, |state, cx| {
        state.open_diff("docs/agent-panel.md".into(), cx);
    });
    test.look(cx, |state, cx| {
        let tabs: Vec<_> = state.tabs.iter().map(|it| (it.kind, &it.cwd)).collect();
        assert_eq!(tabs, [(TabKind::Diff, &worktree.cwd)]);
        let patch = state.active_diff(cx).unwrap().ready().unwrap();
        assert!(patch.text.contains("+++ b/docs/agent-panel.md"));
    });

    test.select_workspace(0, cx);
    assert_eq!(test.tabs(cx), ["README.md"]);
    assert_eq!(branch(cx).as_deref(), Some("macos-only"));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn commit_takes_the_staged_files_and_closes_their_diffs(cx: &mut TestAppContext) {
    let test = start("state-commit", cx);
    let changes = |cx: &TestAppContext| {
        test.look(cx, |state, cx| {
            let changes = state.git_status(cx).unwrap().changes.iter();
            changes.map(|it| it.path.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(changes(cx), ["docs/testing.md", "Taskfile.yml"]);
    for path in ["docs/testing.md", "Taskfile.yml"] {
        test.act(cx, |state, cx| state.open_diff(path.into(), cx));
    }

    // Without selected files the commit is refused, that is only a warning.
    test.act(cx, |state, cx| {
        let git = state.changes().unwrap().clone();
        git.update(cx, |it, cx| it.commit("docs: tools".into(), cx).detach());
    });
    assert_eq!(changes(cx).len(), 2);
    test.act(cx, |state, cx| {
        let git = state.changes().unwrap().clone();
        git.update(cx, |it, cx| {
            let change = it.changed()[0].clone();
            it.set_staged(&[change], true, cx);
        });
    });
    test.act(cx, |state, cx| {
        let git = state.changes().unwrap().clone();
        git.update(cx, |it, cx| it.commit("docs: tools".into(), cx).detach());
    });
    assert_eq!(changes(cx), ["Taskfile.yml"]);
    test.look(cx, |state, cx| {
        let tabs: Vec<_> = state.tabs.iter().map(|it| it.path.as_str()).collect();
        assert_eq!(tabs, ["Taskfile.yml"]);
        let patch = state.active_diff(cx).unwrap().ready().unwrap();
        assert!(patch.text.contains("Taskfile.yml"));
    });
    let problem = test.capture.diagnostics.problems().pop().unwrap();
    assert!(problem.summary().contains("Nothing is staged"));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn back_and_forward_return_to_the_places(cx: &mut TestAppContext) {
    let test = start("state-history", cx);
    let place = |cx: &TestAppContext| test.read(cx, |state| state.view.clone());
    let page = test.open_project("Remove ACP", cx);
    test.act(cx, window::WindowState::open_problems);
    test.act(cx, window::WindowState::go_home);
    assert_eq!(place(cx), View::Overview);

    test.act(cx, window::WindowState::go_back);
    assert_eq!(place(cx), View::Problems);
    test.act(cx, window::WindowState::go_back);
    assert_eq!(place(cx), page);
    test.act(cx, window::WindowState::go_back);
    assert_eq!(place(cx), View::Overview);
    assert!(test.read(cx, |state| state.back.is_empty()));
    test.act(cx, window::WindowState::go_back);

    test.act(cx, window::WindowState::go_forward);
    assert_eq!(place(cx), page);
    // A new place drops the way forward.
    test.act(cx, window::WindowState::go_home);
    assert!(test.read(cx, |state| state.forward.is_empty()));

    // Another workspace starts with an empty history.
    test.select_workspace(1, cx);
    assert!(test.read(cx, |state| state.back.is_empty() && state.tabs.is_empty()));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn thread_opens_in_the_panel_and_the_page_stays(cx: &mut TestAppContext) {
    let test = start("state-panel", cx);
    let page = test.open_project("Remove ACP", cx);
    let history = test.read(cx, |state| state.back.len());
    let thread = test.read_with(cx, |state, cx| state.thread_tabs(cx)[0].id.clone());
    let panel = |cx: &TestAppContext| {
        test.read(cx, |state| {
            (state.is_thread_open, state.shown_thread().cloned())
        })
    };

    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    assert_eq!(panel(cx), (true, Some(thread.clone())));
    test.read_with(cx, |state, cx| {
        // A thread is no page: neither the center nor the history changed.
        assert_eq!((&state.view, state.back.len()), (&page, history));
        assert_eq!(state.conversation(cx).unwrap().thread.id, thread);
    });

    // A second click on the same tab closes the panel, the thread stays selected.
    test.act(cx, |state, cx| state.toggle_thread(thread.clone(), cx));
    assert_eq!(panel(cx), (false, None));
    assert_eq!(
        test.read(cx, |state| state.selected_thread.clone()),
        Some(thread.clone())
    );
    test.act(cx, window::WindowState::toggle_thread_panel);
    assert_eq!(panel(cx), (true, Some(thread.clone())));
    let other = test.read_with(cx, |state, cx| state.thread_tabs(cx)[1].id.clone());
    test.act(cx, |state, cx| state.toggle_thread(other.clone(), cx));
    assert_eq!(panel(cx), (true, Some(other)));

    test.act(cx, window::WindowState::go_back);
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Overview);
    assert!(panel(cx).0);
    // The thread belonged to the workspace, another one closes the panel.
    test.select_workspace(1, cx);
    assert_eq!(panel(cx), (false, None));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn page_tab_is_always_there_and_files_come_after_it(cx: &mut TestAppContext) {
    let test = start("state-tabs", cx);
    let tabs =
        |cx: &TestAppContext| test.read(cx, |state| (state.tabs.len(), state.tab));
    assert_eq!(tabs(cx), (0, None));
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    assert_eq!(tabs(cx), (1, Some(0)));

    // A new page is shown in its tab, the file stays open next to it.
    test.act(cx, window::WindowState::open_problems);
    assert_eq!(tabs(cx), (1, None));
    test.act(cx, |state, cx| state.select_tab(0, cx));
    assert_eq!(tabs(cx), (1, Some(0)));
    test.act(cx, window::WindowState::go_back);
    assert_eq!(tabs(cx), (1, None));
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Overview);

    test.act(cx, |state, cx| state.open_file("Taskfile.yml".into(), cx));
    assert_eq!(tabs(cx), (2, Some(1)));
    test.act(cx, window::WindowState::select_page_tab);
    // A closed file does not switch away from the tab of the page.
    test.act(cx, |state, cx| state.close_tab(0, cx));
    assert_eq!(tabs(cx), (1, None));
    test.act(cx, |state, cx| state.select_tab(0, cx));
    assert!(test.read_with(cx, |state, cx| state.active_file(cx).is_some()));
    // After the last file the page is left.
    test.act(cx, |state, cx| state.close_tab(0, cx));
    assert_eq!(tabs(cx), (0, None));
    test.capture.expect_errors(&[]);
}

/// Its language server works as long as the file is open.
#[gpui_kit::test]
fn a_file_is_open_in_the_backend_as_long_as_its_tab(cx: &mut TestAppContext) {
    let test = start("state-document", cx);
    let cwd = test.read(cx, |state| state.cwd().unwrap());
    let revision = |path: &str| {
        let content = test.world.text(&cwd, path);
        content.ok().map(|content| content.revision)
    };
    let (readme, tasks) = ("README.md", "Taskfile.yml");
    test.act(cx, |state, cx| state.open_file(readme.into(), cx));
    assert_eq!(revision(readme), Some(1));
    // The world asks for the whole text, which has another number then.
    test.world.send_documents(&News::OutOfStep(FileId {
        cwd: cwd.clone(),
        path: readme.into(),
    }));
    cx.run_until_parked();
    assert_eq!(revision(readme), Some(2));

    // It is the same document after the tab was left, and a second opening of the file goes to it.
    test.act(cx, |state, cx| state.open_file(tasks.into(), cx));
    test.act(cx, window::WindowState::select_page_tab);
    assert_eq!((revision(readme), revision(tasks)), (Some(2), Some(1)));
    test.act(cx, |state, cx| state.open_file(readme.into(), cx));
    assert_eq!(
        test.read(cx, |state| (state.tabs.len(), state.tab)),
        (2, Some(0))
    );
    test.act(cx, WindowState::retry_tab);
    assert_eq!(revision(readme), Some(2));
    test.act(cx, |state, cx| state.close_tab(0, cx));
    assert_eq!((revision(readme), revision(tasks)), (None, Some(1)));
    test.capture.expect_errors(&[]);
}

const README: &str = "README.md";
const TASKS: &str = "Taskfile.yml";

impl Test {
    fn cwd(&self, cx: &TestAppContext) -> PathBuf {
        self.read(cx, |state| state.workspace.clone().unwrap().cwd)
    }

    fn document(&self, path: &str, cx: &TestAppContext) -> Entity<Document> {
        self.read_with(cx, |state, cx| {
            let tab = state.tabs.iter().find(|it| it.path == path).unwrap();
            let file = state.file_of(tab, cx).unwrap();
            file.document.ready().unwrap().clone()
        })
    }

    /// Writes a letter to the start of the file. That needs an editor, and that needs a window.
    fn write(&self, path: &str, text: &str, cx: &mut TestAppContext) {
        let document = self.document(path, cx);
        cx.update(gpui_kit::init);
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            let editor = document
                .update(cx, |document, cx| document.editor(window, cx, |it| it));
            editor.update(cx, |editor, cx| editor.insert(text, window, cx));
        });
        cx.run_until_parked();
    }

    /// Opens the file and writes `x` to its start.
    fn open_unsaved(&self, path: &str, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| state.open_file(path.into(), cx));
        self.write(path, "x", cx);
    }

    fn on_disk(&self, path: &str, cx: &TestAppContext) -> String {
        self.world.file_on_disk(&self.cwd(cx), path).unwrap()
    }

    /// Opens a file that Claude has edited, from the diff of its edit.
    fn open_edited(&self, path: &Path, cx: &mut TestAppContext) {
        let edit = FileEdit {
            path: path.to_path_buf(),
            is_new: false,
            lines: None,
            texts: None,
        };
        self.act(cx, |state, cx| {
            let main = state.workspace.clone().unwrap().main;
            state.open_edit(&main, &edit, cx);
            let index = state.tab.unwrap();
            let tab = state.active_tab().unwrap().path.clone();
            state.open_file_of_diff(tab, None, cx);
            state.close_tab(index, cx);
        });
    }

    /// Asks to delete the worktree in sight.
    fn delete_worktree(&self, cx: &mut TestAppContext) {
        let id = self.read(cx, |state| state.workspace.clone().unwrap().id);
        self.act(cx, |state, cx| state.delete_worktree(&id, cx));
    }

    /// The paths of the tabs, those with something unsaved have a star.
    fn tabs(&self, cx: &TestAppContext) -> Vec<String> {
        self.read_with(cx, |state, cx| {
            let tabs = state.tabs.iter().map(|tab| {
                let file = state.file_of(tab, cx);
                let is_unsaved = file.is_some_and(|it| it.state.is_unsaved);
                format!("{}{}", tab.path, if is_unsaved { "*" } else { "" })
            });
            tabs.collect()
        })
    }

    /// The files of the question that waits for an answer.
    fn asked(&self, cx: &TestAppContext) -> Option<Vec<String>> {
        self.read(cx, |state| state.question.clone().map(|it| it.files))
    }

    fn answer(&self, answer: Answer, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| state.answer(answer, cx));
    }

    /// The names of the threads in the question.
    fn asked_threads(&self, cx: &TestAppContext) -> Vec<String> {
        let question = self.read(cx, |state| state.question.clone());
        let threads = question.map_or_default(|it| it.threads);
        threads.into_iter().map(|it| it.title).collect()
    }

    /// How many files are open, in whatever workspace.
    fn open_files(&self, cx: &TestAppContext) -> usize {
        self.read_with(cx, |state, cx| {
            state.documents().unwrap().read(cx).files().count()
        })
    }

    /// How many times the world has done it, by the log of the run.
    fn calls(&self, operation: &str) -> usize {
        let log = fs::read_to_string(self.capture.diagnostics.run_file()).unwrap();
        let done = format!("{operation} is done");
        log.lines().filter(|line| line.contains(&done)).count()
    }

    /// The titles of the notifications from now on.
    fn notices(&self, cx: &mut TestAppContext) -> Rc<RefCell<Vec<String>>> {
        let notices = Rc::new(RefCell::new(Vec::new()));
        let told = notices.clone();
        cx.update(|cx| {
            cx.subscribe(&self.state, move |_, notice: &Notice, _| {
                told.borrow_mut().push(notice.title.clone());
            })
            .detach();
        });
        notices
    }

    /// Counts how many times the window was to be closed.
    fn count_closing(&self, cx: &mut TestAppContext) -> Rc<Cell<usize>> {
        let count = Rc::new(Cell::new(0));
        let counted = count.clone();
        cx.update(|cx| {
            cx.subscribe(&self.state, move |_, _: &CloseWindow, _| {
                counted.set(counted.get() + 1);
            })
            .detach();
        });
        count
    }
}

#[gpui_kit::test]
fn an_unsaved_tab_is_closed_only_after_an_answer(cx: &mut TestAppContext) {
    let test = start("state-close", cx);
    test.open_unsaved(README, cx);
    test.open_unsaved(TASKS, cx);
    let close = |index: usize, cx: &mut TestAppContext| {
        test.act(cx, |state, cx| state.close_tab(index, cx));
    };
    close(0, cx);
    assert_eq!(test.asked(cx), Some(vec![README.to_string()]));
    // Another wish does not take the place of the question.
    close(1, cx);
    assert_eq!(test.asked(cx), Some(vec![README.to_string()]));
    test.answer(Answer::Cancel, cx);
    assert_eq!(test.tabs(cx), ["README.md*", "Taskfile.yml*"]);

    close(0, cx);
    test.answer(Answer::Save, cx);
    assert_eq!(test.tabs(cx), ["Taskfile.yml*"]);
    assert!(test.on_disk(README, cx).starts_with('x'));
    close(0, cx);
    test.answer(Answer::Discard, cx);
    assert_eq!((test.tabs(cx).len(), test.asked(cx)), (0, None));
    assert!(!test.on_disk(TASKS, cx).starts_with('x'));

    // One without anything unsaved is not asked about.
    test.act(cx, |state, cx| state.open_file(README.into(), cx));
    close(0, cx);
    assert_eq!((test.tabs(cx).len(), test.asked(cx)), (0, None));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_save_that_fails_keeps_what_was_to_be_closed(cx: &mut TestAppContext) {
    let test = start("state-close-fails", cx);
    test.stop_threads(cx);
    let closing = test.count_closing(cx);
    test.open_unsaved(README, cx);
    test.open_unsaved(TASKS, cx);
    test.act(cx, window::WindowState::select_page_tab);
    let ends = [
        Err(CopyError::Failed(document::Error::NotNow(README.into()))),
        Ok(Saved::Broken {
            message: "The disk is full".into(),
            left: DocumentOrigin::new("a half".into()),
        }),
        Ok(Saved::Refused),
    ];
    for end in ends {
        test.world.end_next_save(end);
        assert!(!test.state.update(cx, window::WindowState::close_window));
        cx.run_until_parked();
        test.answer(Answer::Save, cx);
        // The one that was not saved is in sight, the other one was saved.
        assert_eq!(test.tabs(cx), ["README.md*", "Taskfile.yml"]);
        assert_eq!(test.read(cx, |state| state.tab), Some(0));
        assert_eq!((test.asked(cx), closing.get()), (None, 0));
    }
    // It broke off before, so the text is saved again though nothing was written since.
    test.act(cx, window::WindowState::save_file);
    let file = test.document(README, cx);
    let state = cx.read(|cx| file.read(cx).state().clone());
    let expected = document::DocumentState {
        has_changes: true,
        ..Default::default()
    };
    assert_eq!(state, expected);
    test.capture
        .expect_errors(&["a document was not saved", "a save broke off"]);
}

#[gpui_kit::test]
fn what_is_written_after_the_question_is_asked_about_too(cx: &mut TestAppContext) {
    let test = start("state-asked-again", cx);
    test.stop_threads(cx);
    let closing = test.count_closing(cx);
    test.open_unsaved(README, cx);
    test.act(cx, |state, cx| state.open_file(TASKS.into(), cx));
    test.act(cx, |state, cx| {
        assert!(!state.close_window(cx));
    });
    assert_eq!(test.asked(cx), Some(vec![README.to_string()]));
    test.write(TASKS, "y", cx);
    test.answer(Answer::Discard, cx);
    let both = Some(vec![README.to_string(), TASKS.to_string()]);
    assert_eq!((test.asked(cx), closing.get()), (both, 0));
    test.answer(Answer::Discard, cx);
    assert_eq!((test.asked(cx), closing.get()), (None, 1));
    // The end of the application asks again, there is nothing more to say.
    assert!(test.state.update(cx, window::WindowState::close_window));
    test.capture.expect_errors(&[]);
}

/// The end of the process would cut its write in the middle.
#[gpui_kit::test]
fn a_window_waits_for_the_save_under_way(cx: &mut TestAppContext) {
    let test = start("state-close-waits", cx);
    test.stop_threads(cx);
    let closing = test.count_closing(cx);
    test.open_unsaved(README, cx);
    let is_safe = test.state.update(cx, |state, cx| {
        state.save_file(cx);
        state.close_window(cx)
    });
    assert!(!is_safe && closing.get() == 0);
    cx.run_until_parked();
    // It has ended well, so there is nothing to ask.
    assert_eq!((test.asked(cx), closing.get()), (None, 1));
    assert!(test.on_disk(README, cx).starts_with('x'));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_switch_asks_nothing_and_what_is_lost_is_asked_about_later(
    cx: &mut TestAppContext,
) {
    let test = start("state-switch", cx);
    let shown = |cx: &TestAppContext| {
        test.read(cx, |state| state.workspace.clone().unwrap().name)
    };
    test.open_unsaved(README, cx);
    let of_aigent = test.cwd(cx);
    test.select_workspace(1, cx);
    assert_eq!((test.asked(cx), shown(cx).as_str()), (None, "builders"));
    assert_eq!(test.tabs(cx), [""; 0]);
    // The same with one that is added.
    test.act(cx, |state, cx| state.add_workspace("/code/shop".into(), cx));
    assert_eq!((test.asked(cx), shown(cx).as_str()), (None, "shop"));
    test.select_workspace(0, cx);
    assert_eq!(test.tabs(cx), ["README.md*"]);

    // The shown one is loaded anew with its files.
    test.select_workspace(0, cx);
    assert_eq!(test.asked(cx), None);
    assert_eq!(test.tabs(cx), ["README.md*"]);
    assert_eq!(test.read(cx, |state| state.tab), Some(0));

    // Out of sight the removal of a workspace asks about its own, and about no other.
    test.stop_threads(cx);
    let remove = |index: usize, cx: &mut TestAppContext| {
        let id = test.workspaces(cx)[index].id.clone();
        test.act(cx, |state, cx| state.remove_workspace(id, cx));
    };
    remove(6, cx);
    assert_eq!((test.asked(cx), test.workspaces(cx).len()), (None, 6));
    test.select_workspace(1, cx);
    test.open_unsaved(TASKS, cx);
    remove(0, cx);
    let of_other = Some(vec!["README.md in aigent".to_string()]);
    assert_eq!(test.asked(cx), of_other);
    // Meanwhile no other workspace comes in the way of the question.
    test.select_workspace(4, cx);
    assert_eq!((test.asked(cx), shown(cx).as_str()), (of_other, "builders"));
    test.answer(Answer::Cancel, cx);
    assert_eq!((test.workspaces(cx).len(), test.open_files(cx)), (6, 2));
    remove(0, cx);
    test.answer(Answer::Discard, cx);
    assert_eq!((test.workspaces(cx).len(), test.open_files(cx)), (5, 1));
    assert_eq!(shown(cx), "builders");
    assert_eq!(test.tabs(cx), ["Taskfile.yml*"]);
    let on_disk = test.world.file_on_disk(&of_aigent, README).unwrap();
    assert!(!on_disk.starts_with('x'));
    assert_eq!(parked(&test, cx), 0);

    // After the one in sight is removed, another one is there as it was left.
    test.select_workspace(3, cx);
    remove(3, cx);
    assert_eq!(shown(cx), "builders");
    assert_eq!(test.tabs(cx), ["Taskfile.yml*"]);
    test.capture.expect_errors(&[]);
}

/// How many workspaces are kept out of sight, as the journal says it.
fn parked(test: &Test, cx: &TestAppContext) -> usize {
    test.read(cx, |state| {
        state.snapshot()["parked"]
            .as_u64()
            .unwrap()
            .try_into()
            .unwrap()
    })
}

/// All that the user sees of what is open, but for what the parts load again.
fn desk(test: &Test, cx: &TestAppContext) -> Value {
    test.read(cx, |state| {
        let mut seen = state.snapshot();
        seen["places"] = format!("{:?} {:?}", state.back, state.forward).into();
        seen["recent"] = format!("{:?}", state.recent_tabs).into();
        seen.as_object_mut().unwrap().remove("parked");
        seen
    })
}

#[gpui_kit::test]
fn a_workspace_is_as_it_was_left(cx: &mut TestAppContext) {
    let test = start("state-there-and-back", cx);
    let calls = |operation: &str| test.calls(operation);
    let worktree = test.open_worktree(cx);
    let thread = test.thread_in(&worktree.cwd, cx);
    test.open_unsaved(README, cx);
    test.open_project("Remove ACP", cx);
    test.act(cx, WindowState::open_problems);
    test.act(cx, WindowState::go_back);
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    test.act(cx, |state, cx| {
        state.open_diff("docs/agent-panel.md".into(), cx);
    });
    test.act(cx, |state, cx| state.open_file(TASKS.into(), cx));
    test.act(cx, |state, cx| state.select_tab(1, cx));
    test.act(cx, |state, cx| state.open_panel(Panel::Changes, cx));
    let before = desk(&test, cx);
    assert_eq!(before["main"], test.workspaces(cx)[0].cwd.to_str().unwrap());
    assert_eq!(before["history"], json!([1, 1]));
    assert_eq!(before["thread"], thread.as_str());
    assert_eq!(before["tab"], 1);

    test.select_workspace(5, cx);
    test.read_with(cx, |state, cx| {
        assert!(state.tabs.is_empty() && state.back.is_empty());
        assert_eq!(state.shown_thread(), None);
        assert!(state.conversation(cx).is_none());
    });
    test.act(cx, |state, cx| state.open_panel(Panel::Search, cx));
    let of_other = desk(&test, cx);
    let (starts, diffs) = (calls("start_thread"), test.world.patches());

    // Claude has said more meanwhile.
    test.world
        .give_items(&thread, long_conversation(3), ThreadStatus::Idle)
        .unwrap();
    cx.run_until_parked();
    let workspace = test.workspaces(cx)[1].clone();
    test.state.update(cx, |state, cx| {
        state.select_workspace(workspace, cx);
        // The thread is there at once.
        let detail = state.conversation(cx).expect("the panel does not blink");
        assert_eq!(detail.thread.id, thread);
        assert_eq!(state.cwd(), Some(worktree.cwd.clone()));
    });
    cx.run_until_parked();
    assert_eq!(desk(&test, cx), before);
    assert_eq!(test.tabs(cx), ["README.md*", "docs/agent-panel.md", TASKS]);
    assert!(
        test.document(README, cx)
            .read_with(cx, |it, _| it.state().is_unsaved)
    );
    test.read_with(cx, |state, cx| {
        assert!(state.active_diff(cx).unwrap().ready().is_some());
        let changes = state.changes().unwrap().read(cx);
        assert_eq!(changes.cwd(), Some(worktree.cwd.as_path()));
        let detail = state.conversation(cx).unwrap();
        assert_eq!((&detail.thread.id, detail.items.len()), (&thread, 3));
    });
    // No Claude starts by a look, and git compares only the diff that is in sight.
    assert_eq!(calls("start_thread"), starts);
    assert_eq!(test.world.patches(), diffs + 1);

    // A closed panel stays closed, with the thread selected.
    test.act(cx, WindowState::close_thread_panel);
    test.select_workspace(5, cx);
    assert_eq!(desk(&test, cx), of_other);
    test.select_workspace(1, cx);
    test.read(cx, |state| {
        assert_eq!((state.is_thread_open, state.shown_thread()), (false, None));
        assert_eq!(state.selected_thread.as_ref(), Some(&thread));
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_end_asks_about_the_files_of_all_workspaces(cx: &mut TestAppContext) {
    let test = start("state-close-all", cx);
    test.stop_threads(cx);
    let closing = test.count_closing(cx);
    let notices = test.notices(cx);
    let of_aigent = test.cwd(cx);
    test.open_unsaved(README, cx);
    test.select_workspace(4, cx);
    test.open_unsaved(TASKS, cx);
    let close = |cx: &mut TestAppContext| {
        assert!(!test.state.update(cx, WindowState::close_window));
        cx.run_until_parked();
    };
    close(cx);
    // By the name that it has now.
    test.answer(Answer::Cancel, cx);
    let id = test.workspaces(cx)[0].id.clone();
    test.act(cx, |state, cx| {
        state.rename_workspace(id, "Editor".into(), cx).detach();
    });
    close(cx);
    let both = vec![TASKS.to_string(), "README.md in Editor".to_string()];
    assert_eq!(test.asked(cx), Some(both));
    test.answer(Answer::Cancel, cx);

    // One that is not saved is brought in sight, with its workspace.
    test.act(cx, WindowState::save_file);
    test.world
        .end_next_save(Err(CopyError::Failed(document::Error::NotNow("no".into()))));
    close(cx);
    test.answer(Answer::Save, cx);
    assert_eq!(closing.get(), 0);
    assert_eq!(test.cwd(cx), of_aigent);
    assert_eq!(test.tabs(cx), ["README.md*"]);
    assert_eq!(test.read(cx, |state| state.tab), Some(0));
    let told = "README.md in Editor was not saved".to_string();
    assert!(notices.borrow().contains(&told), "{notices:?}");

    test.select_workspace(4, cx);
    close(cx);
    test.answer(Answer::Save, cx);
    assert_eq!((test.asked(cx), closing.get()), (None, 1));
    let saved = test.world.file_on_disk(&of_aigent, README).unwrap();
    assert!(saved.starts_with('x'));
    assert!(test.state.update(cx, WindowState::close_window));
    test.capture.expect_errors(&["a document was not saved"]);
}

#[gpui_kit::test]
fn files_out_of_sight_are_saved_and_follow_the_disk(cx: &mut TestAppContext) {
    let test = start("state-out-of-sight", cx);
    let main = test.cwd(cx);
    test.open_unsaved(README, cx);
    test.act(cx, |state, cx| state.open_file(TASKS.into(), cx));
    test.select_workspace(4, cx);
    test.world.write_file(&main, TASKS, Some("another"));
    cx.run_until_parked();
    // The journal has no more paths than it has to.
    test.act(cx, |state, cx| state.add_workspace(main.clone(), cx));
    let problem = test.capture.diagnostics.problems().pop().unwrap();
    let files = &problem.record["state"]["files"];
    assert_eq!(files["states"], json!({}));
    assert_eq!(files["unsaved_elsewhere"], 1);
    assert!(test.read_with(cx, WindowState::has_unsaved_files));
    test.act(cx, WindowState::save_all_files);
    let saved = test.world.file_on_disk(&main, README).unwrap();
    assert!(saved.starts_with('x'));
    test.select_workspace(0, cx);
    assert_eq!(test.tabs(cx), [README, TASKS]);
    let now = test.document(TASKS, cx).read_with(cx, |it, _| it.text());
    assert_eq!(now, "another");

    // And by itself after a while, as a file in sight.
    test.world.write_settings("[editor]\nautosave-delay = 1000");
    cx.run_until_parked();
    test.write(README, "y", cx);
    test.select_workspace(4, cx);
    cx.executor().advance_clock(Duration::from_millis(1100));
    cx.run_until_parked();
    let saved = test.world.file_on_disk(&main, README).unwrap();
    assert!(saved.starts_with("xy"), "{saved}");
    test.capture.expect_errors(&[]);
}

/// What Claude has edited in a worktree can be opened in its repository too.
#[gpui_kit::test]
fn one_folder_can_be_in_two_workspaces(cx: &mut TestAppContext) {
    let test = start("state-one-folder", cx);
    test.stop_threads(cx);
    let worktree = test.open_worktree(cx);
    test.world.write_file(&worktree.cwd, README, Some("one"));
    test.select_workspace(0, cx);
    test.open_edited(&worktree.cwd.join(README), cx);
    test.select_workspace(1, cx);
    test.open_unsaved(README, cx);
    assert_eq!((test.tabs(cx).len(), test.open_files(cx)), (1, 1));

    // The other one still shows it, so nothing is lost and nothing is asked.
    test.act(cx, |state, cx| state.close_tab(0, cx));
    assert_eq!((test.asked(cx), test.open_files(cx)), (None, 1));
    assert_eq!(test.tabs(cx), [""; 0]);
    test.act(cx, |state, cx| state.open_file(README.into(), cx));
    assert_eq!(test.tabs(cx), ["README.md*"]);
    // At the end it is asked about once.
    assert!(!test.state.update(cx, WindowState::close_window));
    assert_eq!(test.asked(cx), Some(vec![README.to_string()]));
    test.answer(Answer::Cancel, cx);

    let id = test.read(cx, |state| state.workspace.clone().unwrap().id);
    test.act(cx, |state, cx| state.remove_workspace(id, cx));
    assert_eq!((test.asked(cx), test.open_files(cx)), (None, 1));
    // From a worktree the window goes to its repository.
    assert_eq!(test.tabs(cx), ["README.md*"]);
    test.act(cx, |state, cx| state.close_tab(0, cx));
    assert_eq!(test.asked(cx), Some(vec![README.to_string()]));
    test.answer(Answer::Discard, cx);
    assert_eq!(test.open_files(cx), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_deleted_worktree_leaves_the_workspaces_out_of_sight_too(
    cx: &mut TestAppContext,
) {
    let test = start("state-worktree-elsewhere", cx);
    test.stop_threads(cx);
    let worktree = test.worktree(cx);
    test.world.write_file(&worktree.cwd, README, Some("one"));
    test.open_edited(&worktree.cwd.join(README), cx);
    test.write(README, "x", cx);
    test.act(cx, WindowState::new_workflow);
    test.open_worktree(cx);
    test.delete_worktree(cx);
    let name = test.workspaces(cx)[0].name.clone();
    assert_eq!(test.asked(cx), Some(vec![format!("{README} in {name}")]));
    test.answer(Answer::Discard, cx);
    assert_eq!(test.open_files(cx), 0);
    // The repository is in sight now. A workflow is in no folder.
    test.read(cx, |state| {
        let kinds: Vec<_> = state.tabs.iter().map(|it| it.kind).collect();
        assert!(matches!(kinds[..], [TabKind::Workflow(_)]), "{kinds:?}");
        assert_eq!(state.tab, Some(0));
    });
}

#[gpui_kit::test]
fn a_removed_repository_asks_about_its_worktrees_and_takes_them(
    cx: &mut TestAppContext,
) {
    let test = start("state-remove-repository", cx);
    let worktree = test.open_worktree(cx);
    let waiting = test.thread_in(&worktree.cwd, cx);
    test.open_unsaved(README, cx);
    test.select_workspace(2, cx);
    let id = test.workspaces(cx)[0].id.clone();
    let remove = |cx: &mut TestAppContext| {
        test.act(cx, |state, cx| state.remove_workspace(id.clone(), cx));
    };
    remove(cx);
    let asked = test.read(cx, |state| state.question.clone()).unwrap();
    assert_eq!(asked.files, ["README.md in remove-acp"]);
    assert!(asked.threads.iter().any(|it| it.id == waiting));
    test.answer(Answer::Cancel, cx);
    let all = "aigent remove-acp builders* phpilot zed-fork gpui chat-scroll";
    assert_eq!(workspaces(&test, cx), all);
    remove(cx);
    test.answer(Answer::Discard, cx);
    let left = "builders* phpilot zed-fork gpui chat-scroll";
    assert_eq!(workspaces(&test, cx), left);
    assert_eq!((test.open_files(cx), parked(&test, cx)), (0, 0));

    // A worktree alone asks for nothing about its Claude, which goes on at the repository.
    test.stop_threads(cx);
    let worktree = test.workspaces(cx)[4].clone();
    let inside = test.look(cx, |state, cx| {
        let elsewhere = state.threads().unwrap().read(cx).elsewhere();
        let own = elsewhere.iter().find(|(it, _)| it.id == worktree.id);
        own.unwrap().1[0].id.clone()
    });
    let working = ThreadStatus::Working;
    test.world
        .give_items(&inside, long_conversation(3), working)
        .unwrap();
    cx.run_until_parked();
    test.act(cx, |state, cx| state.remove_workspace(worktree.id, cx));
    assert_eq!(test.asked(cx), None);
    assert_eq!(workspaces(&test, cx), "builders* phpilot zed-fork gpui");
    test.select_workspace(3, cx);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.find_thread(&inside, cx).unwrap().status, working);
    });
}

#[gpui_kit::test]
fn what_comes_late_finds_its_workspace(cx: &mut TestAppContext) {
    let test = start("state-late", cx);
    test.act(cx, |state, cx| state.open_file(README.into(), cx));
    let (main, other) = (test.cwd(cx), test.workspaces(cx)[4].cwd.clone());
    let documents = test.read(cx, |state| state.documents().unwrap().clone());
    let tell = |event: document::Event, cx: &mut TestAppContext| {
        documents.update(cx, |_, cx| cx.emit(event));
        cx.run_until_parked();
    };
    let file = |cwd: &PathBuf, path: &str| FileId {
        cwd: cwd.clone(),
        path: path.into(),
    };
    let tasks = file(&main, TASKS);
    test.select_workspace(4, cx);
    tell(document::Event::OpenedBehind(tasks.clone()), cx);
    tell(
        document::Event::Show {
            from: file(&main, README),
            path: TASKS.into(),
            at: lsp::Utf16Position { line: 0, column: 0 },
        },
        cx,
    );
    tell(
        document::Event::Choose {
            from: file(&main, README),
            found: Vec::new(),
        },
        cx,
    );
    assert_eq!(test.tabs(cx), [""; 0], "{}", other.display());
    assert_eq!(test.read(cx, |state| state.panel), Panel::FileExplorer);
    test.select_workspace(0, cx);
    assert_eq!(test.tabs(cx), [README, TASKS]);
    assert_eq!(test.read(cx, |state| state.tab), Some(0));
    test.select_workspace(4, cx);
    tell(document::Event::GivenUp(tasks), cx);

    // A thread that was to be made when the user left is open once they are back.
    test.select_workspace(0, cx);
    assert_eq!(test.tabs(cx), [README]);
    let next = test.workspaces(cx)[4].clone();
    test.act(cx, |state, cx| {
        state.create_thread(cx);
        state.select_workspace(next, cx);
    });
    assert_eq!(test.read(cx, |state| state.shown_thread().cloned()), None);
    test.select_workspace(0, cx);
    test.read_with(cx, |state, cx| {
        let new = state.thread_tabs(cx).last().unwrap().id.clone();
        assert_eq!(state.shown_thread(), Some(&new));
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_worktree_deleted_elsewhere_has_a_missing_folder_and_its_threads_stay(
    cx: &mut TestAppContext,
) {
    let test = start("state-gone-worktree", cx);
    test.stop_threads(cx);
    let main = test.cwd(cx);
    let worktree = test.open_worktree(cx);
    let thread = test.thread_in(&worktree.cwd, cx);
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    test.select_workspace(0, cx);
    let loss = test.world.loss(&main, &worktree.id).unwrap();
    test.world
        .remove(&main, &worktree.id, &loss, false)
        .unwrap();
    cx.run_until_parked();
    test.select_workspace(1, cx);
    test.read_with(cx, |state, cx| {
        assert!(state.workspace.as_ref().unwrap().missing);
        assert!(!state.offers_documents());
        assert!(!state.offers_worktrees(cx));
    });
    test.act(cx, |state, cx| {
        let id = state.workspace.clone().unwrap().id;
        state.remove_workspace(id, cx);
    });
    // The window is at the repository, and the thread can be read there.
    assert_eq!(test.cwd(cx), main);
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    test.read_with(cx, |state, cx| {
        assert_eq!(state.workspace.as_ref().unwrap().cwd, main);
        assert_eq!(state.conversation(cx).unwrap().thread.id, thread);
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_thread_that_is_gone_is_left_after_a_return(cx: &mut TestAppContext) {
    let test = start("state-gone-thread", cx);
    let thread = test.read_with(cx, |state, cx| state.thread_tabs(cx)[0].id.clone());
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    test.select_workspace(4, cx);
    // Somebody deletes the conversation meanwhile.
    test.world.lose_thread(&thread);
    test.act(cx, WindowState::load_threads_elsewhere);
    test.select_workspace(0, cx);
    test.read(cx, |state| {
        assert_eq!(state.selected_thread, None);
        assert!(!state.is_thread_open);
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn what_is_gone_meanwhile_is_not_looked_for(cx: &mut TestAppContext) {
    let test = start("state-gone-meanwhile", cx);
    test.stop_threads(cx);
    let [aigent, gpui] = [0, 4].map(|index| test.workspaces(cx)[index].clone());
    test.act(cx, |state, cx| state.open_file(README.into(), cx));
    test.select_workspace(4, cx);

    // The folder goes and comes back, and what has changed in it meanwhile nobody has told.
    test.world.lose_folder(&aigent.id, true).unwrap();
    cx.run_until_parked();
    test.select_workspace(0, cx);
    assert!(!test.read(cx, WindowState::offers_documents));
    assert_eq!(test.tabs(cx), [README]);
    test.select_workspace(4, cx);
    test.world.lose_folder(&aigent.id, false).unwrap();
    cx.run_until_parked();
    test.select_workspace(0, cx);
    assert!(test.read(cx, WindowState::offers_documents));

    // Another program takes the workspace out of the list: a clean one is forgotten, and one with a text that is
    // nowhere else is not.
    let remove = |workspace: &Workspace, cx: &mut TestAppContext| {
        workspace::Store::remove(test.world.as_ref(), &workspace.id).unwrap();
        cx.run_until_parked();
    };
    test.write(README, "x", cx);
    test.select_workspace(4, cx);
    test.act(cx, |state, cx| state.open_file(README.into(), cx));
    test.select_workspace(1, cx);
    assert_eq!((test.open_files(cx), parked(&test, cx)), (2, 2));
    remove(&gpui, cx);
    assert_eq!((test.open_files(cx), parked(&test, cx)), (1, 1));
    remove(&aigent, cx);
    assert_eq!((test.open_files(cx), parked(&test, cx)), (1, 1));
    assert!(!test.state.update(cx, WindowState::close_window));
    let asked = vec!["README.md in aigent".to_string()];
    assert_eq!(test.asked(cx), Some(asked));
}

/// The servers of the others can end, and a file that comes in sight again asks for them.
#[gpui_kit::test]
fn only_the_folders_in_sight_are_served(cx: &mut TestAppContext) {
    let test = start("state-served", cx);
    let main = test.cwd(cx);
    let worktree = test.worktree(cx);
    test.open_unsaved("crates/mermaid/src/theme.rs", cx);
    test.open_edited(&worktree.cwd.join(README), cx);
    test.act(cx, WindowState::select_page_tab);
    let of_aigent = [main, worktree.cwd];
    assert_eq!(test.world.watched_folders(), of_aigent);

    test.select_workspace(4, cx);
    let other = test.cwd(cx);
    assert_eq!(test.world.watched_folders(), [other]);
    let asked = test.world.greetings();
    test.act(cx, |state, cx| state.open_panel(Panel::Changes, cx));
    assert_eq!(test.world.greetings(), asked);
    test.select_workspace(0, cx);
    assert_eq!(test.world.watched_folders(), of_aigent);
    assert_eq!(test.world.greetings(), asked + 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_run_and_a_draft_are_there_after_a_return(cx: &mut TestAppContext) {
    let test = start("state-run-parked", cx);
    test.select_workspace(1, cx);
    let release = WorkflowId::new("release");
    test.act(cx, |state, cx| {
        state.open_workflow(release.clone(), cx);
        state
            .start_run(release.clone(), None, 100.0, cx)
            .unwrap()
            .detach();
    });
    let run = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.open_run_id(cx).cloned())
    };
    let started = run(cx);
    assert!(started.is_some());
    test.act(cx, WindowState::new_workflow);
    let number = test.read_with(cx, |state, cx| state.active_draft(cx).unwrap().0);
    let workflows = test.read(cx, |state| state.workflows().unwrap().clone());
    workflows.update(cx, |it, cx| {
        let name = workflow::Change::Set("name", Some("Mine".into()));
        it.write(number, name, cx);
    });
    test.select_workspace(0, cx);
    assert_eq!(run(cx), None);
    test.select_workspace(1, cx);
    assert_eq!(run(cx), started);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.view, View::Workflow(release.clone()));
        assert!(state.shown_run(cx).is_some());
        assert_eq!(state.active_draft(cx).unwrap().1.name(), "Mine");
    });
    // Its page goes with it, also out of sight.
    workflows.update(cx, |it, cx| it.remove(release.clone(), cx));
    test.select_workspace(0, cx);
    test.stop_threads(cx);
    assert!(!test.state.update(cx, WindowState::close_window));
    assert_eq!(test.asked(cx), Some(vec!["Mine in builders".to_string()]));
    test.answer(Answer::Cancel, cx);
    test.select_workspace(1, cx);
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Overview);
    assert_eq!(run(cx), None);
}

/// One that the user has not seen must not pass for a read one.
#[gpui_kit::test]
fn a_thread_of_another_workspace_opens_in_place_of_the_last_one(
    cx: &mut TestAppContext,
) {
    let test = start("state-thread-elsewhere", cx);
    let [last, wanted] = test.read_with(cx, |state, cx| {
        let tabs = state.thread_tabs(cx);
        [tabs[0].id.clone(), tabs[1].id.clone()]
    });
    test.act(cx, |state, cx| state.open_thread(last.clone(), cx));
    test.act(cx, |state, cx| {
        let send = |it: &mut Threads, cx: &mut Context<Threads>| {
            it.send(
                last.clone(),
                "Fix the total".into(),
                SendMode::AfterTurn,
                cx,
            )
        };
        talk(state, cx, send).detach();
    });
    test.select_workspace(4, cx);
    test.world.skip(Duration::from_secs(60));
    cx.run_until_parked();
    let aigent = test.workspaces(cx)[0].clone();
    test.act(cx, |state, cx| {
        state.open_thread_in(aigent, wanted.clone(), cx);
    });
    test.read_with(cx, |state, cx| {
        assert_eq!(state.shown_thread(), Some(&wanted));
        assert_eq!(state.conversation(cx).unwrap().thread.id, wanted);
        assert!(state.find_thread(&last, cx).unwrap().unread);
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_files_of_a_deleted_worktree_are_asked_about(cx: &mut TestAppContext) {
    let test = start("state-close-worktree", cx);
    // The same path in another folder is another file.
    test.open_unsaved(README, cx);
    let worktree = test.open_worktree(cx);
    test.open_unsaved(README, cx);
    test.world.write_file(&worktree.cwd, "a.txt", Some("new"));
    cx.run_until_parked();
    let inside = test.thread_in(&worktree.cwd, cx);
    test.delete_worktree(cx);
    // Claude waits there for the user, and files are changed.
    assert_eq!(test.asked(cx), Some(vec![README.to_string()]));
    test.read(cx, |state| {
        let question = state.question.as_ref().unwrap();
        let (asked, loss) = question.worktree.as_ref().unwrap();
        assert_eq!((asked, loss.files.is_empty()), (&worktree, false));
        assert_eq!(question.threads.len(), 1);
    });
    test.answer(Answer::Cancel, cx);
    assert_eq!(test.tabs(cx), ["README.md*"]);
    assert_eq!(test.cwd(cx), worktree.cwd);

    test.delete_worktree(cx);
    test.answer(Answer::Discard, cx);
    // Its tab is gone and the repository is in sight, with its own file.
    let all = "aigent* builders phpilot zed-fork gpui chat-scroll";
    assert_eq!(workspaces(&test, cx), all);
    assert_eq!(test.tabs(cx), ["README.md*"]);
    test.read_with(cx, |state, cx| {
        assert!(state.find_worktree(&worktree.id, cx).is_none());
        // Its thread is here to be read.
        assert!(state.find_thread(&inside, cx).is_some());
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_clean_worktree_is_asked_about_too_and_a_locked_one_stays(
    cx: &mut TestAppContext,
) {
    let test = start("state-remove-worktree", cx);
    test.act(cx, |state, cx| {
        state.add_worktree("clean".into(), None, None, cx).detach();
    });
    test.delete_worktree(cx);
    assert!(test.read(cx, |state| state.question.is_some()));
    test.answer(Answer::Cancel, cx);

    let cwd = test.cwd(cx);
    test.world.lock_worktree(&cwd, "an agent works there");
    cx.run_until_parked();
    test.delete_worktree(cx);
    assert!(test.read(cx, |state| state.question.is_none()));
    assert_eq!(test.cwd(cx), cwd);
    // A repository is never deleted.
    test.select_workspace(0, cx);
    test.delete_worktree(cx);
    assert!(test.read(cx, |state| state.question.is_none()));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_added_folder_that_is_a_worktree_comes_with_its_repository(
    cx: &mut TestAppContext,
) {
    let test = start("state-add-worktree", cx);
    test.stop_threads(cx);
    let (main, worktree) = (test.cwd(cx), test.worktree(cx));
    let id = test.workspaces(cx)[0].id.clone();
    test.act(cx, |state, cx| state.remove_workspace(id, cx));
    let left = "builders* phpilot zed-fork gpui chat-scroll";
    assert_eq!(workspaces(&test, cx), left);
    test.act(cx, |state, cx| {
        state.add_workspace(worktree.cwd.clone(), cx);
    });
    let all = "builders phpilot zed-fork gpui chat-scroll aigent remove-acp*";
    assert_eq!(workspaces(&test, cx), all);
    let repository = test.workspaces(cx)[5].clone();
    assert_eq!((&repository.cwd, repository.is_worktree()), (&main, false));
    assert_eq!(test.workspaces(cx)[6].owner(), &repository.id);
}

#[gpui_kit::test]
fn all_unsaved_files_are_saved_and_a_refusal_is_told(cx: &mut TestAppContext) {
    let test = start("state-save-all", cx);
    let notices = Rc::new(RefCell::new(Vec::new()));
    let seen = notices.clone();
    cx.update(|cx| {
        cx.subscribe(&test.state, move |_, notice: &Notice, _| {
            seen.borrow_mut().push((notice.level, notice.title.clone()));
        })
        .detach();
    });
    test.open_unsaved(README, cx);
    test.open_unsaved(TASKS, cx);
    let clean = "CLAUDE.md";
    test.act(cx, |state, cx| state.open_file(clean.into(), cx));
    let cwd = test.cwd(cx);
    test.world.write_file(&cwd, TASKS, Some("theirs"));
    // One that was removed is not brought back, nobody has asked for that.
    test.world.write_file(&cwd, clean, None);
    cx.run_until_parked();
    test.act(cx, window::WindowState::save_all_files);
    assert_eq!(test.tabs(cx), ["README.md", "Taskfile.yml*", clean]);
    assert_eq!(test.on_disk(TASKS, cx), "theirs");
    assert_eq!(test.world.file_on_disk(&cwd, clean), None);
    let refused = (
        NoticeLevel::Warning,
        "Taskfile.yml was not saved".to_string(),
    );
    assert_eq!(notices.take(), [refused]);

    // The answers work on the file that is seen.
    test.act(cx, |state, cx| state.select_tab(1, cx));
    test.act(cx, window::WindowState::overwrite_file);
    assert!(test.on_disk(TASKS, cx).starts_with('x'));
    test.write(TASKS, "y", cx);
    test.world.write_file(&cwd, TASKS, Some("theirs again"));
    cx.run_until_parked();
    test.act(cx, window::WindowState::load_file_from_disk);
    let document = test.document(TASKS, cx);
    let content = cx.read(|cx| document.read(cx).text());
    assert_eq!(content, "theirs again");
    assert_eq!(notices.take(), []);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn thread_that_finished_unseen_is_marked_until_it_is_opened(
    cx: &mut TestAppContext,
) {
    let test = start("state-unseen", cx);
    test.act(cx, window::WindowState::create_thread);
    let thread = test.read(cx, |state| state.selected_thread.clone().unwrap());
    let other = test.read_with(cx, |state, cx| {
        let mut threads = state.all_threads(cx).iter();
        let idle =
            threads.find(|it| it.status == ThreadStatus::Idle && it.id != thread);
        idle.unwrap().id.clone()
    });
    let is_unseen = |id: &ThreadId, cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.find_thread(id, cx).unwrap().unread)
    };

    let sent = thread.clone();
    test.act(cx, move |state, cx| {
        talk(state, cx, |it, cx| {
            it.send(sent, "Fix the total".into(), SendMode::AfterTurn, cx)
        })
        .detach();
    });
    // The user leaves for another thread and the first one finishes meanwhile.
    test.act(cx, |state, cx| state.open_thread(other.clone(), cx));
    test.world.skip(Duration::from_secs(60));
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    test.read_with(cx, |state, cx| {
        assert_eq!(
            state.find_thread(&thread, cx).unwrap().status,
            ThreadStatus::Idle
        );
    });
    assert!(is_unseen(&thread, cx) && !is_unseen(&other, cx));

    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    assert!(!is_unseen(&thread, cx));

    // With the panel closed no thread is in sight, so even the selected one gets the mark.
    let sent = thread.clone();
    test.act(cx, move |state, cx| {
        talk(state, cx, |it, cx| {
            it.send(sent, "And the invoices".into(), SendMode::AfterTurn, cx)
        })
        .detach();
    });
    test.act(cx, window::WindowState::close_thread_panel);
    test.world.skip(Duration::from_secs(60));
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert!(is_unseen(&thread, cx));
    test.act(cx, window::WindowState::toggle_thread_panel);
    assert!(!is_unseen(&thread, cx));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn thread_tabs_keep_the_order_of_creation(cx: &mut TestAppContext) {
    let test = start("state-thread-tabs", cx);
    let tabs = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            let tabs = state.thread_tabs(cx).into_iter();
            tabs.map(|it| it.id.clone()).collect::<Vec<_>>()
        })
    };
    let before = tabs(cx);
    test.read_with(cx, |state, cx| {
        let active = state.all_threads(cx).iter().filter(|it| !it.archived);
        assert_eq!(before.len(), active.count());
        // The list starts with the last used, the tabs with the oldest.
        assert_eq!(state.all_threads(cx)[0].id, *before.last().unwrap());
    });

    // A message in the oldest thread moves it up in the list, but not its tab.
    let oldest = before[0].clone();
    test.act(cx, |state, cx| {
        talk(state, cx, |it, cx| {
            it.send(
                oldest.clone(),
                "Fix the total".into(),
                SendMode::AfterTurn,
                cx,
            )
        })
        .detach();
    });
    test.act(cx, |state, cx| talk(state, cx, Threads::read_list));
    assert_eq!(
        test.read_with(cx, |state, cx| state.all_threads(cx)[0].id.clone()),
        oldest
    );
    assert_eq!(tabs(cx), before);

    // The tab of a new thread is the last.
    test.act(cx, window::WindowState::create_thread);
    test.read_with(cx, |state, cx| {
        let new = *state.thread_tabs(cx).last().unwrap();
        assert_eq!(state.shown_thread(), Some(&new.id));
        assert_eq!(Some(&new.cwd), state.workspace.as_ref().map(|it| &it.cwd));
        assert_eq!(state.thread_tabs(cx).len(), before.len() + 1);
    });
    assert_eq!(tabs(cx)[..before.len()], before);

    // An archived thread has no tab.
    let archived = before[1].clone();
    test.act(cx, |state, cx| {
        talk(state, cx, |it, cx| it.put_away(archived.clone(), true, cx));
    });
    assert!(!tabs(cx).contains(&archived));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn files_are_found_by_the_letters_of_their_path(cx: &mut TestAppContext) {
    let test = start("state-find-files", cx);
    let best = |cx: &TestAppContext| {
        test.names(cx, |it| it.found().items().first().cloned())
    };
    assert_eq!(best(cx), None);
    test.find_files("mermaid theme", cx);
    assert_eq!(best(cx).as_deref(), Some("crates/mermaid/src/theme.rs"));
    test.find_files("mrmtheme", cx);
    assert_eq!(best(cx).as_deref(), Some("crates/mermaid/src/theme.rs"));
    // Without a query nothing is searched for.
    test.find_files("", cx);
    assert_eq!(best(cx), None);
    test.act(cx, window::WindowState::leave_search);
    assert!(test.names(cx, |it| it.query().is_none()));
    test.capture.expect_errors(&[]);
}

/// How far the search is. An error of a part has no equality.
fn state_name(contents: &Contents) -> String {
    format!("{:?}", contents.state())
}

fn query(text: &str) -> Query {
    Query {
        text: text.into(),
        ..Query::default()
    }
}

#[gpui_kit::test]
fn what_an_older_search_finds_is_dropped(cx: &mut TestAppContext) {
    let test = start("state-search-older", cx);
    let found = |cx: &TestAppContext| {
        test.contents(cx, |it| {
            let files = it.files().iter();
            let paths: Vec<_> = files.map(|it| it.path.clone()).collect();
            (paths, state_name(it))
        })
    };
    let done = "Done { has_more: false }";
    test.search(query("ThemeSelection"), cx);
    let first = found(cx);
    assert_eq!(first.1, done);
    assert_ne!(first.0, [] as [std::string::String; 0]);

    let tell = |search: Id, path: &str, end| {
        test.world.send_found(&Found {
            search,
            files: vec![FileMatches {
                path: path.into(),
                lines: Vec::new(),
            }],
            end,
        });
    };
    // No search with this number runs, neither now nor while the next one does.
    let older = Id::next();
    tell(older, "late", Some(End::All));
    cx.run_until_parked();
    assert_eq!(found(cx), first);
    let contents = test.look(cx, |it, _| it.search().unwrap().contents.clone());
    contents.update(cx, |it, cx| {
        it.search(query("nothing like this is there"), cx);
        // Until the new ones come the old ones are in sight, and known to be old.
        assert_eq!(state_name(it), "Running");
        assert!(it.is_old() && !it.files().is_empty());
    });
    tell(older, "late", None);
    cx.run_until_parked();
    assert_eq!(found(cx), (Vec::new(), done.to_string()));

    let wrong = Query {
        is_regex: true,
        ..query("secret(")
    };
    test.search(wrong, cx);
    let reason = r#"BadPattern("unclosed group")"#.to_string();
    assert_eq!(found(cx), (Vec::new(), reason));
    let log = fs::read_to_string(test.capture.diagnostics.run_file()).unwrap();
    assert!(!log.contains("secret") && !log.contains("nothing like this"));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_search_runs_only_while_somebody_sees_it(cx: &mut TestAppContext) {
    let test = start("state-search-seen", cx);
    let state_of = |cx: &TestAppContext| test.contents(cx, state_name);
    let done = "Done { has_more: false }";
    test.act(cx, |state, cx| {
        state.open_panel(Panel::Search, cx);
        let contents = state.search().unwrap().contents.clone();
        contents.update(cx, |it, cx| it.search(query("ThemeSelection"), cx));
        state.open_panel(Panel::FileExplorer, cx);
    });
    assert_eq!(state_of(cx), "Stopped");
    test.act(cx, |state, cx| state.open_panel(Panel::Search, cx));
    assert_eq!(state_of(cx), done);
    // One at its end stays as it is.
    test.act(cx, window::WindowState::toggle_sidebar);
    assert_eq!(state_of(cx), done);
    // The palette leaves it, and the panel is not in sight.
    test.act(cx, |state, cx| {
        let contents = state.search().unwrap().contents.clone();
        contents.update(cx, |it, cx| it.search_plain("theme".into(), cx));
        state.leave_search(cx);
    });
    assert_eq!(state_of(cx), "Stopped");
    test.search_plain("theme", cx);
    assert_eq!(state_of(cx), done);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_event_loads_only_what_is_in_use(cx: &mut TestAppContext) {
    let test = start("state-events", cx);
    let main = test.read(cx, |state| state.cwd()).unwrap();
    // How many times the world was asked, by the log of the run.
    let calls = |operation: &str| {
        let log = fs::read_to_string(test.capture.diagnostics.run_file());
        let done = format!("{operation} is done");
        log.unwrap()
            .lines()
            .filter(|line| line.contains(&done))
            .count()
    };
    let send = |cx: &mut TestAppContext, cwd: &PathBuf| {
        test.world.send_files(cwd);
        cx.run_until_parked();
    };
    let version = |cx: &TestAppContext| {
        test.look(cx, |it, cx| it.explorer().unwrap().read(cx).version())
    };
    let git = calls("git_status");

    // The tools work over the main folder, another one is loaded when they are switched to it.
    let other =
        test.read_with(cx, |state, cx| state.worktrees(cx).items()[0].cwd.clone());
    test.world.send_git(&Changed::Status(other.clone()));
    cx.run_until_parked();
    send(cx, &other);
    assert_eq!((calls("git_status"), version(cx)), (git, 0));

    test.world.send_git(&Changed::Status(main.clone()));
    cx.run_until_parked();
    assert_eq!((calls("git_status"), version(cx)), (git + 1, 0));
    // Nothing is searched for, so nothing is searched again.
    send(cx, &main);
    assert_eq!((calls("file_paths"), version(cx)), (0, 1));
    // The list of files is read once for all letters, and again after a change.
    test.find_files("t", cx);
    test.find_files("th", cx);
    assert_eq!(calls("file_paths"), 1);
    send(cx, &main);
    assert_eq!((calls("file_paths"), version(cx)), (2, 2));
    // Without the palette only once it is opened.
    test.act(cx, window::WindowState::leave_search);
    send(cx, &main);
    assert_eq!((calls("file_paths"), version(cx)), (2, 3));
    test.find_files("", cx);
    assert_eq!(calls("file_paths"), 3);

    // Nobody listens once the window is closed, and that is no error.
    let Test {
        capture,
        world,
        state,
    } = test;
    drop(state);
    cx.run_until_parked();
    world.send_files(&main);
    world.send_git(&Changed::Status(main));
    cx.run_until_parked();
    capture.expect_errors(&[]);
}

/// The names of the workspaces, the selected one with a star.
fn workspaces(test: &Test, cx: &TestAppContext) -> String {
    let list = test.workspaces(cx);
    test.read(cx, |state| {
        let selected = state.workspace.as_ref().map(|it| &it.id);
        let names = list.iter().map(|it| {
            let star = if Some(&it.id) == selected { "*" } else { "" };
            format!("{}{star}", it.name)
        });
        names.collect::<Vec<_>>().join(" ")
    })
}

#[gpui_kit::test]
fn workspaces_are_added_renamed_moved_and_removed(cx: &mut TestAppContext) {
    let test = start("state-workspaces", cx);
    assert_eq!(
        workspaces(&test, cx),
        "aigent* builders phpilot zed-fork gpui chat-scroll"
    );
    // The dialog of the system is closed without a folder, and then with one.
    for (chosen, count) in [(None, 6), (Some("/code/shop"), 7)] {
        test.act(cx, window::WindowState::choose_workspace);
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.directories && !options.files && !options.multiple);
            Some(vec![chosen?.into()])
        });
        cx.run_until_parked();
        let now = test.workspaces(cx).len();
        assert_eq!(now, count);
    }
    assert!(workspaces(&test, cx).ends_with("gpui chat-scroll shop*"));

    // What is open stays when the workspace only gets another name or place.
    test.act(cx, window::WindowState::open_problems);
    let shop = test.read(cx, |state| state.workspace.clone().unwrap().id);
    test.act(cx, |state, cx| {
        state
            .rename_workspace(shop.clone(), "Shop".into(), cx)
            .detach();
    });
    test.act(cx, |state, cx| state.move_workspace(shop.clone(), true, cx));
    // It has gone over the repository with its worktree, and one step down makes it the last. There it stays.
    assert!(workspaces(&test, cx).ends_with("zed-fork Shop* gpui chat-scroll"));
    for _ in 0..2 {
        test.act(cx, |state, cx| {
            state.move_workspace(shop.clone(), false, cx);
        });
    }
    assert!(workspaces(&test, cx).ends_with("zed-fork gpui chat-scroll Shop*"));
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Problems);

    // A folder is a workspace only once, and a name is not empty. Both are only warnings.
    test.act(cx, |state, cx| state.add_workspace("/code/shop".into(), cx));
    test.act(cx, |state, cx| {
        state
            .rename_workspace(shop.clone(), "  ".into(), cx)
            .detach();
    });
    let problems = test.capture.diagnostics.problems();
    let problems: Vec<_> = problems.iter().map(|it| it.summary()).collect();
    assert!(problems[0].contains("is a workspace already"));
    assert!(problems[1].contains("A workspace needs a name"));

    // After the selected one the first is selected, and after the last one none.
    test.act(cx, |state, cx| state.remove_workspace(shop, cx));
    assert_eq!(
        workspaces(&test, cx),
        "aigent* builders phpilot zed-fork gpui chat-scroll"
    );
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    test.stop_threads(cx);
    for _ in 0..5 {
        let id = test.read(cx, |state| state.workspace.clone().unwrap().id);
        test.act(cx, |state, cx| state.remove_workspace(id, cx));
    }
    test.read(cx, |state| {
        assert!(state.workspace.is_none() && state.tabs.is_empty());
        assert!(!state.offers_documents());
    });
    // The mock world has a workspace whose threads fail on the first load.
    test.capture
        .expect_errors(&["The threads cannot be loaded"]);
}

#[gpui_kit::test]
fn a_workspace_where_claude_works_is_removed_only_after_an_answer(
    cx: &mut TestAppContext,
) {
    let test = start("state-remove-busy", cx);
    let id = test.read(cx, |state| state.workspace.clone().unwrap().id);
    let busy = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.busy_threads(Some(&id), cx))
    };
    let names: Vec<_> = busy(cx).into_iter().map(|it| it.title).collect();
    assert_ne!(names.len(), 0);
    let remove = |cx: &mut TestAppContext| {
        let id = id.clone();
        test.act(cx, |state, cx| state.remove_workspace(id, cx));
    };
    remove(cx);
    let mut asked = test.asked_threads(cx);
    asked.sort();
    let mut expected = names.clone();
    expected.sort();
    assert_eq!(asked, expected);
    assert_eq!(test.asked(cx), Some(Vec::new()), "no file is unsaved");
    test.answer(Answer::Cancel, cx);
    assert!(workspaces(&test, cx).starts_with("aigent*"));
    assert_eq!(busy(cx).len(), names.len(), "nothing was stopped by it");

    // The files and the threads are one question, and a save does not ask about the threads again.
    let cwd = test.cwd(cx);
    test.open_unsaved(README, cx);
    remove(cx);
    assert_eq!(test.asked(cx), Some(vec![README.to_string()]));
    assert_eq!(test.asked_threads(cx).len(), names.len());
    test.answer(Answer::Save, cx);
    assert_eq!(test.asked(cx), None);
    assert!(!workspaces(&test, cx).contains("aigent"));
    let saved = test.world.file_on_disk(&cwd, README).unwrap();
    assert!(saved.starts_with('x'));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_end_of_the_window_asks_about_the_threads_of_all_workspaces(
    cx: &mut TestAppContext,
) {
    let test = start("state-close-busy", cx);
    let closing = test.count_closing(cx);
    let close = |cx: &mut TestAppContext| {
        let is_safe = test.state.update(cx, window::WindowState::close_window);
        cx.run_until_parked();
        is_safe
    };
    let all = test.read_with(cx, |state, cx| state.busy_threads(None, cx).len());
    assert!(!close(cx));
    assert_eq!(test.asked_threads(cx).len(), all);
    test.answer(Answer::Cancel, cx);
    assert_eq!((test.asked(cx), closing.get()), (None, 0));
    // What was cancelled is not agreed to.
    assert!(!close(cx));
    assert_eq!(test.asked_threads(cx).len(), all);
    test.answer(Answer::Discard, cx);
    assert_eq!((test.asked(cx), closing.get()), (None, 1));
    assert!(close(cx), "the end of the application asks again");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_command_that_begins_anew_opens_a_new_thread(cx: &mut TestAppContext) {
    let test = start("state-clear", cx);
    test.act(cx, window::WindowState::create_thread);
    let old = test.read(cx, |state| state.shown_thread().cloned().unwrap());
    let send = |thread: &ThreadId, content: &str, cx: &mut TestAppContext| {
        let (thread, content) = (thread.clone(), content.to_string());
        test.act(cx, |state, cx| {
            talk(state, cx, |it, cx| {
                it.send(thread, content, SendMode::AfterTurn, cx)
            })
            .detach();
        });
    };
    send(&old, "Fix it", cx);
    test.act(cx, |state, cx| {
        talk(state, cx, |it, cx| {
            it.keep_draft(old.clone(), "/clear".into(), cx);
        });
    });
    let count = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.all_threads(cx).len())
    };
    let before = count(cx);
    send(&old, "/clear", cx);
    let new = test.read(cx, |state| state.shown_thread().cloned().unwrap());
    assert_ne!(new, old);
    assert_eq!(count(cx), before + 1);
    let detail = Conversations::read(test.world.as_ref(), &old).unwrap();
    let is_command = |it: &std::sync::Arc<transcript::Item>| {
        it.content == transcript::ItemContent::User("/clear".into())
    };
    assert!(!detail.items.iter().any(is_command));
    assert_eq!(detail.draft, "");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn layout_is_saved_after_a_pause_and_comes_back(cx: &mut TestAppContext) {
    let test = start("state-layout", cx);
    let saved = || {
        let kept = test.world.layout().unwrap();
        kept.map(|it| serde_json::to_value(it).unwrap())
    };
    // The start alone has selected a workspace.
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert_eq!(saved().unwrap()["workspace"], "aigent");

    test.select_workspace(3, cx);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    test.act(cx, window::WindowState::toggle_bottom);
    let place = |x: f32| WindowPlace {
        display: Some("a screen".into()),
        x,
        y: 20.0,
        width: 1000.0,
        height: 700.0,
        is_fullscreen: false,
    };
    // The window is dragged: nothing is saved until it stands still.
    for x in 0..5_u8 {
        test.act(cx, |state, cx| state.set_place(place(f32::from(x)), cx));
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert_eq!(saved().unwrap()["workspace"], "aigent");
    }
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(saved().unwrap()["workspace"], "zed-fork");
    assert_eq!(saved().unwrap()["place"]["x"], 4.0);

    // At the end it does not wait for the pause.
    let sizes = PanelSizes {
        bottom_height: Some(300.0),
        thread_width: None,
    };
    test.act(cx, |state, cx| state.set_panel_sizes(sizes, cx));
    assert_eq!(saved().unwrap()["sizes"]["bottom_height"], Value::Null);
    test.act(cx, |state, cx| state.save_layout(cx).detach());
    assert_eq!(saved().unwrap()["sizes"]["bottom_height"], 300.0);

    let Test { capture, world, .. } = test;
    let layout = Layout::load(world.as_ref());
    assert_eq!(layout.place, Some(place(4.0)));
    let test = start_with(capture, world, layout, cx);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.workspace.as_ref().unwrap().name, "zed-fork");
        assert_eq!(state.shown_panel(cx), Some(Panel::FileExplorer));
        assert!(state.is_bottom_open && !state.is_sidebar_collapsed);
        assert_eq!(state.panel_sizes, sizes);
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn each_workspace_has_its_thread_after_a_restart(cx: &mut TestAppContext) {
    let test = start("state-layout-of-each", cx);
    let worktree = test.open_worktree(cx);
    let thread = test.thread_in(&worktree.cwd, cx);
    let of_desk = |test: &Test, cx: &TestAppContext| {
        test.read(cx, |state| state.shown_thread().cloned())
    };
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    test.select_workspace(2, cx);
    let other = test.read_with(cx, |state, cx| state.thread_tabs(cx)[0].id.clone());
    test.act(cx, |state, cx| state.open_thread(other.clone(), cx));
    let of_builders = of_desk(&test, cx);
    test.select_workspace(5, cx);
    test.act(cx, |state, cx| state.save_layout(cx).detach());

    // It is kept also for one where the user was not in the next run.
    let Test { capture, world, .. } = test;
    let layout = Layout::load(world.as_ref());
    let test = start_with(capture, world, layout, cx);
    test.select_workspace(4, cx);
    test.act(cx, |state, cx| state.save_layout(cx).detach());
    let Test { capture, world, .. } = test;
    let layout = Layout::load(world.as_ref());
    let test = start_with(capture, world, layout, cx);
    assert_eq!(of_desk(&test, cx), None);
    test.select_workspace(1, cx);
    assert_eq!(of_desk(&test, cx).as_ref(), Some(&thread));
    assert_eq!(test.cwd(cx), worktree.cwd);
    test.select_workspace(2, cx);
    assert_eq!(of_desk(&test, cx), of_builders);
    assert_eq!(of_builders, Some(other));
    assert_eq!(test.calls("start_thread"), 2, "a restart starts no Claude");

    let id = test.workspaces(cx)[1].id.to_string();
    // One that is removed leaves nothing behind, also when the user was not there in this run.
    let Test { capture, world, .. } = test;
    let layout = Layout::load(world.as_ref());
    let test = start_with(capture, world, layout, cx);
    test.stop_threads(cx);
    let repository = test.workspaces(cx)[0].id.clone();
    test.act(cx, |state, cx| state.remove_workspace(repository, cx));
    test.act(cx, |state, cx| state.save_layout(cx).detach());
    let kept = serde_json::to_value(test.world.layout().unwrap()).unwrap();
    let left = &kept["left"];
    assert!(left[&id].is_null() && !left["builders"].is_null());

    // An older version has saved only those of the last workspace, and the worktree that it worked over. The
    // thread is at the repository until the worktree is opened.
    let folder = tempfile::tempdir().unwrap();
    let database = Database::open(&folder.path().join("test.db")).unwrap();
    let old = json!({
        "workspace": "aigent", "thread": thread.as_str(), "root": worktree.cwd,
        "panel": "FileExplorer",
    });
    database.set_state("layout", &old).unwrap();
    let layout = Layout::load(&LocalStore::new(database));
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    let test = start_with(test.capture, world, layout, cx);
    assert_eq!(of_desk(&test, cx), Some(thread));
    assert_eq!(
        test.read(cx, |state| state.workspace.clone().unwrap().id.to_string()),
        "aigent"
    );
    assert_eq!(test.read(cx, |state| state.panel), Panel::FileExplorer);
    test.capture.expect_errors(&[]);
}

/// The names of the panels that are gone must not throw away what is saved next to them.
#[test]
fn a_layout_with_a_panel_of_an_older_version_is_read_whole() {
    let capture = capture("state-old-panels");
    let folder = tempfile::tempdir().unwrap();
    let database = Database::open(&folder.path().join("test.db")).unwrap();
    let store = LocalStore::new(database.clone());
    for (old, new) in [
        ("Main", "FileExplorer"),
        ("Project", "FileExplorer"),
        ("ProjectPages", "Pages"),
        ("Changes", "Changes"),
    ] {
        let saved = |panel: &str| {
            json!({
                "place": {
                    "display": "a screen", "x": 1.0, "y": 2.0, "width": 1000.0,
                    "height": 700.0, "is_fullscreen": false,
                },
                "workspace": "aigent",
                "left": { "aigent": { "thread": "t", "root": "/code/aigent" } },
                "panel": panel,
                "is_sidebar_collapsed": true,
                "is_bottom_open": true,
                "sizes": { "bottom_height": 300.0, "thread_width": 500.0 },
                "terminals": {},
            })
        };
        database.set_state("layout", &saved(old)).unwrap();
        let read = serde_json::to_value(Layout::load(&store)).unwrap();
        // The worktree that the tools have worked over is a workspace of its own now.
        let mut expected = saved(new);
        expected["left"] = json!({ "aigent": { "thread": "t" } });
        assert_eq!(read, expected, "{old}");
    }
    capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_broken_layout_is_written_down_and_the_default_one_is_used(
    cx: &mut TestAppContext,
) {
    let capture = capture("state-broken-layout");
    let folder = tempfile::tempdir().unwrap();
    let database = Database::open(&folder.path().join("test.db")).unwrap();
    let store = LocalStore::new(database.clone());
    let write = |layout: &Value| database.set_state("layout", layout).unwrap();
    // A field that is not there is no fault, an older version did not know it.
    let known = json!({ "is_sidebar_collapsed": true });
    write(&known);
    let mut expected = serde_json::to_value(Layout::default()).unwrap();
    expected["is_sidebar_collapsed"] = json!(true);
    let layout = Layout::load(&store);
    assert_eq!(serde_json::to_value(layout).unwrap(), expected);
    assert!(capture.diagnostics.problems().is_empty());

    for broken in [json!(7), json!({ "panel": "Nowhere", "workspace": "gpui" })] {
        write(&broken);
        assert_eq!(Layout::load(&store), Layout::default());
    }
    let problem = capture.diagnostics.problems()[0].clone();
    assert_eq!(problem.level(), "WARN");
    assert!(problem.summary().contains("the saved layout"));

    // A workspace that is gone meanwhile gives way to the first one.
    let gone = json!({ "workspace": "gone" });
    write(&gone);
    let layout = Layout::load(&store);
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    let test = start_with(capture, world, layout, cx);
    assert!(workspaces(&test, cx).starts_with("aigent*"));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn changes_of_a_conversation_are_gathered(cx: &mut TestAppContext) {
    let test = start("state-stream", cx);
    let thread = test.read_with(cx, |state, cx| {
        let mut threads = state.all_threads(cx).iter();
        let idle = threads.find(|it| it.status == ThreadStatus::Idle);
        idle.unwrap().id.clone()
    });
    let other = test.read_with(cx, |state, cx| state.all_threads(cx)[0].id.clone());
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    let count = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.conversation(cx).unwrap().items.len())
    };
    let give = |thread: &ThreadId, count: usize| {
        let items = long_conversation(count);
        test.world
            .give_items(thread, items, ThreadStatus::Waiting)
            .unwrap();
    };

    give(&thread, 3);
    cx.run_until_parked();
    let before = count(cx);
    assert_ne!(before, 3, "the change was read at once");
    give(&thread, 4);
    cx.executor().advance_clock(Duration::from_millis(30));
    cx.run_until_parked();
    assert_eq!(count(cx), 4);

    // One that says nothing new, one of another thread and one of a closed panel are no work.
    give(&other, 5);
    test.act(cx, window::WindowState::close_thread_panel);
    give(&thread, 6);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(count(cx), 4);
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    assert_eq!(count(cx), 6);
    test.capture.expect_errors(&[]);
}

/// The same workflow in the tab of the repository and in that of its worktree.
#[gpui_kit::test]
fn a_run_works_in_the_folder_of_its_tab(cx: &mut TestAppContext) {
    let test = start("state-run-here", cx);
    test.stop_threads(cx);
    let context = WorkflowId::new("context");
    // The answer is how many of them run then.
    let begin = |cx: &mut TestAppContext| {
        test.act(cx, |state, cx| {
            state.ask_to_start(context.clone(), cx);
            let started = state.start_run(context.clone(), None, 100.0, cx);
            started.unwrap().detach();
        });
        test.look(cx, |state, cx| {
            let runs = state.runs_of(&context, cx).into_iter();
            runs.filter(|it| it.state == State::Running).count()
        })
    };
    let open = |cx: &mut TestAppContext| {
        test.act(cx, |state, cx| state.open_workflow(context.clone(), cx));
        test.read_with(cx, |state, cx| state.open_run_id(cx).cloned())
    };
    assert_eq!(begin(cx), 1);
    let main = open(cx).unwrap();
    assert_eq!(begin(cx), 1, "it runs here already");

    let worktree = test.open_worktree(cx);
    // The run of the repository is not what is going on here, and does not stand in the way.
    assert_ne!(open(cx), Some(main.clone()));
    assert_eq!(begin(cx), 2);
    let here = open(cx).unwrap();
    assert_ne!(here, main);
    test.read_with(cx, |state, cx| {
        let run = state.find_run(&here, cx).unwrap();
        assert_eq!(run.worktree.as_ref(), Some(&worktree.id));
        assert_eq!(run.project, None);
        let folder = worktree.cwd.file_name().unwrap().to_string_lossy();
        let place = state.place_of_run(run, cx);
        assert_eq!(place.as_deref(), Some(folder.as_ref()));
        // An old one still says its project.
        let all = state.runs_of(&context, cx);
        let old = all.iter().find(|it| it.project.is_some()).unwrap();
        let old = state.place_of_run(old, cx);
        assert_eq!(old.as_deref(), Some("Mermaid diagrams in the chat"));
    });
    test.select_workspace(0, cx);
    assert_eq!(open(cx), Some(main));
    test.capture.expect_errors(&[]);
}

//! The whole window over the mock world, and in `real` over real folders, in `claude` over the
//! stand-in for Claude Code. Each test fails when an
//! error was written that it did not expect.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "ui/chance.rs"]
mod chance;
#[path = "ui/changes.rs"]
mod changes;
#[path = "ui/claude.rs"]
mod claude;
#[path = "../../thread/tests/support/conversations.rs"]
mod conversations;
#[path = "ui/journeys.rs"]
mod journeys;
#[path = "ui/page_tree.rs"]
mod page_tree;
#[path = "ui/pages.rs"]
mod pages;
#[path = "ui/projects.rs"]
mod projects;
#[path = "ui/real.rs"]
mod real;
#[path = "ui/servers.rs"]
mod servers;
#[path = "ui/settings.rs"]
mod settings;
#[path = "ui/sizes.rs"]
mod sizes;
#[path = "../../thread/tests/support/stand_in.rs"]
mod stand_in;
#[path = "ui/terminals.rs"]
mod terminals;
#[path = "ui/transcript.rs"]
mod transcript;
#[path = "ui/workflows.rs"]
mod workflows;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use diagnostics::{Capture, capture};
use fake_world::{FakeWorld, long_conversation};
use gpui_kit::component::input::EditorState;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement, Modifiers,
    Render, ScrollDelta, SharedString, TestAppContext, VisualTestContext,
    WindowBounds, WindowOptions, point, px,
};
use page::{Page, Scope, Source as _};
use search::{Contents, Names, Query, State};
use thread::{Conversations, Mode, ThreadId, ThreadStatus, Threads};
use window::{Layout, Panel, Parts, TabKind, View, WindowPlace, WindowState};
use workbench::Workbench;
use workbench::actions::{
    AddWorkspace, CloseTab, OpenCommands, OpenPalette, ShowSearch, ToggleBottom,
};
use workflow::WorkflowId;
use workspace::Workspace;
use worktree::Worktree;

struct Test<B = FakeWorld> {
    capture: Capture,
    world: Arc<B>,
    state: Entity<WindowState>,
    window: AnyWindowHandle,
    /// How many times the window was drawn.
    draws: Rc<Cell<usize>>,
}

/// The window with a counter of its draws: the root of a window is made anew in each of them.
struct Counted {
    workbench: Entity<Workbench>,
    draws: Rc<Cell<usize>>,
}

impl Render for Counted {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut Context<Self>,
    ) -> impl IntoElement {
        self.draws.set(self.draws.get() + 1);
        self.workbench.clone()
    }
}

/// The workspace gpui, which is for tests of a window at rest: no thread of it works.
const AT_REST: usize = 4;

fn open(name: &str, workspace: usize, cx: &mut TestAppContext) -> Test {
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    if workspace == AT_REST {
        // The tab of a workspace out of sight shows that Claude works too.
        stop_threads(&world);
    }
    let test = open_over(capture(name), world.clone(), world.parts(), cx);
    if workspace > 0 {
        test.act(cx, |state, cx| {
            let workspace = state.workspaces(cx).items()[workspace].clone();
            state.select_workspace(workspace, cx);
        });
    }
    test
}

/// The window over any world, with its first workspace.
fn open_over<B: 'static>(
    capture: Capture,
    world: Arc<B>,
    parts: Parts,
    cx: &mut TestAppContext,
) -> Test<B> {
    let diagnostics = capture.diagnostics.clone();
    cx.update(ui::start_kit);
    cx.update(ui::init);
    cx.update(workbench::init);
    let layout = Layout::load(parts.store.as_ref());
    let state = cx.new(|cx| WindowState::new(parts, diagnostics, layout, cx));
    let draws = Rc::new(Cell::new(0));
    let opening = cx.update(|cx| {
        let (state, draws) = (state.clone(), draws.clone());
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let workbench = cx.new(|cx| Workbench::new(state, window, cx));
            cx.new(|_| Counted { workbench, draws })
        })
    });
    cx.run_until_parked();
    drop(opening);
    let window = cx.windows()[0];
    let test = Test {
        capture,
        world,
        state,
        window,
        draws,
    };
    test.draw(cx);
    test
}

impl<B> Test<B> {
    fn act(
        &self,
        cx: &mut TestAppContext,
        action: impl FnOnce(&mut WindowState, &mut gpui_kit::Context<WindowState>),
    ) {
        self.state.update(cx, action);
        self.draw(cx);
    }

    /// Lets the emulators of the terminals, which are on threads of their own, do all that they were told,
    /// and the window draw what came of it.
    fn settle_terminals(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        // A frame is given only once the last one was drawn, and a key makes an output of the shell.
        for _ in 0..3 {
            let open: Vec<_> = self.look(cx, |state, cx| {
                let terminals = state.terminals().map(|it| it.read(cx).all());
                let open = terminals.unwrap_or_default().iter();
                open.map(|it| it.terminal.clone()).collect()
            });
            if open.is_empty() {
                break;
            }
            for terminal in open {
                terminal.update(cx, terminal::Terminal::settle);
            }
            cx.run_until_parked();
        }
    }

    /// Only an active window tells where the focus goes, and the one of a user is active.
    fn activate(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, _| window.activate_window())
            .unwrap();
        self.draw(cx);
    }

    fn draw(&self, cx: &mut TestAppContext) {
        for _ in 0..2 {
            self.settle_terminals(cx);
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
    }

    fn click(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.click(id, cx))
            .unwrap();
        self.draw(cx);
    }

    fn write(&self, text: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.input(text, cx))
            .unwrap();
        self.draw(cx);
    }

    /// Runs an action of the window as if the user had pressed its key.
    fn run(&self, action: impl gpui_kit::Action, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_action(Box::new(action), cx);
        })
        .unwrap();
        self.draw(cx);
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.press(key, cx))
            .unwrap();
        self.draw(cx);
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

    /// How many elements with this id are drawn.
    fn count(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        cx: &mut TestAppContext,
    ) -> usize {
        cx.update_window(self.window, |_, window, _| window.find_all(id).len())
            .unwrap()
    }

    /// Clicks on a tab of the center, the zeroth is the tab of the page.
    fn click_center_tab(&self, index: usize, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.within("center-tabs").click(index, cx);
        })
        .unwrap();
        self.draw(cx);
    }

    /// Clicks on what has this text. By the place and not by the id: a row and what is in it have the
    /// same one.
    fn click_label(&self, label: &str, cx: &mut TestAppContext) {
        let mut cx = VisualTestContext::from_window(self.window, cx);
        let found = cx.update(|window, _| window.find_by_label(label).bounds());
        cx.simulate_click(found.center(), Modifiers::default());
        self.draw(&mut cx);
    }

    /// The menu of what has this text.
    fn right_click_label(&self, label: &str, cx: &mut TestAppContext) {
        let mut cx = VisualTestContext::from_window(self.window, cx);
        let found = cx.update(|window, _| window.find_by_label(label).bounds());
        let (place, button) = (found.center(), gpui_kit::MouseButton::Right);
        cx.simulate_mouse_down(place, button, Modifiers::default());
        cx.simulate_mouse_up(place, button, Modifiers::default());
        self.draw(&mut cx);
    }

    /// How many elements with this text are drawn, items of an open menu too.
    fn count_label(&self, label: &str, cx: &mut TestAppContext) -> usize {
        cx.update_window(self.window, |_, window, _| {
            window.find_all_by_label(label).len()
        })
        .unwrap()
    }

    /// The commands that the palette offers for what is typed. Only those in sight: the list is longer.
    fn commands(&self, typed: &str, cx: &mut TestAppContext) -> Vec<String> {
        self.run(OpenCommands, cx);
        self.write(typed, cx);
        let labels = cx
            .update_window(self.window, |_, window, _| {
                let items = window.find_all_by_role(gpui_kit::Role::ListBoxOption);
                let labels = items.iter().filter_map(|item| item.label());
                labels.map(std::string::ToString::to_string).collect()
            })
            .unwrap();
        self.press("escape", cx);
        labels
    }

    /// What the window draws again and again, and why it does: the marks of work that are in sight, and what the
    /// window holds for work.
    fn what_moves(&self, cx: &mut TestAppContext) -> String {
        let marks = cx.update_window(self.window, |_, window, _| {
            let elements = window.elements().into_iter();
            let ids =
                elements.filter_map(|it| it.path().last().map(ToString::to_string));
            let marks =
                ids.filter(|id| id.starts_with("spinner-") || id == "working");
            marks.collect::<Vec<_>>()
        });
        let marks = marks.unwrap();
        let (threads, run) = self.look(cx, |state, cx| {
            let threads = state.threads().map(|it| it.read(cx));
            let here = threads.map_or_default(|it| it.list().items().to_vec());
            let others = threads.map_or_default(Threads::elsewhere);
            let others = others.iter().flat_map(|(_, it)| it.iter().cloned());
            let listed = here.into_iter().chain(others);
            let open = state.conversation(cx).map(|it| it.thread.clone());
            let works = |it: &thread::Thread| it.status == ThreadStatus::Working;
            let listed = listed
                .filter(works)
                .map(|it| format!("{} in a list", it.id));
            let open = open.into_iter().filter(works);
            let threads =
                listed.chain(open.map(|it| format!("{} that is open", it.id)));
            (threads.collect::<Vec<_>>(), state.running_run(cx).is_some())
        });
        format!("marks {marks:?}, threads at work {threads:?}, a run at work: {run}")
    }

    /// Draws the frames that the window itself asks for, such as those of an animation, until it asks
    /// for none. Then the time moves and the window must not be drawn again.
    fn expect_rest(&self, cx: &mut TestAppContext) {
        self.settle_terminals(cx);
        let frame = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            let asked = cx.update_window(self.window, |_, window, cx| {
                window.simulate_next_frame(cx)
            });
            cx.run_until_parked();
            asked.unwrap()
        };
        let mut left = 600;
        while frame(cx) > 0 {
            left -= 1;
            assert!(
                left > 0,
                "the window asks for frames for ever: {}",
                self.what_moves(cx)
            );
            cx.executor().advance_clock(Duration::from_millis(16));
        }
        // The pause before the layout is saved and the end of notifications are a part of settling.
        cx.executor().advance_clock(Duration::from_secs(10));
        while frame(cx) > 0 {
            cx.executor().advance_clock(Duration::from_millis(16));
        }

        let before = self.draws.get();
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_secs(30));
            assert_eq!(frame(cx), 0, "the window asks for a frame at rest");
        }
        assert_eq!(self.draws.get(), before, "the window was drawn at rest");
    }

    /// Lets the wait for the next letter and the search pass.
    fn wait_for_search(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(300));
        self.draw(cx);
    }

    /// The editor of the file in sight.
    fn shown_editor(&self, cx: &mut TestAppContext) -> Entity<EditorState> {
        let editor = cx.update_window(self.window, |_, window, cx| {
            let file = self.state.read(cx).active_file(cx).unwrap();
            let document = file.document.ready().unwrap().clone();
            document.update(cx, |document, cx| {
                document.editor(window, cx, |editor| editor)
            })
        });
        editor.unwrap()
    }

    /// What is selected in it.
    fn selected(&self, cx: &mut TestAppContext) -> String {
        let editor = self.shown_editor(cx);
        cx.read(|cx| editor.read(cx).selected_value().to_string())
    }

    /// The id of the tab of the workspace with this name.
    fn workspace_tab(&self, name: &str, cx: &TestAppContext) -> SharedString {
        let workspaces = self.workspaces(cx);
        let workspace = workspaces.iter().find(|it| it.name == name).unwrap();
        format!("workspace-tab-{}", workspace.id).into()
    }

    /// The menu of the tab of the workspace with this name.
    fn open_tab_menu(&self, name: &str, cx: &mut TestAppContext) {
        let tab = self.workspace_tab(name, cx);
        cx.update_window(self.window, |_, window, cx| window.right_click(tab, cx))
            .unwrap();
        self.draw(cx);
    }

    /// Clicks on an item in the menu of the plus behind the workspaces.
    fn add_from_menu(&self, label: &str, cx: &mut TestAppContext) {
        self.click("add-workspace", cx);
        self.click_label(label, cx);
    }

    /// Opens a worktree of the repository in sight from that menu.
    fn open_first_worktree(&self, cx: &mut TestAppContext) -> Worktree {
        let worktree =
            self.read_with(cx, |state, cx| state.worktrees(cx).items()[0].clone());
        self.add_from_menu(&worktree.name, cx);
        worktree
    }

    fn shown_workspace(&self, cx: &TestAppContext) -> String {
        self.read(cx, |state| state.workspace.clone().unwrap().name)
    }

    fn thread(&self, title: &str, cx: &TestAppContext) -> ThreadId {
        self.read_with(cx, |state, cx| {
            let mut threads = state.all_threads(cx).iter();
            let thread = threads.find(|it| it.title.contains(title));
            thread.unwrap().id.clone()
        })
    }

    /// Is the tab of the thread whole in its row, or at least partly beyond the edge?
    fn is_tab_whole(&self, thread: &ThreadId, cx: &mut TestAppContext) -> bool {
        let id = tab_id("thread-tab", thread);
        cx.update_window(self.window, |_, window, _| {
            let strip = window.find("thread-tabs").bounds();
            let tab = window.find(id).bounds();
            strip.left() <= tab.left() && tab.right() <= strip.right()
        })
        .unwrap()
    }
}

impl Test {
    /// Moves the time so that Claude gets to its next question or to the end.
    fn pass(&self, cx: &mut TestAppContext) {
        self.world.skip(Duration::from_secs(60));
        cx.executor().advance_clock(Duration::from_millis(100));
        self.draw(cx);
    }
}

/// Ends the work of Claude in all workspaces.
fn stop_threads(world: &FakeWorld) {
    for (_, thread) in Conversations::busy(world) {
        if thread.status == ThreadStatus::Working {
            Conversations::stop(world, &thread.id).unwrap();
        }
    }
}

fn tab_id(prefix: &str, thread: &ThreadId) -> gpui_kit::ElementId {
    gpui_kit::SharedString::from(format!("{prefix}-{thread}")).into()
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
fn every_page_of_every_workspace_is_drawn(cx: &mut TestAppContext) {
    let test = open("ui-pages", 0, cx);
    for index in 0..6 {
        test.act(cx, |state, cx| {
            let workspace = state.workspaces(cx).items()[index].clone();
            state.select_workspace(workspace, cx);
        });
        for panel in [
            Panel::FileExplorer,
            Panel::Search,
            Panel::Changes,
            Panel::Pages,
            Panel::Workflows,
        ] {
            test.act(cx, |state, cx| state.open_panel(panel, cx));
        }
        let (projects, threads, runs, workflows) =
            test.read_with(cx, |state, cx| {
                (
                    state.projects(cx).items().to_vec(),
                    state.all_threads(cx).to_vec(),
                    state.runs(cx).unwrap().items().to_vec(),
                    state.workflows().unwrap().read(cx).list().items().to_vec(),
                )
            });
        for project in projects {
            let scope = Scope::Project(project.id);
            for page in test.world.search(&scope, "").unwrap() {
                let scope = scope.clone();
                test.act(cx, |state, cx| state.open_page(scope, page, cx));
            }
        }
        // The palette opens the archived ones, so they have to draw too. One is enough.
        let archived = threads.iter().find(|it| it.archived).cloned();
        let active = threads.into_iter().filter(|it| !it.archived);
        for thread in active.chain(archived) {
            test.act(cx, |state, cx| state.open_thread(thread.id, cx));
        }
        for run in runs {
            test.act(cx, |state, cx| state.open_run(run.id, cx));
        }
        for workflow in workflows {
            test.act(cx, |state, cx| state.open_workflow(workflow.id.clone(), cx));
        }
        test.act(cx, window::WindowState::open_problems);
        test.act(cx, window::WindowState::toggle_sidebar);
        test.act(cx, window::WindowState::toggle_sidebar);

        // A file, a diff and a terminal next to an open thread and without it.
        let changed = test.look(cx, |state, cx| {
            state.git_status(cx).unwrap().changes.clone()
        });
        test.act(cx, |state, cx| state.open_file("Taskfile.yml".into(), cx));
        test.act(cx, |state, cx| state.open_file("locked.txt".into(), cx));
        for change in changed {
            test.act(cx, |state, cx| state.open_diff(change.path, cx));
        }
        test.act(cx, window::WindowState::toggle_bottom);
        test.act(cx, |state, cx| state.run_task("build".into(), cx));
        test.act(cx, window::WindowState::close_thread_panel);
        test.act(cx, window::WindowState::select_page_tab);
        test.act(cx, window::WindowState::toggle_bottom);
    }
    test.capture.expect_errors(&[
        "The threads cannot be loaded",
        "locked.txt cannot be read",
    ]);
}

#[gpui_kit::test]
fn project_is_created_through_the_form(cx: &mut TestAppContext) {
    let test = open("ui-form", 0, cx);
    test.act(cx, window::WindowState::open_problems);
    let window = test.window;
    let state = test.state.clone();
    cx.update_window(window, |_, window, cx| {
        sidebar::new_project(state, window, cx);
    })
    .unwrap();
    test.draw(cx);

    // An empty name is refused and the form stays open.
    test.click("submit-form", cx);
    assert_eq!(test.count("submit-form", cx), 1);
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Problems);
    test.write("Returns", cx);
    test.click("submit-form", cx);
    test.read_with(cx, |state, cx| {
        let (scope, _) = state.page_in_sight().unwrap();
        let projects = state.projects(cx).items();
        let project = projects.iter().find(|it| it.name == "Returns").unwrap();
        assert_eq!(*scope, Scope::Project(project.id.clone()));
    });
    // In a test the library warns that it has no icons and no font, those warnings do not belong
    // here.
    let mut problems = test.capture.diagnostics.problems();
    problems.retain(|problem| problem.record["target"] == diagnostics::CALL);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].level(), "WARN");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn failed_threads_are_loaded_by_retry(cx: &mut TestAppContext) {
    let test = open("ui-retry", 2, cx);
    assert!(test.read_with(cx, |state, cx| {
        state.thread_list(cx).unwrap().error().is_some()
    }));
    test.click("retry-activity", cx);
    assert!(test.read_with(cx, |state, cx| {
        state.thread_list(cx).unwrap().ready().is_some()
    }));
    test.capture
        .expect_errors(&["The threads cannot be loaded"]);
}

#[gpui_kit::test]
fn workflow_is_started_and_stopped_by_its_buttons(cx: &mut TestAppContext) {
    let test = open("ui-run", 0, cx);
    test.act(cx, |state, cx| {
        state.open_workflow(WorkflowId::new("statics"), cx);
    });
    let start = |cx: &mut TestAppContext| {
        test.click("start-run", cx);
        assert!(test.read_with(cx, |state, cx| state.running_run(cx).is_none()));
        test.click("confirm-start", cx);
        // The dialog has gone with the start.
        assert_eq!(test.count("confirm-start", cx), 0);
        assert!(test.read_with(cx, |state, cx| state.running_run(cx).is_some()));
    };
    start(cx);
    test.click("stop-run", cx);
    assert!(test.read_with(cx, |state, cx| state.running_run(cx).is_none()));
    test.click("archive-run", cx);
    assert!(test.read_with(cx, |state, cx| state.open_run_id(cx).is_none()));
    start(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn thread_that_cannot_be_archived_says_so(cx: &mut TestAppContext) {
    let test = open("ui-archive", 0, cx);
    let thread = test.read_with(cx, |state, cx| {
        let mut threads = state.thread_list(cx).unwrap().items().iter();
        let locked = threads.find(|it| it.title.contains("locked"));
        locked.unwrap().id.clone()
    });
    test.act(cx, |state, cx| state.open_thread(thread.clone(), cx));
    test.click("archive-thread", cx);
    assert!(!test.read_with(cx, |state, cx| {
        state.find_thread(&thread, cx).unwrap().archived
    }));
    test.capture.expect_errors(&["cannot be archived"]);
}

#[gpui_kit::test]
fn plus_creates_a_thread_and_the_message_is_answered(cx: &mut TestAppContext) {
    let test = open("ui-chat", 0, cx);
    test.click("new-thread", cx);
    let status = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            state.conversation(cx).unwrap().thread.status
        })
    };
    let texts = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| state.conversation(cx).unwrap().items.len())
    };
    assert_eq!(texts(cx), 0);

    // An empty message is not sent, a written one is. The second waits in the queue and can be
    // taken back.
    test.press("enter", cx);
    assert_eq!(texts(cx), 0);
    test.write("Fix the total", cx);
    test.press("enter", cx);
    assert_eq!(status(cx), ThreadStatus::Working);
    test.write("And the invoices", cx);
    test.press("enter", cx);
    let queue = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            let detail = state.conversation(cx).unwrap();
            detail.chat.as_ref().unwrap().queue.messages.len()
        })
    };
    assert_eq!(queue(cx), 1);
    test.click(("edit-queued", 0usize), cx);
    assert_eq!(queue(cx), 0);

    test.pass(cx);
    assert_eq!(status(cx), ThreadStatus::Idle);
    test.click("steps-0", cx);
    test.click("tool-2", cx);
    // The returned text is still being written.
    test.press("enter", cx);
    assert_eq!(status(cx), ThreadStatus::Working);
    test.press("escape", cx);
    assert_eq!(status(cx), ThreadStatus::Idle);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_keys_hold_after_the_panel_with_the_focus_is_closed(cx: &mut TestAppContext) {
    let test = open("ui-lost-focus", 0, cx);
    test.click("new-thread", cx);
    test.write("not sent", cx);
    let id = test.read(cx, |state| state.shown_thread().cloned().unwrap());
    test.click(tab_id("thread-tab", &id), cx);
    assert!(test.read(cx, |state| state.shown_thread().is_none()));
    test.press("cmd-p", cx);
    assert_eq!(test.count("palette", cx), 1);
    test.capture.expect_errors(&[]);
}

/// The dialog gives the focus back to an editor that is out of sight by then.
#[gpui_kit::test]
fn the_keys_hold_in_a_worktree_that_a_form_has_made(cx: &mut TestAppContext) {
    let test = open("ui-form-focus", 0, cx);
    test.activate(cx);
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    test.write("mine ", cx);
    for (branch, pause) in [("one", 0), ("two", 50), ("three", 1000)] {
        test.add_from_menu("New worktree…", cx);
        test.write(branch, cx);
        test.click("submit-form", cx);
        assert_eq!(test.shown_workspace(cx), branch);
        cx.executor().advance_clock(Duration::from_millis(pause));
        test.draw(cx);
        test.press("cmd-p", cx);
        assert_eq!(test.count("palette", cx), 1, "{branch}");
        test.press("escape", cx);
        test.act(cx, |state, cx| {
            let first = state.workspaces(cx).items()[0].clone();
            state.select_workspace(first, cx);
        });
        test.click_center_tab(1, cx);
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn waiting_thread_goes_on_after_yes(cx: &mut TestAppContext) {
    let test = open("ui-permission", 0, cx);
    let acp = test.thread("crate acp", cx);
    test.act(cx, |state, cx| state.open_thread(acp, cx));
    let chat = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            state.conversation(cx).unwrap().chat.clone().unwrap()
        })
    };
    assert_eq!(chat(cx).options.mode, Mode::Ask);
    assert_eq!(chat(cx).requests.len(), 1);
    test.click("allow", cx);
    assert_eq!(chat(cx).requests, [] as [thread::Request; 0]);
    test.pass(cx);
    assert_eq!(
        test.read_with(cx, |state, cx| state
            .conversation(cx)
            .unwrap()
            .thread
            .status),
        ThreadStatus::Idle
    );
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn pages_begin_with_the_overview(cx: &mut TestAppContext) {
    let test = open("ui-pages-home", 0, cx);
    let scope = Scope::Workspace(
        test.read(cx, |state| state.workspace.as_ref().unwrap().id.clone()),
    );
    let page = Page {
        id: "errors.mdx".into(),
        title: "Errors".into(),
        icon: None,
        is_folder: false,
    };
    test.act(cx, |state, cx| state.open_page(scope, page, cx));
    // The panel leaves the center as it is, the first row leads to the overview.
    test.act(cx, |state, cx| state.open_panel(Panel::Pages, cx));
    assert!(test.read(cx, |state| matches!(state.view, View::Page { .. })));
    test.click("home", cx);
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Overview);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_icons_of_the_rail_switch_and_hide_the_panel(cx: &mut TestAppContext) {
    const ICONS: [&str; 5] = ["Explorer", "Search", "Changes", "Pages", "Workflows"];
    let test = open("ui-rail", AT_REST, cx);
    test.activate(cx);
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    let center = |cx: &TestAppContext| {
        test.read(cx, |state| {
            (state.view.clone(), state.tab, state.tabs.clone())
        })
    };
    let before = center(cx);
    let shown = |cx: &mut TestAppContext| {
        for icon in ICONS {
            assert_eq!(test.count(icon, cx), 1, "{icon}");
        }
        let panel = test.look(cx, WindowState::shown_panel);
        assert_eq!(test.count("panel", cx), usize::from(panel.is_some()));
        assert_eq!(center(cx), before);
        panel
    };
    assert_eq!(shown(cx), Some(Panel::FileExplorer));
    for (icon, panel) in ICONS.into_iter().zip([
        Panel::FileExplorer,
        Panel::Search,
        Panel::Changes,
        Panel::Pages,
        Panel::Workflows,
    ]) {
        if shown(cx) != Some(panel) {
            test.click(icon, cx);
        }
        assert_eq!(shown(cx), Some(panel));
        test.click(icon, cx);
        assert_eq!(shown(cx), None, "the second click on {icon}");
        test.click(icon, cx);
        assert_eq!(shown(cx), Some(panel));
    }

    // The key and the button hide what is open and bring it back.
    for _ in 0..2 {
        test.press("cmd-b", cx);
        assert_eq!(shown(cx), None);
        test.click("toggle-sidebar", cx);
        assert_eq!(shown(cx), Some(Panel::Workflows));
    }
    // The keys hold also when what had the focus has gone with its panel.
    test.press("cmd-shift-f", cx);
    for expected in [None, Some(Panel::Search)] {
        test.press("cmd-b", cx);
        assert_eq!(shown(cx), expected);
    }
    test.click("Changes", cx);
    // An icon of a hidden sidebar opens its own panel.
    test.press("cmd-b", cx);
    test.click("Search", cx);
    assert_eq!(shown(cx), Some(Panel::Search));
    // No place has been asked for.
    assert_eq!(test.count("References", cx), 0);
    assert_eq!(test.count("profile-switcher", cx), 1);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn thread_tab_opens_the_panel_and_the_second_click_closes_it(
    cx: &mut TestAppContext,
) {
    let test = open("ui-thread-tabs", 0, cx);
    let (mdx, waiting, working) = (
        test.thread("mdx", cx),
        test.thread("crate acp", cx),
        test.thread("Mermaid", cx),
    );
    // Each thread of the workspace that is not archived has a tab.
    let tabs = test.read_with(cx, |state, cx| state.thread_tabs(cx).len());
    assert!(tabs > 3);
    for thread in [&mdx, &waiting, &working] {
        assert_eq!(test.count(tab_id("thread-tab", thread), cx), 1);
    }
    assert_eq!(test.count("thread-panel", cx), 0);

    test.click(tab_id("thread-tab", &mdx), cx);
    assert_eq!(
        test.read(cx, |state| state.shown_thread().cloned()),
        Some(mdx.clone())
    );
    assert_eq!(test.count("thread-panel", cx), 1);
    // The page in the center stayed.
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Overview);
    assert_eq!(test.count("page-tab", cx), 1);

    test.click(tab_id("thread-tab", &mdx), cx);
    assert!(!test.read(cx, |state| state.is_thread_open));
    assert_eq!(test.count("thread-panel", cx), 0);

    test.act(cx, |state, cx| state.open_thread(waiting.clone(), cx));
    test.click("close-thread-panel", cx);
    assert_eq!(test.count("thread-panel", cx), 0);

    // Only a thread that does not work and asks nothing can be archived from its tab.
    assert_eq!(test.count(tab_id("thread-tab", &waiting), cx), 1);
    assert_eq!(test.count(tab_id("archive-tab", &waiting), cx), 0);
    // It is in the tab of its worktree, which the click has opened.
    assert_eq!(test.shown_workspace(cx), "remove-acp");
    test.click(test.workspace_tab("aigent", cx), cx);
    assert_eq!(test.count(tab_id("thread-tab", &waiting), cx), 0);
    assert_eq!(test.count(tab_id("archive-tab", &working), cx), 0);
    test.click(tab_id("archive-tab", &mdx), cx);
    assert!(test.read_with(cx, |state, cx| {
        state.find_thread(&mdx, cx).unwrap().archived
    }));
    assert_eq!(test.count(tab_id("thread-tab", &mdx), cx), 0);
    // The click on the button did not open the tab.
    assert!(!test.read(cx, |state| state.is_thread_open));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn strip_of_thread_tabs_scrolls_to_the_opened_one(cx: &mut TestAppContext) {
    let test = open("ui-thread-strip", 0, cx);
    // This many threads do not fit into the row.
    for _ in 0..16 {
        test.click("new-thread", cx);
    }
    let (oldest, newest) = test.read_with(cx, |state, cx| {
        let tabs = state.thread_tabs(cx);
        assert_eq!(state.shown_thread(), Some(&tabs.last().unwrap().id));
        (tabs[0].id.clone(), tabs.last().unwrap().id.clone())
    });
    assert!(test.is_tab_whole(&newest, cx) && !test.is_tab_whole(&oldest, cx));
    // The button of a new thread stays in sight even when the tabs do not fit.
    assert_eq!(test.count("new-thread", cx), 1);

    test.act(cx, |state, cx| state.open_thread(oldest.clone(), cx));
    assert!(test.is_tab_whole(&oldest, cx) && !test.is_tab_whole(&newest, cx));
    test.capture.expect_errors(&[]);
}

/// The branch is known only after the thread of a worktree is open, and the name of a new thread only after
/// its first message. Both take place in the row.
#[gpui_kit::test]
fn the_open_tab_stays_whole_when_its_row_changes(cx: &mut TestAppContext) {
    let test = open("ui-thread-strip-changes", 0, cx);
    test.resize(1440., 900., cx);
    let oldest = test.read_with(cx, |state, cx| state.thread_tabs(cx)[0].id.clone());
    let last = test.thread("Obnovení", cx);
    test.act(cx, |state, cx| state.open_thread(last.clone(), cx));
    assert!(test.is_tab_whole(&last, cx), "the branch pushed it out");

    test.click("new-thread", cx);
    let new = test.read(cx, |state| state.shown_thread().cloned());
    let new = new.unwrap();
    assert!(test.is_tab_whole(&new, cx));
    let name = "A name that is much longer than that of a new thread";
    Conversations::retitle(&*test.world, &new, name).unwrap();
    test.draw(cx);
    assert!(test.is_tab_whole(&new, cx), "its name pushed it out");

    // A change does not take the user back from the tabs that they went to look at.
    let delta = ScrollDelta::Pixels(point(px(5000.), px(0.)));
    cx.update_window(test.window, |_, window, cx| {
        window.scroll("thread-tabs", delta, cx);
    })
    .unwrap();
    test.draw(cx);
    assert!(test.is_tab_whole(&oldest, cx) && !test.is_tab_whole(&new, cx));
    Conversations::retitle(&*test.world, &oldest, "Another").unwrap();
    test.draw(cx);
    assert!(test.is_tab_whole(&oldest, cx) && !test.is_tab_whole(&new, cx));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn page_tab_and_file_tabs_share_the_center(cx: &mut TestAppContext) {
    let test = open("ui-center-tabs", 0, cx);
    assert_eq!(test.count("page-tab", cx), 1);
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    assert_eq!(test.count("page-tab", cx), 0);

    // The tab of the page is the first and cannot be closed, the files have a cross.
    assert_eq!(test.count(("close-tab", 0usize), cx), 1);
    assert_eq!(test.count(("close-tab", 1usize), cx), 0);
    test.click_center_tab(0, cx);
    assert_eq!(test.read(cx, |state| state.tab), None);
    assert_eq!(test.count("page-tab", cx), 1);
    test.click_center_tab(1, cx);
    assert_eq!(test.read(cx, |state| state.tab), Some(0));

    // The arrow back moves in the page and selects it.
    test.act(cx, window::WindowState::open_problems);
    test.click_center_tab(1, cx);
    test.click("go-back", cx);
    test.read(cx, |state| {
        assert_eq!((&state.view, state.tab), (&View::Overview, None));
        assert_eq!(state.tabs.len(), 1);
    });

    // The sidebar is hidden from the title bar, the bottom panel from the status bar.
    test.click("toggle-sidebar", cx);
    assert!(test.read(cx, |state| state.is_sidebar_collapsed));
    test.click("toggle-bottom", cx);
    assert!(test.read(cx, |state| state.is_bottom_open));
    for gone in ["toggle-main", "toggle-editor"] {
        assert_eq!(test.count(gone, cx), 0);
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn menu_of_the_title_bar_opens_the_settings(cx: &mut TestAppContext) {
    let test = open("ui-menu", 0, cx);
    let count = |label: &'static str, cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, _| {
            window.find_all_by_label(label).len()
        })
        .unwrap()
    };
    assert_eq!(count("Keymap File", cx), 0);
    test.click("app-menu", cx);
    for label in ["Settings", "Themes", "Keymap File"] {
        assert_eq!(count(label, cx), 1, "{label}");
    }
    test.click_label("Settings", cx);
    assert_eq!(test.read(cx, |it| it.view.clone()), View::Settings);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn palette_chooses_its_mode_by_the_first_character(cx: &mut TestAppContext) {
    let test = open("ui-palette", 0, cx);
    let is_open = |cx: &mut TestAppContext| test.count("palette", cx) > 0;

    // `>` is commands, the key opens them with the prefix at once.
    test.run(OpenCommands, cx);
    assert!(is_open(cx));
    test.write("sidebar toggle", cx);
    test.press("enter", cx);
    assert!(!is_open(cx));
    assert!(test.read(cx, |state| state.is_sidebar_collapsed));

    // Without a prefix it finds a file in the folder that is worked over.
    test.click("open-palette", cx);
    test.write("mermaid theme", cx);
    test.wait_for_search(cx);
    test.press("enter", cx);
    assert!(!is_open(cx));
    test.read(cx, |state| {
        assert_eq!(
            state.active_tab().unwrap().path,
            "crates/mermaid/src/theme.rs"
        );
    });
    // The search belonged to the palette, nothing is left of it after the closing.
    assert!(test.names(cx, |it| it.query().is_none()));

    // `@` is threads, they open in the panel and the file in the center stays.
    let mdx = test.thread("mdx", cx);
    test.run(OpenPalette, cx);
    test.write("@mdx", cx);
    test.press("enter", cx);
    test.read(cx, |state| {
        assert_eq!(state.shown_thread(), Some(&mdx));
        assert_eq!(state.tab, Some(0));
    });
    // The archived ones are only here, after the open ones.
    let archived = test.read_with(cx, |state, cx| {
        let mut threads = state.all_threads(cx).iter();
        threads.find(|it| it.archived).unwrap().clone()
    });
    test.run(OpenPalette, cx);
    test.write(&format!("@{}", archived.title), cx);
    test.press("enter", cx);
    assert_eq!(
        test.read(cx, |state| state.shown_thread().cloned()),
        Some(archived.id)
    );

    // `:` is projects and workspaces.
    test.run(OpenPalette, cx);
    test.write(":rewrite to gpui", cx);
    test.press("enter", cx);
    test.read_with(cx, |state, cx| {
        // The center stays, the project is unfolded in the panel.
        assert_eq!(
            state.active_tab().unwrap().path,
            "crates/mermaid/src/theme.rs"
        );
        assert_eq!(state.shown_panel(cx), Some(Panel::Pages));
    });
    assert_eq!(test.count_label("No pages", cx), 1);

    // `/` runs a task of the Taskfile in the terminal.
    test.run(OpenPalette, cx);
    test.write("/build", cx);
    test.press("enter", cx);
    assert_eq!(test.count_label("task build", cx), 1);

    // `#` searches for a text and opens the file on the line of the match.
    test.run(OpenPalette, cx);
    test.write("#ThemeSelection", cx);
    test.wait_for_search(cx);
    test.press("enter", cx);
    assert_eq!(
        test.contents(cx, |it| it.query().text.clone()),
        "ThemeSelection"
    );
    test.read(cx, |state| {
        assert_eq!(
            state.active_tab().unwrap().path,
            "crates/mermaid/src/theme.rs"
        );
    });

    // `?` lists the modes, the selected one only writes its prefix and the palette stays open.
    test.run(OpenPalette, cx);
    test.write("?", cx);
    test.press("down", cx);
    test.press("enter", cx);
    assert!(is_open(cx));
    test.write("show problems", cx);
    test.press("enter", cx);
    assert!(!is_open(cx));
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Problems);

    // Escape first erases the text after the prefix, the second time it closes the palette.
    test.run(OpenCommands, cx);
    test.write("nothing like this", cx);
    test.press("escape", cx);
    assert!(is_open(cx));
    test.press("escape", cx);
    assert!(!is_open(cx));
    // The keys of the window hold after the palette is closed too.
    assert!(!test.read(cx, |state| state.is_sidebar_collapsed));
    test.press("cmd-b", cx);
    assert!(test.read(cx, |state| state.is_sidebar_collapsed));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn changed_file_opens_its_diff_and_the_tab_closes(cx: &mut TestAppContext) {
    let test = open("ui-diff", 0, cx);
    test.act(cx, |state, cx| state.open_panel(Panel::Changes, cx));
    test.click(("change", 0usize), cx);
    test.look(cx, |state, cx| {
        let tab = state.active_tab().unwrap();
        assert_eq!(
            (tab.path.as_str(), tab.kind),
            ("docs/testing.md", TabKind::Diff)
        );
        assert!(
            state.tab == Some(0) && state.active_diff(cx).unwrap().ready().is_some()
        );
    });
    test.click("diff-unified", cx);
    test.click(("stage", 0usize), cx);
    assert!(test.look(cx, |state, cx| {
        state.git_status(cx).unwrap().changes[0].is_staged()
    }));

    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    test.click(("close-tab", 1usize), cx);
    test.run(CloseTab, cx);
    // After the last file the tab of the page is left.
    test.read(cx, |state| {
        assert!(state.tabs.is_empty() && state.tab.is_none());
    });
    assert_eq!(test.count("page-tab", cx), 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn search_result_opens_the_file_on_its_line(cx: &mut TestAppContext) {
    let test = open("ui-search", 0, cx);
    test.run(ShowSearch, cx);
    test.write("unresolved", cx);
    test.wait_for_search(cx);
    test.contents(cx, |it| {
        assert!(matches!(it.state(), State::Done { has_more: false }));
        assert!(
            it.files().is_empty(),
            "the word is only in a diagnostic, not in a file"
        );
    });

    let query = Query {
        text: "ThemeSelection".into(),
        is_case_sensitive: true,
        is_whole_word: true,
        is_regex: false,
    };
    test.search(query, cx);
    test.click("search-line-0-0", cx);
    test.read(cx, |state| {
        assert_eq!(
            state.active_tab().unwrap().path,
            "crates/mermaid/src/theme.rs"
        );
        // The editor took the place and jumped to it.
        assert_eq!(state.reveal, None);
    });
    assert_eq!(test.selected(cx), "ThemeSelection");
    // The lines of a file fold under it.
    test.click(("search-file", 0usize), cx);
    assert_eq!(test.count("search-line-0-0", cx), 0);
    test.click(("search-file", 0usize), cx);
    assert_eq!(test.count("search-line-0-0", cx), 1);
    // The list waits a while for more of what the servers say.
    test.wait_for_search(cx);
    test.click("problems", cx);
    test.click(("code-problem", 0usize), cx);
    assert_eq!(
        test.read(cx, |state| state.active_tab().unwrap().path.clone()),
        "crates/keypress/src/key.rs"
    );
    // The world told of the error as the file was opened, and the editor underlines it.
    let underlined = cx.update_window(test.window, |_, window, cx| {
        let file = test.state.read(cx).active_file(cx).unwrap();
        let document = file.document.ready().unwrap().clone();
        let editor = document.update(cx, |document, cx| {
            document.editor(window, cx, |editor| editor)
        });
        let marks = editor.read(cx).diagnostics().unwrap().iter();
        marks.map(|it| it.message.to_string()).collect::<Vec<_>>()
    });
    assert_eq!(
        underlined.unwrap(),
        ["unresolved import `floem::ui_events`"]
    );
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn search_takes_an_expression_and_the_words_of_the_editor(cx: &mut TestAppContext) {
    let test = open("ui-search-regex", 0, cx);
    let found = |cx: &TestAppContext| {
        test.contents(cx, |it| (it.files().len(), it.matches()))
    };
    test.run(ShowSearch, cx);
    test.click("search-regex", cx);
    test.run(ShowSearch, cx);
    test.write("Theme(Selection", cx);
    test.wait_for_search(cx);
    assert_eq!(test.count("search-error", cx), 1);
    assert_eq!(found(cx), (0, 0));
    // What is selected in the field gives place to what is written.
    test.run(ShowSearch, cx);
    test.write("Theme[S]election", cx);
    test.wait_for_search(cx);
    assert_eq!(test.count("search-error", cx), 0);
    let by_expression = found(cx);
    assert!(by_expression.1 > 0);

    // The selected words are searched for as they are, not as an expression.
    test.click("search-line-0-0", cx);
    assert_eq!(test.selected(cx), "ThemeSelection");
    test.press("cmd-shift-f", cx);
    let query = test.contents(cx, |it| it.query().clone());
    assert_eq!(query.text, "ThemeSelection");
    assert!(!query.is_regex);
    assert_eq!(found(cx), by_expression);
    // The field has the focus, and its words are selected.
    test.write("x", cx);
    test.wait_for_search(cx);
    assert_eq!(test.contents(cx, |it| it.query().text.clone()), "x");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn palette_goes_to_a_place_in_a_file_and_begins_with_the_last_files(
    cx: &mut TestAppContext,
) {
    let test = open("ui-palette-files", 0, cx);
    let place = |cx: &mut TestAppContext| {
        let editor = test.shown_editor(cx);
        let position = cx.read(|cx| editor.read(cx).cursor_position());
        let path = test.read(cx, |state| state.active_tab().unwrap().path.clone());
        (path, position.line + 1, position.character + 1)
    };
    test.run(OpenPalette, cx);
    test.write("mermaid theme:12:5", cx);
    test.press("enter", cx);
    let theme = "crates/mermaid/src/theme.rs".to_string();
    assert_eq!(place(cx), (theme.clone(), 12, 5));
    test.run(OpenPalette, cx);
    test.write("README.md:3", cx);
    test.press("enter", cx);
    assert_eq!(place(cx), ("README.md".to_string(), 3, 1));

    // The file before this one is the first, so the key and Enter go between two of them.
    test.run(OpenPalette, cx);
    test.press("enter", cx);
    assert_eq!(place(cx).0, theme);
    // One that was closed is there too.
    test.run(CloseTab, cx);
    test.run(CloseTab, cx);
    // The tree of files has it as well.
    test.press("cmd-b", cx);
    test.run(OpenPalette, cx);
    assert_eq!(test.count_label("README.md", cx), 1);
    test.press("escape", cx);

    // `#` selects what it has found.
    test.run(OpenPalette, cx);
    test.write("#themeselection", cx);
    test.wait_for_search(cx);
    test.press("enter", cx);
    assert_eq!(place(cx).0, theme);
    assert_eq!(test.selected(cx), "ThemeSelection");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_window_at_rest_is_not_drawn(cx: &mut TestAppContext) {
    // In the workspace gpui no thread works and nothing runs.
    let test = open("ui-rest", 4, cx);
    test.expect_rest(cx);
    // The counter sees a draw that nobody has asked for directly.
    let before = test.draws.get();
    test.state.update(cx, window::WindowState::open_problems);
    cx.run_until_parked();
    assert!(test.draws.get() > before);

    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    test.act(cx, |state, cx| state.open_file("CLAUDE.md".into(), cx));
    test.act(cx, window::WindowState::toggle_bottom);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn workspaces_are_managed_from_their_tabs_and_the_palette(cx: &mut TestAppContext) {
    let test = open("ui-workspaces", 0, cx);
    let names = |cx: &TestAppContext| {
        let names = test.workspaces(cx).into_iter().map(|it| it.name);
        names.collect::<Vec<_>>().join(" ")
    };
    let choose = |name: &str, label: &str, cx: &mut TestAppContext| {
        test.open_tab_menu(name, cx);
        test.click_label(label, cx);
    };
    test.add_from_menu("Open folder…", cx);
    cx.simulate_path_prompt_response(|_| Some(vec!["/code/shop".into()]));
    test.draw(cx);
    assert_eq!(
        names(cx),
        "aigent builders phpilot zed-fork gpui chat-scroll shop"
    );
    // The new one is selected and is the last, so it cannot go to the right.
    assert_eq!(test.shown_workspace(cx), "shop");
    test.open_tab_menu("shop", cx);
    assert_eq!(test.count_label("Move right", cx), 0);
    test.press("escape", cx);
    choose("shop", "Move left", cx);
    assert_eq!(
        names(cx),
        "aigent builders phpilot zed-fork shop gpui chat-scroll"
    );
    // The menu is of its own tab, also when another one is selected, and does not select it.
    test.click(test.workspace_tab("gpui", cx), cx);
    test.open_tab_menu("aigent", cx);
    assert_eq!(test.count_label("Move left", cx), 0);
    test.press("escape", cx);
    choose("shop", "Rename…", cx);
    test.press("cmd-a", cx);
    test.write("Shop", cx);
    test.click("submit-form", cx);
    assert_eq!(
        names(cx),
        "aigent builders phpilot zed-fork Shop gpui chat-scroll"
    );
    choose("zed-fork", "Move right", cx);
    assert_eq!(
        names(cx),
        "aigent builders phpilot Shop zed-fork gpui chat-scroll"
    );
    choose("zed-fork", "Move left", cx);
    choose("Shop", "Remove from the list", cx);
    assert_eq!(test.shown_workspace(cx), "gpui");
    test.click(test.workspace_tab("aigent", cx), cx);
    assert_eq!(
        names(cx),
        "aigent builders phpilot zed-fork gpui chat-scroll"
    );

    let run = |command: &str, cx: &mut TestAppContext| {
        test.run(OpenCommands, cx);
        test.write(command, cx);
        test.press("enter", cx);
    };
    run("move workspace right", cx);
    assert_eq!(
        names(cx),
        "builders aigent phpilot zed-fork gpui chat-scroll"
    );
    run("move workspace left", cx);
    run("add workspace", cx);
    cx.simulate_path_prompt_response(|_| Some(vec!["/code/shop".into()]));
    test.draw(cx);
    run("rename workspace", cx);
    test.press("cmd-a", cx);
    test.write("Shop", cx);
    test.press("enter", cx);
    assert!(names(cx).ends_with("gpui chat-scroll Shop"));
    run("go to workspace", cx);
    test.write("builders", cx);
    test.press("enter", cx);
    assert_eq!(
        test.read(cx, |state| state.workspace.clone().unwrap().name),
        "builders"
    );
    // Claude works in it, which would be lost.
    run("remove workspace", cx);
    assert!(names(cx).contains("builders"));
    test.click("end-threads", cx);
    assert_eq!(names(cx), "aigent phpilot zed-fork gpui chat-scroll Shop");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_tab_of_a_workspace_says_what_its_threads_want(cx: &mut TestAppContext) {
    let test = open("ui-workspace-tabs", 3, cx);
    // What is drawn on the tab, and what a screen reader says.
    let seen = |name: &str, spoken: &str, cx: &mut TestAppContext| {
        let tab = test.workspace_tab(name, cx);
        assert_eq!(test.count_label(spoken, cx), 1, "{spoken}");
        (
            test.count(SharedString::from(format!("line-{tab}")), cx),
            test.count(SharedString::from(format!("spinner-{tab}")), cx),
        )
    };
    assert_eq!(seen("aigent", "aigent, failed", cx), (1, 0));
    assert_eq!(seen("builders", "builders, working", cx), (0, 1));
    assert_eq!(seen("zed-fork", "zed-fork", cx), (0, 0));
    assert_eq!(seen("gpui", "gpui", cx), (0, 0));

    let busy = Conversations::busy(test.world.as_ref());
    let builders = test.workspaces(cx)[1].id.clone();
    let (_, thread) = busy.iter().find(|(of, _)| *of == builders).unwrap();
    let give = |status: ThreadStatus, cx: &mut TestAppContext| {
        let items = long_conversation(2);
        test.world.give_items(&thread.id, items, status).unwrap();
        test.draw(cx);
    };
    give(ThreadStatus::Waiting, cx);
    assert_eq!(seen("builders", "builders, waits for you", cx), (1, 0));
    give(ThreadStatus::Idle, cx);
    assert_eq!(seen("builders", "builders, finished", cx), (1, 0));

    // The selected one has its threads in the row below.
    test.click(test.workspace_tab("aigent", cx), cx);
    assert_eq!(test.shown_workspace(cx), "aigent");
    assert_eq!(seen("aigent", "aigent", cx), (0, 0));
    // One that is selected already is not loaded anew.
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    test.act(cx, WindowState::open_problems);
    test.click(test.workspace_tab("aigent", cx), cx);
    assert_eq!(test.read(cx, |it| it.view.clone()), View::Problems);

    let phpilot = test.workspaces(cx)[2].id.clone();
    test.world.lose_folder(&phpilot, true).unwrap();
    test.draw(cx);
    let spoken = "phpilot, its folder is missing";
    assert_eq!(seen("phpilot", spoken, cx), (0, 0));
    test.world.lose_folder(&phpilot, false).unwrap();
    test.draw(cx);
    assert_eq!(seen("phpilot", "phpilot", cx), (0, 0));

    stop_threads(&test.world);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn keys_go_around_the_workspaces_and_the_threads(cx: &mut TestAppContext) {
    let test = open("ui-steps", 5, cx);
    test.press("cmd-alt-right", cx);
    assert_eq!(test.shown_workspace(cx), "aigent");
    test.press("cmd-alt-left", cx);
    assert_eq!(test.shown_workspace(cx), "chat-scroll");
    test.press("cmd-alt-left", cx);
    assert_eq!(test.shown_workspace(cx), "gpui");
    test.press("cmd-alt-left", cx);
    assert_eq!(test.shown_workspace(cx), "zed-fork");

    // That of a worktree would open its tab.
    let inside = test.thread("commit messages", cx);
    test.click(tab_id("archive-tab", &inside), cx);
    test.click("new-thread", cx);
    test.click("close-thread-panel", cx);
    let tabs = test.read_with(cx, |state, cx| {
        let tabs = state.thread_tabs(cx).into_iter();
        tabs.map(|it| it.id.clone()).collect::<Vec<_>>()
    });
    assert_eq!(tabs.len(), 2);
    let shown = |cx: &TestAppContext| {
        let shown = test.read(cx, |state| state.shown_thread().cloned());
        tabs.iter().position(|it| Some(it) == shown.as_ref())
    };
    // None is open, so it begins at the end that is nearer.
    test.press("cmd-alt-shift-left", cx);
    assert_eq!(shown(cx), Some(1));
    test.press("cmd-alt-shift-right", cx);
    assert_eq!(shown(cx), Some(0));
    test.press("cmd-alt-shift-right", cx);
    test.press("cmd-alt-shift-right", cx);
    assert_eq!(shown(cx), Some(0));

    // Also from the editor, which has none of these keys.
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    test.run(workbench::actions::FocusEditor, cx);
    test.press("cmd-alt-shift-left", cx);
    assert_eq!(shown(cx), Some(1));
    test.press("cmd-alt-right", cx);
    assert_eq!(test.shown_workspace(cx), "gpui");
    stop_threads(&test.world);
    test.expect_rest(cx);

    // With a single one there is nowhere to go.
    for name in ["aigent", "builders", "phpilot", "zed-fork"] {
        let mut others = test.workspaces(cx).into_iter();
        let id = others.find(|it| it.name == name).unwrap().id;
        test.act(cx, |state, cx| state.remove_workspace(id, cx));
    }
    assert!(
        !test
            .commands("next workspace", cx)
            .contains(&"Next Workspace".into())
    );
    test.capture.expect_errors(&[]);
}

/// Who clicks on a tab goes on writing where they were.
#[gpui_kit::test]
fn a_click_on_a_tab_leaves_the_editor_its_focus(cx: &mut TestAppContext) {
    let test = open("ui-tab-focus", 0, cx);
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    test.run(workbench::actions::FocusEditor, cx);
    test.click(test.workspace_tab("aigent", cx), cx);
    test.press("cmd-a", cx);
    assert_ne!(test.selected(cx), "");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_dragged_border_is_kept_for_the_next_start(cx: &mut TestAppContext) {
    let test = open("ui-sizes", 4, cx);
    test.act(cx, window::WindowState::toggle_bottom);
    let thread = test.read_with(cx, |state, cx| state.thread_tabs(cx)[0].id.clone());
    test.act(cx, |state, cx| state.open_thread(thread, cx));
    let left = |cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, _| {
            window.find("thread-panel").bounds()
        })
        .unwrap()
    };
    let before = left(cx);
    cx.update_window(test.window, |_, window, cx| {
        let from = gpui_kit::point(before.left(), before.center().y);
        let to = gpui_kit::point(from.x - px(60.), from.y);
        window.drag(from, to, cx);
    })
    .unwrap();
    test.draw(cx);
    let width: f32 = left(cx).size.width.into();
    assert!(width > f32::from(before.size.width) + 50., "{width}");
    let sizes = test.read(cx, |state| state.panel_sizes);
    assert!(
        (sizes.thread_width.unwrap() - width).abs() < 2.,
        "{sizes:?}"
    );
    assert_eq!(sizes.bottom_height, None);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_window_opens_where_it_was_unless_it_would_not_be_seen(
    cx: &mut TestAppContext,
) {
    // The screen of a test has 1920 × 1080.
    let screen = cx.update(|cx| {
        let display = cx.primary_display().unwrap();
        display.uuid().unwrap().to_string()
    });
    let place = |display: &str, x: f32, width: f32| WindowPlace {
        display: Some(display.into()),
        x,
        y: 40.,
        width,
        height: 700.,
        is_fullscreen: false,
    };
    let opened = |place: Option<WindowPlace>, cx: &mut TestAppContext| {
        let options = cx.update(|cx| workbench::window_options(place.as_ref(), cx));
        let bounds = options.window_bounds.unwrap();
        let size = bounds.get_bounds();
        let numbers = [
            size.origin.x,
            size.origin.y,
            size.size.width,
            size.size.height,
        ];
        (
            numbers.map(f32::from),
            matches!(bounds, WindowBounds::Fullscreen(_)),
        )
    };
    let middle = [460., 190., 1000., 700.];
    for (place, expected) in [
        (None, [240., 90., 1440., 900.]),
        (Some(place(&screen, 100., 1000.)), [100., 40., 1000., 700.]),
        // It may reach over the edge, a part of its top is enough to move it back.
        (
            Some(place(&screen, 1700., 1000.)),
            [1700., 40., 1000., 700.],
        ),
        (Some(place(&screen, 1900., 1000.)), middle),
        (Some(place(&screen, -5000., 1000.)), middle),
        (Some(place("another screen", 100., 1000.)), middle),
        // A size that no user has made.
        (Some(place(&screen, 100., -3.)), [100., 40., 1440., 900.]),
        (Some(place(&screen, -9e9, 9e9)), [0., 190., 1920., 700.]),
    ] {
        assert_eq!(opened(place.clone(), cx), (expected, false), "{place:?}");
    }
    let mut full = place(&screen, 100., 1000.);
    full.is_fullscreen = true;
    assert_eq!(opened(Some(full), cx), ([100., 40., 1000., 700.], true));
}

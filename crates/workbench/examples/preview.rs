//! Draws the pages over the mock world, and a few over real folders, to `target/preview/*.png`,
//! without opening a window.

#![expect(
    clippy::unwrap_used,
    reason = "a tool of a developer, a panic says where it failed"
)]

use std::cell::RefCell;
use std::env;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use project::Store as _;
use workspace::Store as _;

#[path = "../../thread/tests/support/conversations.rs"]
mod conversations;
#[path = "../../thread/tests/support/stand_in.rs"]
mod stand_in;

use conversations::{Said, Stored, uuid};
use db::Database;
use diagnostics::Capture;
use fake_world::FakeWorld;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    Action, AnyWindowHandle, AppContext, Bounds, Context, ElementId, Entity,
    HeadlessAppContext, InputEvent as _, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, SharedString, Size, TaskExt, WindowBounds, WindowOptions, init,
    open_window, platform, px, size,
};
use lsp::Relation;
use page::{Page, Scope};
use plugin::ListSource;
use record::{Owner, Record};
use search::Query;
use serde_json::json;
use stand_in::StandIn;
use terminal::{Program, Programs};
use terminal_view::{SplitTerminalDown, SplitTerminalRight};
use thread::{
    ChatOption, Conversations, Mode, ProfileId, SendMode, ThreadId, ThreadStatus,
    Threads,
};
use transcript::Item;
use window::LocalParts;
use window::{Layout, Panel, Parts, WindowState};
use workbench::Workbench;
use workbench::actions::{
    NewProject, NewWorktree, OpenCommands, OpenPalette, OpenThemes, OpenThreads,
};
use workflow::{Engine as _, WorkflowId};

type Prepare = fn(&mut WindowState, &mut Context<WindowState>);

/// The name of the picture, the index of the workspace and what is done before drawing.
const PAGES: &[(&str, usize, Prepare)] = &[
    ("overview", 0, |_, _| {}),
    ("overview-failed-threads", 2, |_, _| {}),
    ("collapsed", 0, |state, cx| state.toggle_sidebar(cx)),
    ("project", 0, |state, cx| {
        open_project(state, 1, cx);
        open_project_page(state, 1, "task.mdx", cx);
    }),
    // `main` opens these two.
    ("project-menu", 0, |state, cx| open_project(state, 1, cx)),
    ("project-form", 0, |state, cx| open_project(state, 1, cx)),
    // With a thread of its own.
    ("worktree", 5, |state, cx| {
        open_thread(state, ThreadStatus::Idle, cx);
    }),
    // `main` opens these two.
    ("worktree-menu", 0, |_, _| {}),
    ("worktree-form", 4, |_, _| {}),
    ("worktree-question", 5, |state, cx| {
        let workspace = state.workspace.as_ref().map(|it| it.id.clone());
        state.delete_worktree(&workspace.expect("the worktree is open"), cx);
    }),
    ("project-long", 1, |state, cx| open_project(state, 0, cx)),
    ("thread-waiting", 0, |state, cx| {
        open_thread(state, ThreadStatus::Waiting, cx);
    }),
    ("thread-failed", 0, |state, cx| {
        open_thread(state, ThreadStatus::Failed, cx);
    }),
    ("thread-working", 0, |state, cx| {
        let thread = open_thread(state, ThreadStatus::Working, cx);
        // Claude is working, so the message stays in the queue.
        talk(state, cx, |it, cx| {
            it.send(thread, "And add a header".into(), SendMode::AfterTurn, cx)
        })
        .detach();
    }),
    // `main` writes a message and opens the menu.
    ("thread-ways-to-send", 0, |state, cx| {
        open_thread(state, ThreadStatus::Working, cx);
    }),
    ("thread-idle", 0, |state, cx| {
        open_thread(state, ThreadStatus::Idle, cx);
    }),
    // `give_items` puts each kind of item into these.
    ("thread-tools", 0, |state, cx| {
        open_thread(state, ThreadStatus::Idle, cx);
    }),
    ("thread-answer", 0, |state, cx| {
        open_thread(state, ThreadStatus::Idle, cx);
    }),
    ("thread-items", 0, |state, cx| {
        open_thread(state, ThreadStatus::Idle, cx);
    }),
    // With the diff of a call, which is clicked.
    ("thread-edits", 0, |state, cx| {
        open_thread(state, ThreadStatus::Idle, cx);
    }),
    ("thread-new", 0, |state, cx| state.create_thread(cx)),
    // `write_presets` writes them before these are prepared.
    ("presets-thread", 0, |state, cx| state.create_thread(cx)),
    // `show_page_of_settings` opens the page of this one.
    ("presets-settings", 0, |state, cx| state.open_settings(cx)),
    // `main` opens the menu of this one.
    ("profiles-menu", 0, |state, cx| state.create_thread(cx)),
    ("pages", 0, |state, cx| state.open_panel(Panel::Pages, cx)),
    ("settings", 0, |state, cx| state.open_settings(cx)),
    // `show_page_of_settings` opens the page of these.
    ("plugins", 0, |state, cx| state.open_settings(cx)),
    ("plugins-no-folder", 0, |state, cx| state.open_settings(cx)),
    // The colours of the editor, of a diff and of a terminal are those of the theme too.
    ("light-settings", 0, |state, cx| {
        state.preferences().clone().update(cx, |it, cx| {
            it.set("window.theme", Some(json!("light")), cx);
        });
        state.open_settings(cx);
    }),
    ("light-file", 0, |state, cx| {
        state.preferences().clone().update(cx, |it, cx| {
            it.set("window.theme", Some(json!("light")), cx);
        });
        open_thread(state, ThreadStatus::Idle, cx);
        state.open_panel(Panel::FileExplorer, cx);
        state.open_file("crates/mermaid/src/theme.rs".into(), cx);
    }),
    ("light-changes", 0, |state, cx| {
        state.preferences().clone().update(cx, |it, cx| {
            it.set("window.theme", Some(json!("light")), cx);
        });
        state.open_panel(Panel::Changes, cx);
        state.open_all_diffs(cx);
    }),
    ("palette-themes", 0, |_, _| {}),
    ("workflows", 0, |state, cx| {
        state.open_panel(Panel::Workflows, cx);
        state.open_workflow(WorkflowId::new("review"), cx);
    }),
    ("page", 0, |state, cx| {
        open_page(state, "panels/agent.mdx", "Agent", cx);
    }),
    ("page-failed", 0, |state, cx| {
        open_page(state, "release/rollback.mdx", "Rollback", cx);
    }),
    ("explorer", 0, |state, cx| {
        state.open_panel(Panel::FileExplorer, cx);
        state.open_file("docs/projects.md".into(), cx);
        state.open_file("crates/mermaid/src/theme.rs".into(), cx);
    }),
    // `change_file` writes in the file and to the disk, `main` closes the tab of the second one.
    ("file-conflict", 0, |state, cx| {
        state.open_file("docs/projects.md".into(), cx);
        state.open_file(CHANGED.into(), cx);
    }),
    ("file-question", 0, |state, cx| {
        state.open_file(CHANGED.into(), cx);
    }),
    ("search", 0, |state, cx| {
        state.open_panel(Panel::Search, cx);
        let query = Query {
            text: "bridge".into(),
            ..Query::default()
        };
        if let Some(search) = state.search() {
            let contents = search.contents.clone();
            contents.update(cx, |it, cx| it.search(query, cx));
        }
        state.open_file_at("docs/agent-panel.md".into(), 7, cx);
    }),
    ("search-expression", 0, |state, cx| {
        state.open_panel(Panel::Search, cx);
        let query = Query {
            text: "fn (open".into(),
            is_regex: true,
            ..Query::default()
        };
        if let Some(search) = state.search() {
            let contents = search.contents.clone();
            contents.update(cx, |it, cx| it.search(query, cx));
        }
    }),
    ("changes", 0, |state, cx| {
        open_thread(state, ThreadStatus::Waiting, cx);
        state.open_panel(Panel::Changes, cx);
        state.open_diff("docs/agent-panel.md".into(), cx);
    }),
    ("changes-all", 0, |state, cx| {
        state.open_panel(Panel::Changes, cx);
        stage_first(state, cx);
        state.open_all_diffs(cx);
    }),
    ("changes-marks", 0, |state, cx| {
        state.open_panel(Panel::Changes, cx);
        state.open_file("Taskfile.yml".into(), cx);
    }),
    ("changes-question", 0, |state, cx| {
        state.open_panel(Panel::Changes, cx);
        let git = state.git_status(cx).expect("it is loaded");
        let changes = git.changes.clone();
        state.ask_to_throw_away(changes, cx);
    }),
    // The hooks of the repository refuse the commit, see `main`.
    ("changes-refused", 0, |state, cx| {
        state.open_panel(Panel::Changes, cx);
        stage_first(state, cx);
        state.open_diff("Taskfile.yml".into(), cx);
        let git = state.changes().expect("the mock has git").clone();
        git.update(cx, |it, cx| it.commit("Tasks".into(), cx).detach());
    }),
    ("terminal", 0, |state, cx| {
        open_thread(state, ThreadStatus::Idle, cx);
        state.toggle_bottom(cx);
        state.run_task("build".into(), cx);
    }),
    // `split_terminals` puts them next to each other and prints into them.
    ("terminal-splits", 0, |state, cx| state.toggle_bottom(cx)),
    ("terminal-question", 0, |state, cx| state.toggle_bottom(cx)),
    ("thread-with-file", 0, |state, cx| {
        state.open_panel(Panel::FileExplorer, cx);
        state.open_file("docs/projects.md".into(), cx);
        state.open_file("crates/mermaid/src/theme.rs".into(), cx);
        open_thread(state, ThreadStatus::Waiting, cx);
    }),
    ("thread-over-page-and-terminal", 0, |state, cx| {
        open_project_page(state, 0, "task.mdx", cx);
        open_thread(state, ThreadStatus::Failed, cx);
        state.toggle_bottom(cx);
    }),
    // `give_states` makes a workspace in each state.
    ("workspace-tabs", 4, |_, _| {}),
    // The tabs in all states, `finish_unseen` makes the one that "finished unseen".
    ("status-threads", 0, |state, cx| {
        // Fewer tabs, so that all the states fit next to each other.
        for title in ["mdx", "Compare"] {
            let mut threads = state.all_threads(cx).iter();
            let thread = threads.find(|it| it.title.contains(title));
            let thread = thread.expect("the mock world has this thread").id.clone();
            talk(state, cx, |it, cx| it.put_away(thread, true, cx));
        }
        state.create_thread(cx);
    }),
    // The mock tells of the problems with the first file. `main` opens the page.
    ("problems-code", 0, |state, cx| {
        state.open_file(CHANGED.into(), cx);
    }),
    // `find_references` asks for them.
    ("references", 0, |state, cx| {
        state.open_file(CHANGED.into(), cx);
    }),
    ("palette-symbols", 0, |state, cx| {
        state.open_file(CHANGED.into(), cx);
    }),
    // An action of the window opens the palette, see `main`.
    ("palette", 0, |_, _| {}),
    ("palette-commands", 0, |_, _| {}),
    ("palette-threads", 0, |_, _| {}),
    // `query_of` is written into these.
    ("palette-files", 0, |_, _| {}),
    ("palette-text", 0, |_, _| {}),
    ("workflow", 0, |state, cx| {
        state.open_workflow(WorkflowId::new("review"), cx);
    }),
    ("workflow-failed", 1, |state, cx| {
        let runs = state.runs(cx).expect("the mock runs workflows");
        let run = runs.items()[0].id.clone();
        state.open_run(run, cx);
    }),
    // `show_workflow` saves the workflow of these and clicks in them.
    ("workflow-editor-new", 0, |state, cx| state.new_workflow(cx)),
    ("workflow-editor-agent", 0, |_, _| {}),
    ("workflow-editor-fetch", 0, |_, _| {}),
    ("workflow-start", 0, |_, _| {}),
    ("workflow-start-page", 0, |_, _| {}),
    ("workflow-running", 0, |_, _| {}),
    ("workflow-step", 0, |_, _| {}),
    ("workflow-question", 0, |_, _| {}),
];

/// Changes the threads as their view does.
fn talk<R>(
    state: &WindowState,
    cx: &mut Context<WindowState>,
    change: impl FnOnce(&mut Threads, &mut Context<Threads>) -> R,
) -> R {
    let threads = state.threads().expect("there is a Claude").clone();
    threads.update(cx, change)
}

/// Saves a workflow of two steps and shows it as the name says.
fn show_workflow(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<WindowState>,
    world: &FakeWorld,
    name: &str,
) {
    cx.run_until_parked();
    let act =
        |cx: &mut HeadlessAppContext,
         act: &dyn Fn(&mut WindowState, &mut Context<WindowState>)| {
            cx.update(|cx| state.update(cx, |state, cx| act(state, cx)));
            cx.run_until_parked();
            // The pause before the check.
            cx.advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
        };
    let click = |cx: &mut HeadlessAppContext, id: ElementId| {
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.click(id, cx);
        })
        .expect("the window is still open");
        cx.run_until_parked();
    };
    let workspace = cx.update(|cx| state.read(cx).workspace.clone());
    let workspace = workspace.expect("a workspace is selected").id;
    let definition = json!({ "name": "Issue review", "input": "issue_ref",
        "description": "Finds what is not clear in an issue", "steps": [
        { "id": "issue", "brick": "fetch", "from": ["run"], "input": "issue_ref",
            "output": "issue", "description": "Loads the issue", "settings": {
                "url": "https://gitlab.example.com/api/v4/projects/1/issues/{{number}}",
                "headers": { "PRIVATE-TOKEN": { "variable": "GITLAB_TOKEN" } },
                "pick": { "title": { "path": "$.title" }, "text": { "path": "$.description" },
                    "labels": { "path": "$.labels[*]", "all": true } } } },
        { "id": "analysis", "brick": "agent", "from": ["issue"], "input": "issue",
            "output": "findings", "record": { "key": "title" }, "settings": {
                "instructions": "Find the places by which nobody could begin to work.",
                "context": [{ "page": "testing.mdx", "section": "writing" },
                    { "page": "projects/Remove ACP/findings.mdx" }],
                "model": "sonnet", "effort": "medium", "max_cost_usd": 0.5 } }
    ] });
    let id = world
        .save(&workspace, None, &definition)
        .expect("the workflow is right");
    act(cx, &|state, cx| {
        let workflows = state.workflows().expect("the mock runs them").clone();
        let workspace = workspace.clone();
        workflows.update(cx, |it, cx| it.show(Some(workspace), cx));
    });
    match name {
        "workflow-editor-agent" => {
            act(cx, &|state, cx| state.edit_workflow(id.clone(), cx));
            click(cx, ("step", 1usize).into());
        }
        "workflow-editor-fetch" => {
            act(cx, &|state, cx| state.edit_workflow(id.clone(), cx));
            click(cx, ("step", 0usize).into());
        }
        "workflow-start" => {
            act(cx, &|state, cx| state.ask_to_start(id.clone(), cx));
        }
        "workflow-start-page" => {
            let definition = json!({ "name": "Code review", "input": "asked",
                "description": "Reads the changes and says what does not fit the page",
                "steps": [{ "id": "review", "brick": "agent", "from": ["run"],
                    "input": "asked", "output": "findings", "settings": {
                        "instructions": "Find what is not as the page wants it.",
                        "model": "opus", "folder": true, "tools": ["Read", "Bash"] } }] });
            let id = world.save(&workspace, None, &definition);
            let id = id.expect("the workflow is right");
            act(cx, &|state, cx| {
                let workflows =
                    state.workflows().expect("the mock runs them").clone();
                workflows.update(cx, |it, cx| it.show(Some(workspace.clone()), cx));
            });
            act(cx, &|state, cx| state.ask_to_start(id.clone(), cx));
            click(cx, SharedString::from("start/page").into());
        }
        _ => {
            act(cx, &|state, cx| {
                state.open_workflow(id.clone(), cx);
                let input = Some(json!({ "number": 5 }));
                let run = state.start_run(id.clone(), input, 1.0, cx);
                run.expect("the mock runs them").detach();
            });
            world.skip(Duration::from_secs(3));
            act(cx, &|_, _| {});
            if name == "workflow-step" {
                world.skip(Duration::from_secs(60));
                act(cx, &|_, _| {});
                click(cx, ("node", 1usize).into());
            }
            if name == "workflow-question" {
                for (_, thread) in Conversations::busy(world) {
                    Conversations::stop(world, &thread.id).expect("it works");
                }
                act(cx, &|state, cx| {
                    state.close_window(cx);
                });
            }
        }
    }
}

fn stage_first(state: &mut WindowState, cx: &mut Context<WindowState>) {
    let git = state.git_status(cx).expect("it is loaded");
    let change = git.changes[0].clone();
    let changes = state.changes().expect("the mock has git").clone();
    changes.update(cx, |it, cx| it.set_staged(&[change], true, cx));
}

fn open_project(
    state: &mut WindowState,
    index: usize,
    cx: &mut Context<WindowState>,
) {
    let project = state.projects(cx).items()[index].id.clone();
    state.show_project(project, cx);
}

fn open_project_page(
    state: &mut WindowState,
    index: usize,
    id: &str,
    cx: &mut Context<WindowState>,
) {
    let project = state.projects(cx).items()[index].id.clone();
    let page = Page {
        id: id.into(),
        title: id.trim_end_matches(".mdx").into(),
        icon: None,
        is_folder: false,
    };
    state.open_page(Scope::Project(project), page, cx);
}

fn open_thread(
    state: &mut WindowState,
    status: ThreadStatus,
    cx: &mut Context<WindowState>,
) -> ThreadId {
    let mut threads = state.all_threads(cx).iter();
    let thread = threads.find(|it| it.status == status);
    let thread = thread.expect("the mock world has each status").id.clone();
    state.open_thread(thread.clone(), cx);
    thread
}

fn open_page(
    state: &mut WindowState,
    id: &str,
    title: &str,
    cx: &mut Context<WindowState>,
) {
    let workspace = state.workspace.as_ref().expect("a workspace is selected");
    let scope = Scope::Workspace(workspace.id.clone());
    let page = Page {
        id: id.into(),
        title: title.into(),
        icon: None,
        is_folder: false,
    };
    state.open_panel(Panel::Pages, cx);
    state.open_page(scope, page, cx);
}

/// A new thread gets a message, the user opens another one and the time moves: the first finishes
/// unseen and its tab gets the green mark.
fn finish_unseen(
    cx: &mut HeadlessAppContext,
    state: &Entity<WindowState>,
    world: &FakeWorld,
) {
    cx.run_until_parked();
    cx.update(|cx| {
        state.update(cx, |state, cx| {
            let new = state
                .selected_thread
                .clone()
                .expect("the new thread is open");
            talk(state, cx, |it, cx| {
                it.send(
                    new,
                    "Write the release notes".into(),
                    SendMode::AfterTurn,
                    cx,
                )
            })
            .detach();
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        state.update(cx, |state, cx| {
            open_thread(state, ThreadStatus::Waiting, cx);
        });
    });
    cx.run_until_parked();
    world.skip(Duration::from_secs(60));
    cx.advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    cx.update(|cx| state.update(cx, window::WindowState::close_thread_panel));
    // The notification would cover the tabs.
    cx.run_until_parked();
    cx.advance_clock(Duration::from_secs(10));
}

/// A thread fails in the first workspace, one waits in the second, the folder of the third is missing, in the
/// fourth one has finished unseen, and in a new one Claude works.
fn give_states(
    cx: &mut HeadlessAppContext,
    state: &Entity<WindowState>,
    world: &FakeWorld,
) {
    cx.run_until_parked();
    workspace::Store::add(world, "/code/shop".as_ref())
        .expect("the folder is not a workspace yet");
    let all = workspace::Store::list(world).expect("the mock world has a list");
    world
        .lose_folder(&all[2].id, true)
        .expect("the mock world has this workspace");
    for (index, statuses) in [
        (1, &[ThreadStatus::Waiting][..]),
        (3, &[ThreadStatus::Working, ThreadStatus::Idle]),
        (5, &[ThreadStatus::Working]),
    ] {
        let profile = ProfileId::new("main");
        let thread = Conversations::add(world, &all[index].id, &profile, None)
            .expect("a thread can be made in any workspace");
        for status in statuses {
            world
                .give_items(&thread.id, Vec::new(), *status)
                .expect("the thread was just made");
        }
    }
    cx.run_until_parked();
    cx.update(|cx| {
        state.update(cx, |state, cx| {
            open_thread(state, ThreadStatus::Idle, cx);
        });
    });
    // The notifications would cover the tabs.
    cx.run_until_parked();
    cx.advance_clock(Duration::from_secs(10));
}

/// The items in the picture of this name, and what is clicked in it.
fn items_of(name: &str) -> Option<(Vec<Arc<Item>>, &'static [&'static str])> {
    let (range, clicks): (Range<usize>, &[&str]) = match name {
        "thread-edits" => {
            return Some((fake_world::edited_turn(), &["tool-edit-total"]));
        }
        "thread-tools" => (
            0..7,
            &[
                "subagent-subagent",
                "tool-inside-tool",
                "thinking-thinking",
                "tool-tool-ticket",
            ],
        ),
        "thread-answer" => (7..9, &[]),
        "thread-items" => (0..19, &[]),
        _ => return None,
    };
    Some((fake_world::every_item()[range].to_vec(), clicks))
}

fn give_items(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<WindowState>,
    world: &FakeWorld,
    (items, clicks): (Vec<Arc<Item>>, &[&'static str]),
) {
    let thread = cx.update(|cx| state.read(cx).selected_thread.clone());
    let thread = thread.expect("the thread is open");
    // The last turn of a waiting thread is not folded.
    world
        .give_items(&thread, items, ThreadStatus::Waiting)
        .expect("the thread exists");
    cx.advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    for id in clicks {
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.click(*id, cx);
        })
        .expect("the window is still open");
        cx.run_until_parked();
    }
}

/// Clicks on what has this label.
fn click_label(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    label: &str,
    button: MouseButton,
) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.draw(cx).clear(cx);
        let position = window.find_by_label(label).bounds().center();
        let down = MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        };
        let up = MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(up.to_platform_input(), cx);
    })
    .expect("the window is still open");
}

const PRESETS: &str = r#"
[claude]
default_preset = "Daily"

[[claude.profiles]]
name       = "Ultra"
config_dir = "~/.claude"

[[claude.profiles]]
name           = "Work"
config_dir     = "~/.claude-work"
default_preset = "Plan"
presets        = ["Plan", "Quick questions"]

[[claude.presets]]
name   = "Daily"
model  = "opus"
effort = "medium"
mode   = "acceptEdits"
system = "Be brief."

[[claude.presets]]
name = "Plan"
mode = "plan"

[[claude.presets]]
name  = "Quick questions"
model = "haiku"
mode  = "default"

[[claude.presets]]
name   = "Deep"
model  = "fable"
effort = "max"
"#;

/// The file that both the user and another program change.
const CHANGED: &str = "crates/mermaid/src/theme.rs";

fn change_file(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<WindowState>,
    world: &FakeWorld,
) {
    cx.run_until_parked();
    let cwd = cx.update_window(window, |_, window, cx| {
        let state = state.read(cx);
        let file = state.active_file(cx).expect("its tab is selected");
        let document = file.document.ready().expect("it is loaded").clone();
        let cwd = state.cwd().expect("a workspace is selected");
        let editor =
            document.update(cx, |document, cx| document.editor(window, cx, |it| it));
        editor.update(cx, |editor, cx| editor.insert("// Mine\n", window, cx));
        cwd
    });
    let cwd = cwd.expect("the window is still open");
    world.write_file(&cwd, CHANGED, Some("// Theirs\n"));
    cx.run_until_parked();
}

/// Asks for the references to the type in the fifteenth line, which another file has too.
fn find_references(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<WindowState>,
    world: &FakeWorld,
) {
    let draw = |cx: &mut HeadlessAppContext| {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .expect("the window is still open");
        cx.run_until_parked();
    };
    let text = "use crate::theme::ThemeSelection;\n\npub fn render(selection: &ThemeSelection) {\n    selection.apply();\n}\n";
    let cwd = cx.update(|cx| state.read(cx).cwd());
    let cwd = cwd.expect("a workspace is selected");
    world.write_file(&cwd, "crates/mermaid/src/render.rs", Some(text));
    draw(cx);
    let column = cx.update(|cx| {
        let file = state.read(cx).active_file(cx).expect("its tab is selected");
        let document = file.document.ready().expect("it is loaded");
        let text = document.read(cx).text();
        let line = text.lines().nth(14).expect("it has more lines");
        line.find("ThemeSelection").expect("the type is there") + 1
    });
    cx.update(|cx| state.update(cx, |it, cx| it.go_to_line(15, column, cx)));
    draw(cx);
    cx.update(|cx| {
        state.update(cx, |it, cx| it.find_related(Relation::References, cx));
    });
    draw(cx);
}

/// The names of the pictures over a real folder, what is done before drawing and how the folder is.
const REAL: &[(&str, Folder, Prepare)] = &[
    ("real-no-workspace", Folder::None, |_, _| {}),
    ("real-overview", Folder::There, |_, _| {}),
    ("real-missing", Folder::Gone, |_, _| {}),
    ("real-explorer", Folder::There, |state, cx| {
        state.open_panel(Panel::FileExplorer, cx);
        state.open_file("src/main.rs".into(), cx);
    }),
    // The pages that Aigent brings, over a few records, and one of a project.
    ("real-page-workspace", Folder::Pages, |state, cx| {
        open_page(state, "workspace.mdx", "Workspace", cx);
    }),
    ("real-page-records", Folder::Pages, |state, cx| {
        open_page(state, "decisions.mdx", "Decisions", cx);
    }),
    ("real-page-project", Folder::Pages, |state, cx| {
        open_project(state, 0, cx);
        open_project_page(state, 0, "summary.mdx", cx);
    }),
    // Its shell is an editor over the whole screen, see `real_parts`.
    ("real-terminal-vim", Folder::There, |state, cx| {
        state.toggle_bottom(cx);
    }),
    // An action of the window opens the palette, see `palette_of`.
    ("real-palette-commands", Folder::There, |_, _| {}),
    (
        "real-thread-asks",
        Folder::Claude(PERMISSIONS),
        open_first_thread,
    ),
    ("real-thread-edit", Folder::Claude(EDIT), open_first_thread),
    (
        "real-thread-questions",
        Folder::Claude(QUESTIONS),
        open_first_thread,
    ),
    ("real-thread-plan", Folder::Claude(PLAN), open_first_thread),
    (
        "real-thread-queue",
        Folder::Claude(PERMISSIONS),
        |state, cx| {
            open_first_thread(state, cx);
            let thread = state.selected_thread.clone().expect("it is open");
            for (text, mode) in [
                ("Keep the names of the files", SendMode::Now),
                ("Then write the release notes", SendMode::AfterTurn),
                ("And run all the tests", SendMode::WhenDone),
                ("And say what has failed", SendMode::WhenDone),
            ] {
                talk(state, cx, |it, cx| {
                    it.send(thread.clone(), text.into(), mode, cx)
                })
                .detach();
            }
            // It holds in the picture that Claude changes files without a question.
            let mode = ChatOption::Mode(Mode::AcceptEdits);
            talk(state, cx, |it, cx| it.choose(thread, mode, cx));
        },
    ),
    // The question before the end of the window.
    ("real-close", Folder::Claude(PERMISSIONS), |state, cx| {
        open_first_thread(state, cx);
        state.close_window(cx);
    }),
    (
        "real-thread-broken",
        Folder::BrokenClaude,
        open_first_thread,
    ),
];

/// What Claude asks about in the pictures: more permissions at once, one of them for good, ...
const PERMISSIONS: &str = r#"[
    { "tool_name": "Bash", "agent_id": "a1",
      "input": { "command": "cargo test --package invoices -- --include-ignored > /tmp/out.txt", "description": "Run all the tests" },
      "blocked_path": "/tmp/out.txt",
      "permission_suggestions": [
        { "type": "addRules", "behavior": "allow", "destination": "localSettings",
          "rules": [{ "toolName": "Bash", "ruleContent": "cargo test *" }] },
        { "type": "addDirectories", "destination": "session", "directories": ["/tmp"] }
      ] },
    { "tool_name": "Edit", "input": { "file_path": "src/total.rs", "old_string": "a", "new_string": "b" } }
]"#;

/// ... an edit, ...
const EDIT: &str = r#"[
    { "tool_name": "Edit", "input": { "file_path": "src/total.rs", "old_string": "    items.iter().sum()", "new_string": "    // Each item counts.\n    items.iter().copied().sum()" } }
]"#;

/// ... questions, ...
const QUESTIONS: &str = r#"[
    { "tool_name": "AskUserQuestion", "input": { "questions": [
        { "question": "How should the total be rounded?", "header": "Rounding", "multiSelect": false,
          "options": [
            { "label": "To cents (Recommended)", "description": "As the law says for invoices" },
            { "label": "Not at all", "description": "The last digits stay in the export", "preview": "12.3456" }
          ] },
        { "question": "Which exports change?", "header": "Exports", "multiSelect": true,
          "options": [{ "label": "PDF", "description": "" }, { "label": "CSV", "description": "" }] }
    ] } }
]"#;

/// ... and a plan.
const PLAN: &str = r##"[
    { "tool_name": "ExitPlanMode", "input": { "plan": "# The total of an invoice\n\nThe last item is left out.\n\n1. **Test** that fails because of it, in `src/total.rs`.\n2. Fix the range of the sum.\n3. Run `cargo test`.\n\n| File | Change |\n|---|---|\n| `src/total.rs` | the range |\n| `README.md` | an example |\n" } }
]"##;

fn open_first_thread(state: &mut WindowState, cx: &mut Context<WindowState>) {
    let thread = state.all_threads(cx).first();
    let thread = thread.expect("`real_parts` has made it").id.clone();
    state.open_thread(thread, cx);
}

/// The folder of the only workspace.
#[derive(Clone, Copy)]
enum Folder {
    /// There is no workspace.
    None,
    There,
    Gone,
    /// With templates of pages, records and a project.
    Pages,
    /// With a thread where Claude, played by `StandInClaude`, asks about these.
    Claude(&'static str),
    /// With a stored thread whose Claude cannot start.
    BrokenClaude,
}

/// The real world with a home folder and a workspace in `folder`.
fn real_parts(name: &str, folder: &Path, kind: &Folder) -> LocalParts {
    let store = Database::open(&folder.join(format!("{name}.db")));
    let store = store.expect("a new database opens");
    let world = LocalParts::new(store);
    if matches!(kind, Folder::None) {
        return world;
    }
    let cwd = folder.join(name).join("invoices");
    let files = [
        ("README.md", "# Invoices\n"),
        ("docs/intro.md", "# Intro\n"),
        (
            "src/main.rs",
            "fn main() {\n    println!(\"Hello, world!\");\n}\n",
        ),
        (
            "src/total.rs",
            "pub fn total(items: &[u64]) -> u64 {\n    items.iter().sum()\n}\n",
        ),
    ];
    for (path, text) in files {
        let path = cwd.join(path);
        let parent = path.parent().expect("a file is in a folder");
        fs::create_dir_all(parent).expect("the temporary folder can be written");
        fs::write(path, text).expect("the temporary folder can be written");
    }
    git2::Repository::init(&cwd).expect("a repository can be made");
    world.workspaces().add(&cwd).expect("the folder is new");
    match kind {
        Folder::Gone => {
            fs::remove_dir_all(&cwd).expect("the folder was made above");
            world
        }
        Folder::Claude(_) | Folder::BrokenClaude => {
            with_claude(world, &folder.join(name), kind)
        }
        Folder::Pages => with_pages(world, &folder.join(name)),
        Folder::There => world.with_programs(vim()),
        Folder::None => world,
    }
}

/// A page of a project with each component, a diagram and a formula.
const SUMMARY: &str = r#"---
title: Summary
icon: clipboard-list
---

What is known of **<Value query="select name from projects where id = :project" />**.
More is in [the workspace](../workspace.mdx) and in [the total](src/total.rs:1).

<Section title="Decided">
  <Table query="select day as [Day], title as [Decision], reason as [Why]
                from decision where project = :project order by day" />
  <List ordered query="select title, day from decision where project = :project" />
</Section>

<Details title="How the total is counted" open>
  The total is $$\sum_{i=1}^{n} p_i q_i$$ without tax.

  ```mermaid
  flowchart LR
    Items --> Total --> Export
  ```
</Details>

<Details title="Closed">Not in sight.</Details>

<Table query="select prise from decision" />
"#;

fn with_pages(world: LocalParts, folder: &Path) -> LocalParts {
    let folders = page::Folders {
        pages: folder.join("pages"),
        of_projects: "projects".into(),
        schemas: folder.join("schema"),
    };
    fs::create_dir_all(folders.pages.join("projects"))
        .expect("the temporary folder can be written");
    fs::create_dir_all(&folders.schemas)
        .expect("the temporary folder can be written");
    // Aigent itself adds them only where there is no page yet.
    for (path, text) in [
        ("pages/projects/summary.mdx", SUMMARY),
        (
            "pages/workspace.mdx",
            include_str!("../../../defaults/pages/workspace.mdx"),
        ),
        (
            "pages/decisions.mdx",
            include_str!("../../../defaults/pages/decisions.mdx"),
        ),
        (
            "schema/decision.json",
            include_str!("../../../defaults/schema/decision.json"),
        ),
    ] {
        fs::write(folder.join(path), text)
            .expect("the temporary folder can be written");
    }
    let world = world.with_pages(folders).expect("a thread can start");
    let workspace = world.workspaces().list().expect("it was added").remove(0);
    let project = |name: &str, description: &str| {
        world
            .projects()
            .add(&workspace.cwd, name, description)
            .expect("the name is new")
            .id
    };
    let export = project("Export", "Invoices as PDF and CSV");
    let old = project("Old totals", "They were rounded twice");
    world
        .projects()
        .set_archived(&old, true)
        .expect("the project was made");
    // It waits until the schemas are read.
    let scope = Scope::Workspace(workspace.id.clone());
    let pages = world.pages().expect("they were added");
    page::Source::folder(pages.as_ref(), &scope, "").expect("the pages can be read");
    let decision =
        |project: Option<&project::ProjectId>, day: &str, title: &str| Record {
            kind: "decision".into(),
            owner: Owner {
                workspace: workspace.id.clone(),
                project: project.cloned(),
            },
            key: None,
            data: json!({
                "title": title,
                "reason": "The law says so, and the other way was slower.",
                "day": day,
            }),
            run: None,
        };
    let mut replaced = decision(None, "2026-10-01", "Totals are rounded twice");
    replaced.data["replaced_by"] = "Totals are rounded to cents".into();
    let records = vec![
        decision(None, "2026-12-01", "Totals are rounded to cents"),
        decision(None, "2026-11-15", "Exports keep the order of the items"),
        replaced,
        decision(Some(&export), "2026-12-05", "PDF before CSV"),
        decision(Some(&export), "2026-12-07", "One file for each invoice"),
    ];
    let written = world.records().write(records);
    written.expect("they fit the schema");
    world
}

/// Without the files of the user.
fn vim() -> Programs {
    let arguments = [
        "-u",
        "NONE",
        "-i",
        "NONE",
        "-n",
        "--cmd",
        "set shm=aFI",
        "-c",
        "syntax on",
        "-c",
        "set nu ls=2 ru",
        "-c",
        "vsplit src/total.rs",
        "src/main.rs",
    ];
    Programs {
        shell: Program {
            path: "/usr/bin/vim".into(),
            arguments: arguments.map(String::from).to_vec(),
        },
        ..Programs::of_user()
    }
}

/// All the colours and shapes of text that a terminal has.
fn sample() -> String {
    let mut text = String::from("\x1b[2J\x1b[H");
    for row in ["", "1;", "2;", "7;"] {
        for color in (30..38).chain(90..98) {
            write!(text, "\x1b[{row}{color}m {color} \x1b[0m").expect("a String");
        }
        text += "\r\n";
    }
    for index in 16..=255 {
        write!(text, "\x1b[48;5;{index}m \x1b[0m").expect("a String");
        if index % 60 == 15 {
            text += "\r\n";
        }
    }
    text += "\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \
             \x1b[4:3;58;5;196mwavy\x1b[0m \x1b[9mstruck\x1b[0m -> != ===\r\n\
             ┌──────┬──────┐  příliš žluťoučký kůň\r\n\
             │ 漢字 │ ok ✓ │  e\u{301} ö ⌘ →\r\n\
             └──────┴──────┘  🙂 done\r\n$ ";
    text
}

/// The emulators of the terminals are on threads of their own, this takes what they have done.
fn settle_terminals(cx: &mut HeadlessAppContext, state: &Entity<WindowState>) {
    cx.update(|cx| {
        let terminals = state.read(cx).terminals().map(|it| it.read(cx).all());
        let open = terminals.unwrap_or_default().iter();
        let open: Vec<_> = open.map(|it| it.terminal.clone()).collect();
        for terminal in open {
            terminal.update(cx, terminal::Terminal::settle);
        }
    });
}

fn split_terminals(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    world: &FakeWorld,
) {
    let draw = |cx: &mut HeadlessAppContext| {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .expect("the window is still open");
        cx.run_until_parked();
    };
    draw(cx);
    let splits: [Box<dyn Action>; 2] =
        [Box::new(SplitTerminalRight), Box::new(SplitTerminalDown)];
    for split in splits {
        cx.update_window(window, |_, window, cx| window.dispatch_action(split, cx))
            .expect("the window is still open");
        draw(cx);
    }
    world.terminals()[0].print(&sample());
    cx.run_until_parked();
}

/// Gives the only workspace of the world a thread.
fn with_claude(world: LocalParts, folder: &Path, kind: &Folder) -> LocalParts {
    let stored = Stored::new(folder.join("claude"));
    let mut settings = StandIn::new(folder.join("bin")).settings(stored.folder());
    if matches!(kind, Folder::BrokenClaude) {
        settings.program = Some(folder.join("claude-of-yesterday"));
        let cwd = folder.join("invoices").canonicalize();
        let said = [
            Said::User("Why is the total wrong?"),
            Said::Claude("It leaves out the last item, see `src/total.rs`."),
        ];
        let cwd = cwd.expect("the folder was made");
        stored.store(&cwd, &uuid(1), &said, Duration::ZERO);
        return world.with_claude(settings).expect("it has a profile");
    }
    let world = world.with_claude(settings).expect("it has a profile");
    let workspaces = world.workspaces().list().expect("it was added");
    let talks = world.conversations().expect("it has a profile");
    let thread = talks
        .add(&workspaces[0].id, &ProfileId::new("main"), None)
        .expect("a thread can be made")
        .id;
    let ask = |text: &str, wanted: ThreadStatus| {
        talks
            .send(&thread, text, SendMode::AfterTurn)
            .expect("Claude starts");
        for _ in 0..1000 {
            let detail = talks.read(&thread).expect("it was made");
            if detail.thread.status == wanted {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("Claude did not answer to {text}");
    };
    ask(
        "echo The total leaves out the last item.",
        ThreadStatus::Idle,
    );
    if let Folder::Claude(requests) = kind {
        ask(&format!("ask {requests}"), ThreadStatus::Waiting);
    }
    world
}

/// The palette that is open on the page.
fn palette_of(name: &str) -> Option<Box<dyn Action>> {
    match name {
        "palette" | "palette-files" | "palette-text" | "palette-symbols" => {
            Some(Box::new(OpenPalette))
        }
        "palette-commands" | "real-palette-commands" => Some(Box::new(OpenCommands)),
        "palette-threads" => Some(Box::new(OpenThreads)),
        "palette-themes" => Some(Box::new(OpenThemes)),
        "worktree-form" => Some(Box::new(NewWorktree)),
        "project-form" => Some(Box::new(NewProject)),
        _ => None,
    }
}

/// What is written into the palette.
fn query_of(name: &str) -> &'static str {
    match name {
        "palette-files" => "mermaid rs:12",
        "palette-text" => "#bridge",
        "palette-symbols" => "=",
        _ => "",
    }
}

/// The size of the window, `900x600` as the second argument.
fn window_size() -> Size<Pixels> {
    let asked = env::args().nth(2);
    let asked = asked.as_deref().and_then(|it| it.split_once('x'));
    let (width, height) = asked.unwrap_or(("1440", "900"));
    size(px(width.parse().unwrap()), px(height.parse().unwrap()))
}

/// How many times larger the letters are, the third argument.
fn window_zoom() -> Option<f64> {
    env::args().nth(3).map(|it| it.parse().unwrap())
}

fn open(
    cx: &mut HeadlessAppContext,
    capture: &Capture,
    parts: Parts,
) -> (AnyWindowHandle, Entity<WindowState>) {
    let (wide, zoom) = (window_size(), window_zoom());
    let opened = Rc::new(RefCell::new(None));
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: wide,
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: false,
            show: false,
            ..Default::default()
        };
        let diagnostics = capture.diagnostics.clone();
        let window = open_window(options, cx, {
            let opened = opened.clone();
            move |window, cx| {
                let layout = Layout::default();
                let state =
                    cx.new(|cx| WindowState::new(parts, diagnostics, layout, cx));
                if let Some(zoom) = zoom {
                    let preferences = state.read(cx).preferences().clone();
                    preferences.update(cx, |it, cx| {
                        it.set("window.zoom", Some(json!(zoom)), cx);
                    });
                }
                *opened.borrow_mut() = Some((window.window_handle(), state.clone()));
                cx.new(|cx| Workbench::new(state, window, cx))
            }
        });
        window.detach_and_log_err(cx);
    });
    cx.run_until_parked();
    opened.borrow().clone().expect("the window is open")
}

/// Draws the window to the file, closes it and prints what went wrong meanwhile.
fn save(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<WindowState>,
    capture: &Capture,
    file: &Path,
    name: &str,
) {
    if let Some(action) = palette_of(name) {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(action, cx);
        })
        .expect("the window is still open");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.input(query_of(name), cx);
        })
        .expect("the window is still open");
    }
    // The animations and the tree need a few frames.
    for _ in 0..3 {
        cx.run_until_parked();
        settle_terminals(cx, state);
        cx.advance_clock(Duration::from_millis(400));
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window is still open");
    }
    cx.capture_screenshot(window)
        .and_then(|image| Ok(image.save(file)?))
        .expect("the page can be rendered");
    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("the window is still open");
    for problem in capture.diagnostics.problems() {
        println!("  {}", problem.summary());
    }
    println!("{}", file.display());
}

/// Draws only the pages whose name contains the first argument, without it all of them. The next two are
/// the size of the window and the zoom, such a picture is in a folder of its own.
#[expect(
    clippy::too_many_lines,
    reason = "it is a table of the pictures that the preview makes"
)]
fn main() {
    let folder =
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/preview"));
    let of_size: Vec<_> = env::args().skip(2).collect();
    let folder = folder.join(of_size.join("-"));
    fs::create_dir_all(&folder).expect("the folder for previews can be written");
    let folder = folder.canonicalize().expect("the folder was made");
    let wanted = env::args().nth(1).unwrap_or_default();

    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(ui::Assets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        init(cx);
        ui::init(cx);
        workbench::init(cx);
        cx.set_reduce_motion(true);
    });

    let problems = (
        "problems",
        2,
        (|state, cx| state.open_problems(cx)) as Prepare,
    );
    for (name, workspace, prepare) in PAGES.iter().copied().chain([problems]) {
        if !name.contains(&wanted) {
            continue;
        }
        let capture = diagnostics::capture(&format!("preview-{name}"));
        let world = Arc::new(FakeWorld::new(Duration::ZERO));
        let (window, state) = open(&mut cx, &capture, world.parts());
        if workspace > 0 {
            cx.update(|cx| {
                state.update(cx, |state, cx| {
                    let workspace = state.workspaces(cx).items()[workspace].clone();
                    state.select_workspace(workspace, cx);
                });
            });
            cx.run_until_parked();
        }
        if name == "plugins-no-folder" {
            world.plugins().set_source(ListSource::NoFolder);
        }
        if name == "changes-refused" {
            world.refuse_next_commit(
                "running 12 tests\ntest total ... FAILED\nerror: 1 of 12 tests failed",
            );
        }
        if name.starts_with("presets") || name == "profiles-menu" {
            world.write_settings(PRESETS);
            cx.run_until_parked();
        }
        cx.update(|cx| state.update(cx, prepare));
        if name == "presets-settings" {
            click_label(&mut cx, window, "Claude Code", MouseButton::Left);
        }
        if name.starts_with("plugins") {
            click_label(&mut cx, window, "Plugins", MouseButton::Left);
        }
        if name == "workspace-tabs" {
            give_states(&mut cx, &state, &world);
        }
        if name == "status-threads" {
            finish_unseen(&mut cx, &state, &world);
        }
        if name == "terminal-splits" {
            split_terminals(&mut cx, window, &world);
        }
        if name == "terminal-question" {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .expect("the window is still open");
            cx.run_until_parked();
            cx.update(|cx| {
                state.update(cx, |state, cx| {
                    let id = state.selected_terminal(cx).expect("the panel has one");
                    let terminals = state.terminals().expect("it has shells");
                    let open = terminals.read(cx).find(id).expect("it is open");
                    let terminal = open.terminal.clone();
                    terminal.update(cx, |it, cx| {
                        it.write("sleep 60\r");
                        it.settle(cx);
                    });
                    state.close_terminal(id, cx);
                });
            });
        }
        if name == "thread-ways-to-send" {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.input("And add a header", cx);
                window.draw(cx).clear(cx);
                window.click("ways-to-send", cx);
            })
            .expect("the window is still open");
        }
        if name == "project-menu" {
            let project = "Mermaid diagrams in the chat";
            click_label(&mut cx, window, project, MouseButton::Right);
        }
        if name == "profiles-menu" {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.click("new-thread", cx);
            })
            .expect("the window is still open");
        }
        if name == "worktree-menu" {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.click("add-workspace", cx);
            })
            .expect("the window is still open");
        }
        if let Some(items) = items_of(name) {
            give_items(&mut cx, window, &state, &world, items);
        }
        let is_shown = [
            "workflow",
            "workflows",
            "workflow-failed",
            "workflow-editor-new",
        ];
        if name.starts_with("workflow") && !is_shown.contains(&name) {
            show_workflow(&mut cx, window, &state, &world, name);
        }
        if name == "problems-code" {
            cx.run_until_parked();
            cx.update(|cx| state.update(cx, window::WindowState::open_problems));
        }
        if name == "references" {
            find_references(&mut cx, window, &state, &world);
        }
        if name.starts_with("file-") {
            change_file(&mut cx, window, &state, &world);
        }
        if name == "file-question" {
            cx.update(|cx| state.update(cx, |state, cx| state.close_tab(0, cx)));
        }
        let file = folder.join(format!("{name}.png"));
        save(&mut cx, window, &state, &capture, &file, name);
    }

    let disk = tempfile::tempdir().expect("a temporary folder can be made");
    paths::Directory::set_home(&disk.path().join("home"))
        .expect("nothing has asked for the home folder yet");
    // The parts tell of the folder from their own threads.
    cx.allow_parking();
    for (name, kind, prepare) in REAL.iter().copied() {
        if !name.contains(&wanted) {
            continue;
        }
        let capture = diagnostics::capture(&format!("preview-{name}"));
        let world = Arc::new(real_parts(name, disk.path(), &kind));
        let parts = world.parts();
        let (window, state) = open(&mut cx, &capture, parts);
        cx.update(|cx| state.update(cx, prepare));
        if name == "real-terminal-vim" {
            // It starts once it is drawn, and prints in real time.
            for _ in 0..20 {
                cx.run_until_parked();
                cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
                    .expect("the window is still open");
                std::thread::sleep(Duration::from_millis(50));
                settle_terminals(&mut cx, &state);
            }
        }
        let file = folder.join(format!("{name}.png"));
        save(&mut cx, window, &state, &capture, &file, name);
    }
}

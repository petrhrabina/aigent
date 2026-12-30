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

use explorer::LocalFiles;
use process::Environment;
use project::Store as _;
use workspace::Store as _;

#[path = "../../thread/tests/support/conversations.rs"]
mod conversations;
#[path = "../../thread/tests/support/stand_in.rs"]
mod stand_in;

use app_state::{AppState, Layout, Panel, Parts};
use backend::LocalBackend;
use conversations::{Said, Stored, uuid};
use db::Database;
use diagnostics::Capture;
use domain::BackendError;
use git::LocalRepositories;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Action, AnyWindowHandle, AppContext, Bounds, Context, ElementId, Entity,
    HeadlessAppContext, Point, TaskExt, WindowBounds, WindowOptions, init,
    open_window, platform, px, size,
};
use lsp::Relation;
use mock_backend::MockBackend;
use page::{Page, Scope};
use record::{Owner, Record};
use search::{LocalSearcher, Query};
use serde_json::json;
use stand_in::StandIn;
use taskfile::{LocalTasks, Tasks};
use terminal::{LocalShells, Program, Programs, Shells};
use terminal_view::{SplitTerminalDown, SplitTerminalRight};
use thread::{
    ChatOption, Conversations, Mode, ProfileId, ThreadId, ThreadStatus, Threads,
};
use transcript::Item;
use workbench::Workbench;
use workbench::actions::{OpenCommands, OpenPalette, OpenThemes, OpenThreads};
use workflow::{Engine as _, WorkflowId};

type Prepare = fn(&mut AppState, &mut Context<AppState>);

/// The name of the picture, the index of the workspace and what is done before drawing.
const PAGES: &[(&str, usize, Prepare)] = &[
    ("overview", 0, |_, _| {}),
    ("overview-failed-threads", 2, |_, _| {}),
    ("collapsed", 0, |state, cx| state.toggle_sidebar(cx)),
    ("project", 0, |state, cx| open_project(state, 1, cx)),
    // One that Claude has made and nobody has put in a project.
    ("overview-worktrees", 4, |_, _| {}),
    ("worktree-question", 0, |state, cx| {
        open_project(state, 0, cx);
        let worktree = state.worktrees(cx).items()[0].id.clone();
        state.remove_worktree(&worktree, cx);
    }),
    ("project-long", 1, |state, cx| open_project(state, 0, cx)),
    ("project-pages", 1, |state, cx| {
        open_project(state, 0, cx);
        state.open_panel(Panel::ProjectPages, cx);
    }),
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
            it.send(thread, "And add a header".into(), cx)
        })
        .detach();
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
    ("pages", 0, |state, cx| state.open_panel(Panel::Pages, cx)),
    ("settings", 0, |state, cx| state.open_settings(cx)),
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
        open_project(state, 0, cx);
        open_thread(state, ThreadStatus::Failed, cx);
        state.toggle_bottom(cx);
    }),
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
    ("workflow-running", 0, |_, _| {}),
    ("workflow-step", 0, |_, _| {}),
    ("workflow-question", 0, |_, _| {}),
];

/// Changes the threads as their view does.
fn talk<R>(
    state: &AppState,
    cx: &mut Context<AppState>,
    change: impl FnOnce(&mut Threads, &mut Context<Threads>) -> R,
) -> R {
    let threads = state.threads().expect("there is a Claude").clone();
    threads.update(cx, change)
}

/// Saves a workflow of two steps and shows it as the name says.
fn show_workflow(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<AppState>,
    backend: &MockBackend,
    name: &str,
) {
    cx.run_until_parked();
    let act = |cx: &mut HeadlessAppContext,
               act: &dyn Fn(&mut AppState, &mut Context<AppState>)| {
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
    let owner = Owner {
        workspace: workspace.expect("a workspace is selected").id,
        project: None,
    };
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
                "context": [{ "page": "rules.mdx", "section": "writing" }],
                "model": "sonnet", "effort": "medium", "max_cost_usd": 0.5 } }
    ] });
    let id = backend
        .save(&owner, None, &definition)
        .expect("the workflow is right");
    act(cx, &|state, cx| {
        let workflows = state.workflows().expect("the mock runs them").clone();
        let workspace = owner.workspace.clone();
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
        _ => {
            act(cx, &|state, cx| {
                state.open_workflow(id.clone(), cx);
                let input = Some(json!({ "number": 5 }));
                let run = state.start_run(id.clone(), input, 1.0, cx);
                run.expect("a project is there").detach();
            });
            backend.skip(Duration::from_secs(3));
            act(cx, &|_, _| {});
            if name == "workflow-step" {
                backend.skip(Duration::from_secs(60));
                act(cx, &|_, _| {});
                click(cx, ("node", 1usize).into());
            }
            if name == "workflow-question" {
                for (_, thread) in Conversations::busy(backend) {
                    Conversations::stop(backend, &thread.id).expect("it works");
                }
                act(cx, &|state, cx| {
                    state.close_window(cx);
                });
            }
        }
    }
}

fn stage_first(state: &mut AppState, cx: &mut Context<AppState>) {
    let git = state.git_status(cx).expect("it is loaded");
    let change = git.changes[0].clone();
    let changes = state.changes().expect("the mock has git").clone();
    changes.update(cx, |it, cx| it.set_staged(&[change], true, cx));
}

fn open_project(state: &mut AppState, index: usize, cx: &mut Context<AppState>) {
    let project = state.projects(cx).items()[index].id.clone();
    state.open_project(project, cx);
}

fn open_thread(
    state: &mut AppState,
    status: ThreadStatus,
    cx: &mut Context<AppState>,
) -> ThreadId {
    let mut threads = state.all_threads(cx).iter();
    let thread = threads.find(|it| it.status == status);
    let thread = thread.expect("the mock world has each status").id.clone();
    state.open_thread(thread.clone(), cx);
    thread
}

fn open_page(
    state: &mut AppState,
    id: &str,
    title: &str,
    cx: &mut Context<AppState>,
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
    state: &Entity<AppState>,
    backend: &MockBackend,
) {
    cx.run_until_parked();
    cx.update(|cx| {
        state.update(cx, |state, cx| {
            let new = state
                .selected_thread
                .clone()
                .expect("the new thread is open");
            talk(state, cx, |it, cx| {
                it.send(new, "Write the release notes".into(), cx)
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
    backend.skip(Duration::from_secs(60));
    cx.advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    cx.update(|cx| state.update(cx, app_state::AppState::close_thread_panel));
}

/// The items in the picture of this name, and what is clicked in it.
fn items_of(name: &str) -> Option<(Vec<Arc<Item>>, &'static [&'static str])> {
    let (range, clicks): (Range<usize>, &[&str]) = match name {
        "thread-edits" => {
            return Some((mock_backend::edited_turn(), &["tool-edit-total"]));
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
    Some((mock_backend::every_item()[range].to_vec(), clicks))
}

fn give_items(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<AppState>,
    backend: &MockBackend,
    (items, clicks): (Vec<Arc<Item>>, &[&'static str]),
) {
    let thread = cx.update(|cx| state.read(cx).selected_thread.clone());
    let thread = thread.expect("the thread is open");
    // The last turn of a waiting thread is not folded.
    backend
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

/// The file that both the user and another program change.
const CHANGED: &str = "crates/mermaid/src/theme.rs";

fn change_file(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<AppState>,
    backend: &MockBackend,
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
    backend.write_file(&cwd, CHANGED, Some("// Theirs\n"));
    cx.run_until_parked();
}

/// Asks for the references to the type in the fifteenth line, which another file has too.
fn find_references(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    state: &Entity<AppState>,
    backend: &MockBackend,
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
    backend.write_file(&cwd, "crates/mermaid/src/render.rs", Some(text));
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
        state.open_panel(Panel::ProjectPages, cx);
        let project = state.projects(cx).items()[0].id.clone();
        let page = Page {
            id: "summary.mdx".into(),
            title: "Summary".into(),
            icon: None,
            is_folder: false,
        };
        state.open_page(Scope::Project(project), page, cx);
    }),
    // What an agent gets is on the page of the project.
    ("real-project-context", Folder::Pages, |state, cx| {
        open_project(state, 0, cx);
    }),
    // Its shell is an editor over the whole screen, see `real_backend`.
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
            for text in ["Then write the release notes", "And run all the tests"] {
                talk(state, cx, |it, cx| it.send(thread.clone(), text.into(), cx))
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

fn open_first_thread(state: &mut AppState, cx: &mut Context<AppState>) {
    let thread = state.all_threads(cx).first();
    let thread = thread.expect("`real_backend` has made it").id.clone();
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

/// The real backend with a home folder and a workspace in `folder`.
fn real_backend(name: &str, folder: &Path, kind: &Folder) -> LocalBackend {
    let store = Database::open(&folder.join(format!("{name}.db")));
    let store = store.expect("a new database opens");
    let backend = LocalBackend::new(store);
    if matches!(kind, Folder::None) {
        return backend;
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
    backend.workspaces().add(&cwd).expect("the folder is new");
    match kind {
        Folder::Gone => {
            fs::remove_dir_all(&cwd).expect("the folder was made above");
            backend
        }
        Folder::Claude(_) | Folder::BrokenClaude => {
            with_claude(backend, &folder.join(name), kind)
        }
        Folder::Pages => with_pages(backend, &folder.join(name)),
        Folder::None | Folder::There => backend,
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

fn with_pages(backend: LocalBackend, folder: &Path) -> LocalBackend {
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
    let backend = backend.with_pages(folders).expect("a thread can start");
    let workspace = backend.workspaces().list().expect("it was added").remove(0);
    let project = |name: &str, description: &str| {
        backend
            .projects()
            .add(&workspace.cwd, name, description)
            .expect("the name is new")
            .id
    };
    let export = project("Export", "Invoices as PDF and CSV");
    let old = project("Old totals", "They were rounded twice");
    backend
        .projects()
        .set_archived(&old, true)
        .expect("the project was made");
    // It waits until the schemas are read.
    let scope = Scope::Workspace(workspace.id.clone());
    let pages = backend.pages().expect("they were added");
    page::Source::folder(pages.as_ref(), &scope, "").expect("the pages can be read");
    let decision =
        |project: Option<&domain::ProjectId>, day: &str, title: &str| Record {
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
    let written = backend.records().write(records);
    written.expect("they fit the schema");
    backend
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

fn split_terminals(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    backend: &MockBackend,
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
    backend.terminals()[0].print(&sample());
    cx.run_until_parked();
}

/// Gives the only workspace of the backend a thread.
fn with_claude(backend: LocalBackend, folder: &Path, kind: &Folder) -> LocalBackend {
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
        return backend.with_claude(settings).expect("it has a profile");
    }
    let backend = backend.with_claude(settings).expect("it has a profile");
    let workspaces = backend.workspaces().list().expect("it was added");
    let talks = backend.conversations().expect("it has a profile");
    let thread = talks
        .add(&workspaces[0].id, &ProfileId::new("main"))
        .expect("a thread can be made")
        .id;
    let ask = |text: &str, wanted: ThreadStatus| {
        talks.send(&thread, text).expect("Claude starts");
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
    backend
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

fn open(
    cx: &mut HeadlessAppContext,
    capture: &Capture,
    parts: Parts,
) -> (AnyWindowHandle, Entity<AppState>) {
    let opened = Rc::new(RefCell::new(None));
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1440.), px(900.)),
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
                    cx.new(|cx| AppState::new(parts, diagnostics, layout, cx));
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

/// Draws only the pages whose name contains the first argument, without it all of them.
#[expect(
    clippy::too_many_lines,
    reason = "it is a table of the pictures that the preview makes"
)]
fn main() {
    let folder =
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/preview"));
    fs::create_dir_all(folder).expect("the folder for previews can be written");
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
        let backend = Arc::new(MockBackend::new(Duration::ZERO));
        let (window, state) = open(&mut cx, &capture, backend.parts());
        if workspace > 0 {
            cx.update(|cx| {
                state.update(cx, |state, cx| {
                    let workspace = state.workspaces(cx).items()[workspace].clone();
                    state.select_workspace(workspace, cx);
                });
            });
            cx.run_until_parked();
        }
        if name == "changes-refused" {
            backend.refuse_next_commit(BackendError::refused(
                "running 12 tests\ntest total ... FAILED\nerror: 1 of 12 tests failed",
            ));
        }
        cx.update(|cx| state.update(cx, prepare));
        if name == "status-threads" {
            finish_unseen(&mut cx, &state, &backend);
        }
        if name == "terminal-splits" {
            split_terminals(&mut cx, window, &backend);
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
                    terminal.update(cx, |it, cx| it.write("sleep 60\r", cx));
                    state.close_terminal(id, cx);
                });
            });
        }
        if let Some(items) = items_of(name) {
            give_items(&mut cx, window, &state, &backend, items);
        }
        let is_shown = [
            "workflow",
            "workflows",
            "workflow-failed",
            "workflow-editor-new",
        ];
        if name.starts_with("workflow") && !is_shown.contains(&name) {
            show_workflow(&mut cx, window, &state, &backend, name);
        }
        if name == "problems-code" {
            cx.run_until_parked();
            cx.update(|cx| state.update(cx, app_state::AppState::open_problems));
        }
        if name == "references" {
            find_references(&mut cx, window, &state, &backend);
        }
        if name.starts_with("file-") {
            change_file(&mut cx, window, &state, &backend);
        }
        if name == "file-question" {
            cx.update(|cx| state.update(cx, |state, cx| state.close_tab(0, cx)));
        }
        let file = folder.join(format!("{name}.png"));
        save(&mut cx, window, &capture, &file, name);
    }

    let disk = tempfile::tempdir().expect("a temporary folder can be made");
    paths::Directory::set_home(&disk.path().join("home"))
        .expect("nothing has asked for the home folder yet");
    // The proxy tells of its folder from its own threads.
    cx.allow_parking();
    for (name, kind, prepare) in REAL.iter().copied() {
        if !name.contains(&wanted) {
            continue;
        }
        let capture = diagnostics::capture(&format!("preview-{name}"));
        let backend = Arc::new(real_backend(name, disk.path(), &kind));
        let shells = matches!(kind, Folder::There).then(|| {
            let roots = backend.roots().clone();
            Arc::new(LocalShells::new(roots, vim())) as Arc<dyn Shells>
        });
        let tasks = matches!(kind, Folder::None | Folder::There).then(|| {
            let environment = Environment::inherited();
            Arc::new(LocalTasks::new(vim().task, environment)) as Arc<dyn Tasks>
        });
        let git = LocalRepositories::new(backend.roots().clone());
        let searcher = LocalSearcher::new(backend.roots().clone());
        let pages = backend.pages().map(|it| it as Arc<dyn page::Source>);
        let threads = backend.conversations();
        let threads = threads.map(|it| it as Arc<dyn Conversations>);
        let workflows = backend.workflows();
        let workflows = workflows.map(|it| it as Arc<dyn workflow::Engine>);
        let files = LocalFiles::new(backend.roots().clone());
        let servers = lsp::LocalHost::new(backend.roots().clone());
        let documents = document::LocalCopies::new(backend.roots().clone());
        let parts = Parts {
            workspaces: Arc::new(backend.workspaces().clone()),
            projects: Arc::new(backend.projects().clone()),
            worktrees: Arc::new(backend.worktrees().clone()),
            backend,
            shells,
            repositories: Some(Arc::new(git)),
            searcher: Some(Arc::new(searcher)),
            files: Some(Arc::new(files)),
            pages,
            workflows,
            threads,
            servers: Some(Arc::new(servers)),
            documents: Some(Arc::new(documents)),
            settings: None,
            tasks,
        };
        let (window, state) = open(&mut cx, &capture, parts);
        cx.update(|cx| state.update(cx, prepare));
        if name == "real-terminal-vim" {
            // It starts once it is drawn, and prints in real time.
            for _ in 0..20 {
                cx.run_until_parked();
                cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
                    .expect("the window is still open");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let file = folder.join(format!("{name}.png"));
        save(&mut cx, window, &capture, &file, name);
    }
}

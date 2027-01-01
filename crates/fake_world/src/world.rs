//! A mock world made after real projects, the same at each start. The workspaces, the files, the
//! documentation, the names of some threads and some worktrees are real, the rest is made up. Some
//! items are broken on purpose, to check that each error is shown and written down.

use std::path::Path;
use std::time::Duration;

use lsp::Severity;
use page::Scope;
use project::ProjectId;
use thread::{Profile, ProfileId, ThreadStatus};
use workspace::{Workspace, WorkspaceId};

use crate::FakeWorld;
use crate::code::{Edit, before, mark};
use crate::files::{AIGENT, BUILDERS, Files, GPUI, PHPILOT, ZED_FORK};
use crate::pages::{MockPage, broken_page, page, real_page};

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_hours(1);

const HOME: &str = "/Users/petrhrabina";

/// A thread with this part in its name cannot be archived.
pub(crate) const LOCKED: &str = "locked archive";

/// The commits of the project aigent as the names of archived threads.
const ARCHIVED: [&str; 25] = [
    "Tasks: a file for every topic",
    "Three levels of checks and pictures of the window",
    "macOS alone, Linux only runs the tests",
    "Pictures and coloured code in the chat",
    "A tooltip on every button",
    "Hide what a focus command has shown",
    "Reach every button with the keyboard",
    "Test asking, writing and crashes in the window",
    "Add the method that saves an example",
    "Test the panel over the real bridge",
    "Make bare web and e-mail addresses links",
    "Name files, queue messages and send images",
    "Fold the metadata of a page",
    "Fold turns, one-line tool calls and diffs",
    "Find a page by its route first",
    "Say at the task when its page cannot be opened",
    "Show the pages of a project live",
    "Choose what a thread runs with",
    "Check the types against the real bridge",
    "List the projects and their threads over the files",
    "Write down when an agent is started",
    "Run the panel over the bridge with several threads",
    "Add the Workflows panel",
    "Install the app to /Applications",
    "Remove the Vim mode",
];

pub fn fill(world: &FakeWorld) {
    for (id, name) in [("main", ".claude"), ("ftmo", ".claude-ftmo")] {
        world.add_profile(Profile {
            id: ProfileId::new(id),
            name: name.to_string(),
        });
    }
    world.plugins().fill();
    aigent(world);
    builders(world);
    phpilot(world);
    zed_fork(world);
    gpui(world);
}

/// A codebase from the folder `~/code`. Returns its id and its main folder.
fn workspace(
    world: &FakeWorld,
    (path, branch): (&str, &str),
    workflows: &[&str],
    files: &'static Files,
    pages: Vec<MockPage>,
) -> (WorkspaceId, String) {
    let name = path.rsplit('/').next().unwrap_or(path);
    let id = WorkspaceId::new(name);
    let cwd = format!("{HOME}/code/{path}");
    let workspace = Workspace {
        id: id.clone(),
        name: name.to_string(),
        label: format!("~/code/{path}"),
        cwd: cwd.clone().into(),
        main: cwd.clone().into(),
        repository: None,
        missing: false,
    };
    world.set_files(&workspace.cwd, files);
    world.set_branch(&workspace.cwd, branch);
    world.add_workspace_of_world(workspace, workflows);
    world.set_pages(Scope::Workspace(id.clone()), pages);
    (id, cwd)
}

/// Pages made of real files: the title and the path.
fn real_pages(files: &Files, pages: &[(&str, &str)]) -> Vec<MockPage> {
    pages
        .iter()
        .map(|(title, path)| real_page(title, files.page(path)))
        .collect()
}

/// More projects by topic, each with a worktree of its own.
fn aigent_threads(
    world: &FakeWorld,
    aigent: &WorkspaceId,
    rewrite: &ProjectId,
    [main, acp_cwd, mermaid_cwd]: [&str; 3],
) {
    for (profile, cwd, link, title, status, age) in [
        (
            "main",
            acp_cwd,
            None,
            "Find what still needs the crate acp",
            ThreadStatus::Waiting,
            2 * MINUTE,
        ),
        (
            "main",
            mermaid_cwd,
            None,
            "Vykreslování Mermaid diagramů v chatu",
            ThreadStatus::Working,
            MINUTE,
        ),
        (
            "main",
            main,
            None,
            "Obnovení session v projektu aigent",
            ThreadStatus::Failed,
            5 * HOUR,
        ),
        (
            "main",
            main,
            Some(rewrite),
            "Compare GPUI with Floem",
            ThreadStatus::Idle,
            8 * HOUR,
        ),
        (
            "main",
            main,
            None,
            "Dokument mdx-render.md", // spellchecker:disable-line
            ThreadStatus::Idle,
            20 * HOUR,
        ),
        (
            "main",
            main,
            None,
            "Thread with a locked archive",
            ThreadStatus::Idle,
            26 * HOUR,
        ),
        (
            "ftmo",
            main,
            None,
            "Ověření session na PC",
            ThreadStatus::Idle,
            30 * HOUR,
        ),
    ] {
        world.add_thread(aigent, profile, cwd, link, title, status, age, false);
    }
    for (title, number) in ARCHIVED.into_iter().zip(1..) {
        let age = HOUR * (40 + number);
        let status = ThreadStatus::Idle;
        world.add_thread(aigent, "main", main, None, title, status, age, true);
    }
}

fn aigent(world: &FakeWorld) {
    let mut pages = real_pages(
        &AIGENT,
        &[
            ("Crates", "docs/crates.md"),
            ("Decisions", "docs/decisions.md"),
            ("Errors", "docs/errors.md"),
            ("Testing", "docs/testing.md"),
            ("Panels/Projects", "docs/projects.md"),
            ("Panels/Agent", "docs/agent-panel.md"),
            ("Panels/Pages", "docs/pages.md"),
            ("Panels/Workflows", "docs/workflows-panel.md"),
            ("Panels/Markdown Preview", "docs/markdown-preview.md"),
            (
                "Release/Building from Source",
                "docs/building-from-source.md",
            ),
            ("Release/New Release", "docs/new-release.md"),
        ],
    );
    pages.push(broken_page("Release/Rollback"));
    let (aigent, main) = workspace(
        world,
        ("ade/aigent", "macos-only"),
        &["context", "statics", "review"],
        &AIGENT,
        pages,
    );

    let acp = project(
        world,
        &aigent,
        "Remove ACP",
        "The agent runs only over the bridge, the Agent Client Protocol can go.",
        vec![
            page(
                "Task",
                "Remove the crate `acp` and everything that only it needs.",
            ),
            page(
                "Findings",
                "`agent` still takes its types of messages from `acp`.",
            ),
        ],
    );
    let mermaid = project(
        world,
        &aigent,
        "Mermaid diagrams in the chat",
        "The preview shows diagrams, the chat with an agent only their source.",
        vec![page(
            "Task",
            "Draw the diagrams of an answer with the crate `mermaid`.",
        )],
    );
    let rewrite = project(
        world,
        &aigent,
        "Rewrite to GPUI",
        "No worktree, the work is only reading in the main folder.",
        vec![],
    );
    let macos = project(
        world,
        &aigent,
        "macOS only",
        "Done and merged.",
        vec![page("Summary", "Linux only runs the tests.")],
    );
    world.archive_project_of_world(&macos);

    let acp_cwd = world.add_worktree_of_project(&acp, "remove-acp", false);
    let mermaid_cwd = world.add_worktree_of_project(&mermaid, "mermaid-chat", false);
    world.add_worktree_of_project(&mermaid, "mermaid-first-try", true);

    let main = main.as_str();
    aigent_threads(world, &aigent, &rewrite, [main, &acp_cwd, &mermaid_cwd]);

    aigent_code(world, [main, &acp_cwd, &mermaid_cwd]);

    world.add_run("context", &acp, Some(&acp_cwd), 26 * HOUR, None, true);
    world.add_run("review", &acp, Some(&acp_cwd), 2 * HOUR, None, false);
    world.add_run(
        "context",
        &mermaid,
        Some(&mermaid_cwd),
        6 * HOUR,
        Some(Duration::from_secs(9)),
        false,
    );
}

/// Work under way in the main folder and in two worktrees, and errors in the code.
fn aigent_code(world: &FakeWorld, [main, acp, mermaid]: [&str; 3]) {
    let (main, acp, mermaid) = (Path::new(main), Path::new(acp), Path::new(mermaid));
    let change = |cwd: &Path, path: &str, edits: &[Edit]| {
        let now = AIGENT.known(path);
        world.add_change(cwd, path, Some(before(now, edits)), Some(now));
    };
    change(
        main,
        "docs/testing.md",
        &[
            Edit::Replaced {
                line: 11,
                old: "Chybějící nástroje doinstaluje `task repo:setup`.",
            },
            Edit::Added { line: 25, count: 1 },
        ],
    );
    change(
        main,
        "Taskfile.yml",
        &[
            Edit::Replaced {
                line: 33,
                old: "    desc: Přeloží a spustí Aigent",
            },
            Edit::Removed {
                before: 36,
                lines: &[
                    "  check:",
                    "    desc: Zkontroluje, že jde vše přeložit",
                    "    cmd: cargo check --workspace",
                    "",
                ],
            },
        ],
    );

    change(
        acp,
        "docs/agent-panel.md",
        &[
            Edit::Replaced {
                line: 7,
                old: "The panel speaks two protocols, the service `agent` of the [bridge](bridge-protocol.md) and ACP. The bridge",
            },
            Edit::Removed {
                before: 12,
                lines: &[
                    "The ACP agent is started by `LocalBackend` in the crate `agent`.",
                    "",
                ],
            },
        ],
    );
    change(
        acp,
        "crates/keypress/src/key.rs",
        &[Edit::Added { line: 12, count: 2 }],
    );
    let release = "docs/new-release.md";
    let committed = AIGENT.known(release).to_string();
    world.add_change(acp, release, Some(committed), None);
    let note = "# The bridge only\n\nThe Agent panel speaks to the bridge alone. The crate `acp` is gone.\n";
    world.add_change(acp, "docs/bridge-only.md", None, Some(note));

    change(
        mermaid,
        "crates/mermaid/src/theme.rs",
        &[Edit::Replaced {
            line: 77,
            old: "        let amount = amount.max(0.0).min(1.0);",
        }],
    );

    let theme = "crates/mermaid/src/theme.rs";
    world.set_diagnostics(
        main,
        vec![
            mark(
                "crates/keypress/src/key.rs",
                (1, 5, 16),
                Severity::Error,
                "unresolved import `floem::ui_events`",
            ),
            mark(
                theme,
                (29, 9, 9),
                Severity::Warning,
                "this binding is used once, it could be inlined",
            ),
            mark(
                theme,
                (78, 13, 7),
                Severity::Warning,
                "this closure does not capture `self`, it could be a function",
            ),
        ],
    );
}

/// One long-lived project that is worked on in more worktrees.
fn builders(world: &FakeWorld) {
    let (builders, main) = workspace(
        world,
        ("ade/builders", "main"),
        &["context", "release"],
        &BUILDERS,
        real_pages(
            &BUILDERS,
            &[
                ("About Builders", "docs/overview.md"),
                ("Harness", "docs/harness.md"),
                ("Raycast", "docs/raycast.md"),
            ],
        ),
    );
    let interface = project(
        world,
        &builders,
        "One interface",
        "A long project. The web and Raycast move to Aigent step by step.",
        vec![
            page("Goal", "Everything Builders can do is seen in Aigent."),
            page(
                "Notes/What did not work",
                "Two interfaces for one workflow.",
            ),
        ],
    );
    let page = "docs/raycast.md";
    let edit = Edit::Replaced {
        line: 12,
        old: "| Processes | Procesy na pozadí | Řazení a skupiny |",
    };
    let now = BUILDERS.known(page);
    let committed = before(now, &[edit]);
    world.add_change(Path::new(&main), page, Some(committed), Some(now));
    let raycast = world.add_worktree_of_project(&interface, "less-raycast", false);
    let mintlify =
        world.add_worktree_of_project(&interface, "remove-mintlify", false);
    let main = main.as_str();
    for (cwd, link, title, status, age) in [
        (
            raycast.as_str(),
            None,
            "Remove the workflows from Raycast",
            ThreadStatus::Idle,
            4 * HOUR,
        ),
        (
            &mintlify,
            None,
            "Odebrání Mintlify a přechod na .aigent",
            ThreadStatus::Working,
            3 * MINUTE,
        ),
        (
            main,
            Some(&interface),
            "Rozdělaná práce a přehled",
            ThreadStatus::Idle,
            50 * HOUR,
        ),
        (
            main,
            None,
            "Errory v error.ts a modularita",
            ThreadStatus::Idle,
            9 * HOUR,
        ),
        (
            main,
            None,
            "Složka builders/service v projektu ade",
            ThreadStatus::Idle,
            12 * HOUR,
        ),
    ] {
        world.add_thread(&builders, "main", cwd, link, title, status, age, false);
    }
    // One of the threads is damaged, the others have to be shown all the same.
    world.damage_thread(&builders, "7c1f2a90.jsonl");
    world.add_run("release", &interface, None, 28 * HOUR, None, true);
}

/// Without projects, workflows and threads, and those fail to load the first two times.
fn phpilot(world: &FakeWorld) {
    let pages = real_pages(&PHPILOT, &[("Samples", "samples/README.md")]);
    let (phpilot, _) = workspace(world, ("phpilot", "main"), &[], &PHPILOT, pages);
    world.fail_threads(&phpilot);
}

fn zed_fork(world: &FakeWorld) {
    let pages = real_pages(
        &ZED_FORK,
        &[
            ("Introduction", "docs/README.md"),
            ("Agent/Claude Adapter", "docs/fork/claude-adapter.md"),
            ("Agent/Input Toolbar", "docs/fork/input-toolbar.md"),
            ("Agent/Message Edit", "docs/fork/message-edit.md"),
            ("Agent/Smooth Scroll", "docs/fork/smooth-tail.md"),
            (
                "Agent/System Prompt File",
                "docs/fork/system-prompt-file.md",
            ),
            ("Editor/Fold of Large Files", "docs/fork/large-diff-fold.md"),
            ("Editor/FIM for Qwen", "docs/fork/fim-qwen.md"),
            ("Theme Tokens", "docs/fork/theme-tokens.md"),
            ("Test Support", "docs/fork/test-support.md"),
            ("Stable Build", "docs/fork/stable-build.md"),
        ],
    );
    let workflows = ["context", "review"];
    let (fork, main) = workspace(
        world,
        ("ade/zed-fork", "main"),
        &workflows,
        &ZED_FORK,
        pages,
    );
    let panel = project(
        world,
        &fork,
        "Agent panel",
        "What the fork changes in the panel of an agent.",
        vec![page(
            "Goal",
            "A conversation is easy to read while it runs.",
        )],
    );
    let cwd = world.add_worktree_of_project(&panel, "commit-messages", false);
    for (cwd, title, age) in [
        (&cwd, "Generování commit messages přes Haiku", 7 * HOUR),
        (&main, "Merge the upstream", 31 * HOUR),
    ] {
        let status = ThreadStatus::Idle;
        world.add_thread(&fork, "main", cwd, None, title, status, age, false);
    }
}

/// The proof of concept of this window.
fn gpui(world: &FakeWorld) {
    let pages = real_pages(&GPUI, &[("About the PoC", "CLAUDE.md")]);
    let (gpui, main) =
        workspace(world, ("ade/gpui", "main"), &["context"], &GPUI, pages);
    project(
        world,
        &gpui,
        "Window of Aigent",
        "How the sidebar, the chat and the workflows should look and behave.",
        vec![],
    );
    let (title, status) = ("Seznámení s projektem", ThreadStatus::Idle);
    world.add_thread(&gpui, "main", &main, None, title, status, HOUR, false);

    // Made by Claude, and the user has it open.
    let worktree = world.put_worktree(Path::new(&main), None, "chat-scroll", false);
    let title = "Scrolling of a long conversation";
    let cwd = worktree.cwd.to_string_lossy();
    world.add_thread(&gpui, "main", &cwd, None, title, status, 2 * HOUR, false);
    let open = Workspace {
        id: WorkspaceId::new("chat-scroll"),
        name: worktree.name,
        label: "~/code/ade/gpui/.claude/worktrees/chat-scroll".to_string(),
        cwd: worktree.cwd,
        main: main.into(),
        repository: Some(gpui),
        missing: false,
    };
    world.add_workspace_of_world(open, &[]);
}

fn project(
    world: &FakeWorld,
    workspace: &WorkspaceId,
    name: &str,
    description: &str,
    pages: Vec<MockPage>,
) -> ProjectId {
    let project = world.add_project(workspace, name, description);
    world.set_pages(Scope::Project(project.clone()), pages);
    project
}

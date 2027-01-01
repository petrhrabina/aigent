//! Projects and worktrees in the window. The flow is over the real world: a repository on the disk,
//! the program `git`, a shell and the stand-in for Claude Code.

use std::path::Path;

use diagnostics::capture_all_threads;
use window::LocalParts;
use window::Question;
use workbench::actions::{NewProject, NewWorktree};
use workspace::Store as _;
use worktree::Worktree;

use super::claude::World;
use super::real::{Disk, commit_all, open_again, open_real, open_store};
use super::terminals::{shell, wait_for_text};
use super::*;

impl<B> Test<B> {
    pub(super) fn question(&self, cx: &TestAppContext) -> Option<Question> {
        self.read(cx, |state| state.question.clone())
    }

    pub(super) fn only_worktree(&self, cx: &TestAppContext) -> Worktree {
        self.read_with(cx, |state, cx| {
            assert_eq!(state.worktrees(cx).items().len(), 1);
            state.worktrees(cx).items()[0].clone()
        })
    }
}

/// No settings of the person who runs the tests.
fn without_settings() {
    for variable in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        #[expect(
            unsafe_code,
            clippy::disallowed_methods,
            reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own"
        )]
        // SAFETY: nextest gives each test a process of its own, and nothing else runs in it yet.
        unsafe {
            std::env::set_var(variable, "/dev/null");
        };
    }
}

fn has_file(folder: &Path, name: &str) -> bool {
    let entries = fs::read_dir(folder).unwrap().map(|it| it.unwrap());
    entries.into_iter().any(|entry| {
        let is_folder = entry.file_type().unwrap().is_dir();
        entry.file_name() == name || is_folder && has_file(&entry.path(), name)
    })
}

#[gpui_kit::test]
#[expect(
    clippy::too_many_lines,
    reason = "it is one story from its start to its end"
)]
async fn a_worktree_is_a_workspace_from_its_start_to_its_end(
    cx: &mut TestAppContext,
) {
    without_settings();
    let world = World::new();
    commit_all(&world.cwd);
    let shell = shell(&world.disk, "echo '{\"tasks\":[]}'");
    let parts = || {
        LocalParts::in_environment(open_store(), shell.1.clone())
            .with_programs(shell.0.clone())
            .with_claude(world.settings())
            .unwrap()
    };
    let first = parts();
    first.workspaces().add(&world.cwd).unwrap();
    let test = open_again(capture_all_threads("projects-real"), first, cx);

    test.run(NewProject, cx);
    test.write("Invoices", cx);
    test.click("submit-form", cx);
    let project = test.read(cx, |state| state.project.clone()).unwrap();
    // What the world does not have is not on the page.
    assert_eq!(test.count("run-workflow", cx), 0);
    assert_eq!(test.count("retry-context", cx), 0);
    test.wait_until(cx, WindowState::offers_worktrees).await;
    test.run(NewWorktree, cx);
    test.write("invoices", cx);
    test.click("submit-form", cx);
    assert_eq!(test.count("submit-form", cx), 0, "it was sent");
    let worktree = test.only_worktree(cx);
    test.wait_for_workspaces(cx, &["app", "invoices"]).await;
    assert_eq!(worktree.cwd, world.cwd.join(".claude/worktrees/invoices"));
    assert_eq!(test.shown_workspace(cx), "invoices");
    // The projects are those of the repository.
    test.read_with(cx, |state, cx| {
        assert!(state.find_project(&project, cx).is_some());
    });

    // Claude and all the tools go to the folder of the worktree.
    fs::write(worktree.cwd.join("only-here.txt"), "").unwrap();
    test.click("new-thread", cx);
    test.ask("echo hi", cx).await;
    assert_eq!(test.answers(cx), ["hi"]);
    let thread = test.detail(cx).thread;
    assert_eq!(thread.cwd, worktree.cwd);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    assert_eq!(test.tree(cx), ["a.txt", "only-here.txt"]);
    test.wait_for_git(cx, |git| {
        let changes = &git.changes;
        changes.len() == 1 && changes[0].path == "only-here.txt"
    })
    .await;
    test.expect_rest(cx);
    test.run(ToggleBottom, cx);
    wait_for_text(&test, "ready>", cx).await;
    test.type_line("basename $PWD", cx);
    wait_for_text(&test, "\ninvoices", cx).await;

    // The stand-in stores no conversation, the draft is what keeps the thread.
    test.act(cx, |state, cx| {
        talk(state, cx, |it, cx| {
            it.keep_draft(thread.id.clone(), "kept".into(), cx);
        });
        state.save_waiting(cx).detach();
    });
    let Test {
        capture,
        world: ended,
        state,
        window,
        ..
    } = test;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(state);
    cx.run_until_parked();
    drop(ended);

    let test = open_again(capture, parts(), cx);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.cwd().as_ref(), Some(&worktree.cwd));
        assert_eq!(state.selected_thread.as_ref(), Some(&thread.id));
        assert!(state.find_thread(&thread.id, cx).is_some());
    });
    assert_eq!(test.terminals(cx).len(), 1);
    wait_for_text(&test, "ready>", cx).await;

    // The question names what would be lost, and without an answer nothing is.
    let delete = |cx: &mut TestAppContext| {
        test.open_tab_menu("invoices", cx);
        test.click_label("Delete worktree…", cx);
    };
    delete(cx);
    let (_, loss) = test.question(cx).unwrap().worktree.unwrap();
    assert_eq!(loss.files[0].path, "only-here.txt");
    assert_eq!(loss.branch.as_deref(), Some("invoices"));
    test.click("cancel-close", cx);
    assert_eq!(test.question(cx), None);
    assert_eq!(test.only_worktree(cx), worktree);
    assert_eq!(test.terminals(cx).len(), 1);

    delete(cx);
    test.click("remove-worktree", cx);
    test.wait_until(cx, |state, cx| {
        state.workspaces(cx).items().len() == 1
            && state.worktrees(cx).items().is_empty()
            // They are divided again once the worktree is gone.
            && !state.all_threads(cx).is_empty()
    })
    .await;
    assert!(!worktree.cwd.exists());
    let trash = paths::Directory::trash_directory().unwrap().unwrap();
    assert!(has_file(&trash, "only-here.txt"));
    assert_eq!(test.terminals(cx).len(), 0);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.cwd().as_ref(), Some(&world.cwd));
        let threads = state.all_threads(cx);
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].id, thread.id);
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_folder_that_is_a_worktree_is_opened_with_its_repository(
    cx: &mut TestAppContext,
) {
    without_settings();
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]).canonicalize().unwrap();
    commit_all(&cwd);
    let repository = git2::Repository::open(&cwd).unwrap();
    // Not in the usual place, so only git can know.
    let beside = cwd.with_file_name("beside");
    repository.worktree("beside", &beside, None).unwrap();
    let test = open_real("real-worktree-folder", &[], cx);
    let open = |folder: &Path, cx: &mut TestAppContext| {
        test.run(AddWorkspace, cx);
        cx.simulate_path_prompt_response(|_| Some(vec![folder.to_path_buf()]));
    };
    open(&beside, cx);
    test.wait_for_workspaces(cx, &["app", "beside"]).await;
    let all = test.workspaces(cx);
    assert_eq!((&all[0].cwd, all[0].is_worktree()), (&cwd, false));
    assert_eq!((&all[1].main, all[1].owner()), (&cwd, &all[0].id));
    test.wait_for(cx, |_, state| {
        state.workspace.as_ref().is_some_and(|it| it.cwd == beside)
    })
    .await;
    // It is deleted in a terminal: it says so as any workspace does, and can be taken out.
    test.click(test.workspace_tab("app", cx), cx);
    fs::remove_dir_all(&beside).unwrap();
    let worktree = repository.find_worktree("beside").unwrap();
    worktree.prune(None).unwrap();
    test.wait_until(cx, |state, cx| state.workspaces(cx).items()[1].missing)
        .await;
    test.click(test.workspace_tab("beside", cx), cx);
    assert_eq!(test.count("retry-folder", cx), 1);
    test.open_tab_menu("beside", cx);
    assert_eq!(test.count_label("Delete worktree…", cx), 0);
    test.click_label("Remove from the list", cx);
    test.wait_for_workspaces(cx, &["app"]).await;
    assert_eq!(test.shown_workspace(cx), "app");

    // A folder without git has no worktrees.
    let plain = disk.folder("plain", &["a.txt"]);
    open(&plain, cx);
    test.wait_for_workspaces(cx, &["app", "plain"]).await;
    test.click("add-workspace", cx);
    assert_eq!(test.count_label("Open folder…", cx), 1);
    assert_eq!(test.count_label("New worktree…", cx), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_question_before_a_worktree_goes_says_what_goes_with_it(
    cx: &mut TestAppContext,
) {
    let test = open("ui-remove-worktree", 0, cx);
    let worktree = test.open_first_worktree(cx);
    let delete = |cx: &mut TestAppContext| {
        test.open_tab_menu(&worktree.name, cx);
        test.click_label("Delete worktree…", cx);
    };
    delete(cx);
    let question = test.question(cx).unwrap();
    assert_eq!(question.threads.len(), 1, "Claude waits for the user there");
    for button in [
        "remove-worktree",
        "remove-worktree-and-branch",
        "cancel-close",
    ] {
        assert_eq!(test.count(button, cx), 1, "{button}");
    }
    assert_eq!(test.count("save-files", cx), 0, "there would be nowhere to");
    test.press("escape", cx);
    assert_eq!(test.question(cx), None);
    delete(cx);
    test.click("remove-worktree-and-branch", cx);
    test.read_with(cx, |state, cx| {
        assert!(state.find_worktree(&worktree.id, cx).is_none());
    });
    assert_eq!(test.shown_workspace(cx), "aigent");
    // That of a repository has nothing to delete.
    test.open_tab_menu("aigent", cx);
    assert_eq!(test.count_label("Delete worktree…", cx), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_plus_offers_the_worktrees_that_are_not_open(cx: &mut TestAppContext) {
    let test = open("ui-plus", 0, cx);
    let offered = |name: &str, cx: &mut TestAppContext| {
        test.click("add-workspace", cx);
        let count = test.count_label(name, cx);
        test.press("escape", cx);
        count
    };
    assert_eq!(offered("remove-acp", cx), 1);
    // One without its folder has nothing to open.
    assert_eq!(offered("mermaid-first-try", cx), 0);
    let worktree = test.open_first_worktree(cx);
    assert_eq!(worktree.name, "remove-acp");
    assert_eq!(test.shown_workspace(cx), "remove-acp");
    // Its tab has the only thing with this name.
    assert_eq!(offered("remove-acp", cx), 1);
    assert_eq!(offered("mermaid-chat", cx), 1);

    // The pages are of the repository.
    test.act(cx, |state, cx| state.open_panel(Panel::Pages, cx));
    assert_eq!(test.count_label("Crates", cx), 1);
    test.click_label("Crates", cx);
    test.read_with(cx, |state, cx| {
        assert!(state.page(cx).unwrap().ready().is_some());
    });
    stop_threads(&test.world);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_project_is_renamed_and_described_in_one_form(cx: &mut TestAppContext) {
    let test = open("ui-edit-project", 0, cx);
    let project =
        test.read_with(cx, |state, cx| state.projects(cx).items()[1].id.clone());
    test.act(cx, |state, cx| state.open_project(project.clone(), cx));
    test.click("edit-project", cx);
    test.press("cmd-a", cx);
    test.write("Diagrams", cx);
    test.press("tab", cx);
    test.press("cmd-a", cx);
    test.write("In the chat", cx);
    test.click("submit-form", cx);
    test.read_with(cx, |state, cx| {
        let project = state.current_project(cx).unwrap();
        assert_eq!(project.name, "Diagrams");
        assert_eq!(project.description, "In the chat");
    });
    test.capture.expect_errors(&[]);
}

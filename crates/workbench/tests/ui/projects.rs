//! Projects and worktrees in the window. The flow is over the real backend: a repository on the disk,
//! the program `git`, a shell and the stand-in for Claude Code.

use std::fs;
use std::path::Path;

use app_state::Question;
use backend::LocalBackend;
use diagnostics::capture_all_threads;
use domain::{Backend as _, Worktree, WorktreeId};
use gpui_kit::SharedString;

use super::claude::World;
use super::real::{commit_all, open_store, open_with_shells};
use super::terminals::{shell, wait_for_text};
use super::*;

fn id(prefix: &str, worktree: &WorktreeId) -> SharedString {
    SharedString::from(format!("{prefix}-{worktree}"))
}

impl<B> Test<B> {
    fn question(&self, cx: &TestAppContext) -> Option<Question> {
        self.read(cx, |state| state.question.clone())
    }

    fn only_worktree(&self, cx: &TestAppContext) -> Worktree {
        self.read(cx, |state| {
            assert_eq!(state.worktrees.items().len(), 1);
            state.worktrees.items()[0].clone()
        })
    }
}

/// No settings of the person who runs the tests.
fn without_settings() {
    for variable in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        #[expect(
            unsafe_code,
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
async fn a_project_is_worked_on_in_a_worktree_from_its_start_to_its_end(
    cx: &mut TestAppContext,
) {
    without_settings();
    let world = World::new();
    commit_all(&world.cwd);
    let shell = shell(&world.disk, "echo '{\"tasks\":[]}'");
    let backend = || {
        LocalBackend::new(open_store())
            .with_claude(world.settings())
            .unwrap()
    };
    let first = backend();
    first.add_workspace(&world.cwd).unwrap();
    let test = open_with_shells(
        capture_all_threads("projects-real"),
        first,
        shell.clone(),
        cx,
    );

    test.click("new-project", cx);
    test.write("Invoices", cx);
    test.click("submit-form", cx);
    let project = test.read(cx, |state| state.project.clone()).unwrap();
    // What the backend does not have is not on the page.
    assert_eq!(test.count("run-workflow", cx), 0);
    assert_eq!(test.count("retry-context", cx), 0);
    test.click("add-worktree", cx);
    test.write("invoices", cx);
    test.click("submit-form", cx);
    assert_eq!(test.count("submit-form", cx), 0, "it was sent");
    let worktree = test.only_worktree(cx);
    assert_eq!(worktree.cwd, world.cwd.join(".claude/worktrees/invoices"));
    assert_eq!(worktree.project.as_ref(), Some(&project));

    // Claude and all the tools go to the folder of the worktree.
    fs::write(worktree.cwd.join("only-here.txt"), "").unwrap();
    test.click(id("worktree", &worktree.id), cx);
    test.ask("echo hi", cx).await;
    assert_eq!(test.answers(cx), ["hi"]);
    let thread = test.detail(cx).thread;
    assert_eq!(thread.cwd, worktree.cwd);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    assert_eq!(test.tree(cx), ["a.txt", "only-here.txt"]);
    test.wait_for(cx, |_, state| {
        let changes = state.git.ready().map(|it| it.changes.clone());
        changes.is_some_and(|it| it.len() == 1 && it[0].path == "only-here.txt")
    })
    .await;
    test.expect_rest(cx);
    test.run(ToggleBottom, cx);
    wait_for_text(&test, "ready>", cx).await;
    test.type_line("basename $PWD", cx);
    wait_for_text(&test, "\ninvoices", cx).await;

    // The stand-in stores no conversation, the draft is what keeps the thread.
    test.act(cx, |state, cx| {
        state.keep_draft(thread.id.clone(), "kept".into(), cx);
        state.save_waiting(cx).detach();
    });
    let Test {
        capture,
        backend: ended,
        state,
        window,
        ..
    } = test;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(state);
    cx.run_until_parked();
    drop(ended);

    let test = open_with_shells(capture, backend(), shell, cx);
    test.read(cx, |state| {
        assert_eq!(state.root.as_ref(), Some(&worktree.id));
        assert_eq!(state.selected_thread.as_ref(), Some(&thread.id));
        let shown = state.find_thread(&thread.id).unwrap();
        assert_eq!(state.project_of(shown).unwrap().id, project);
    });
    assert_eq!(test.terminals(cx).len(), 1);
    wait_for_text(&test, "ready>", cx).await;

    // The question names what would be lost, and without an answer nothing is.
    test.act(cx, |state, cx| state.open_project(project.clone(), cx));
    let remove = id("remove", &worktree.id);
    test.click(remove.clone(), cx);
    let (_, loss) = test.question(cx).unwrap().worktree.unwrap();
    assert_eq!(loss.files[0].path, "only-here.txt");
    assert_eq!(loss.branch.as_deref(), Some("invoices"));
    test.click("cancel-close", cx);
    assert_eq!(test.question(cx), None);
    assert_eq!(test.only_worktree(cx), worktree);
    assert_eq!(test.terminals(cx).len(), 1);

    test.click(remove, cx);
    test.click("remove-worktree", cx);
    test.wait_for(cx, |_, state| {
        state.worktrees.items().is_empty() && state.removed_worktrees.is_empty()
    })
    .await;
    assert!(!worktree.cwd.exists());
    let trash = paths::Directory::trash_directory().unwrap().unwrap();
    assert!(has_file(&trash, "only-here.txt"));
    assert_eq!(test.terminals(cx).len(), 0);
    test.read(cx, |state| {
        assert_eq!(state.root, None);
        let threads = state.other_threads_of(&project);
        assert_eq!(threads.len(), 1);
        assert_eq!(
            (&threads[0].0.id, &threads[0].1),
            (&thread.id, &Place::Project(project.clone()))
        );
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_question_before_a_worktree_goes_says_what_goes_with_it(
    cx: &mut TestAppContext,
) {
    let test = open("ui-remove-worktree", 0, cx);
    let worktree = test.read(cx, |state| state.worktrees.items()[0].clone());
    let project = worktree.project.clone().unwrap();
    test.act(cx, |state, cx| state.open_project(project, cx));
    test.click(id("remove", &worktree.id), cx);
    // The click has not opened the worktree.
    assert!(!test.read(cx, |state| state.is_thread_open));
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
    test.click(id("remove", &worktree.id), cx);
    test.click("remove-worktree-and-branch", cx);
    test.read(cx, |state| {
        assert!(state.find_worktree(&worktree.id).is_none());
    });
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_worktree_in_no_project_is_on_the_overview_until_it_is_moved(
    cx: &mut TestAppContext,
) {
    let test = open("ui-loose-worktree", 4, cx);
    let (worktree, project) = test.read(cx, |state| {
        let project = state.projects.items()[0].id.clone();
        (state.loose_worktrees()[0].clone(), project)
    });
    assert_eq!(test.count(id("worktree", &worktree.id), cx), 1);
    assert_eq!(test.count(id("move", &worktree.id), cx), 1);
    test.click(id("worktree", &worktree.id), cx);
    test.read(cx, |state| {
        assert_eq!(state.root.as_ref(), Some(&worktree.id));
        assert!(state.is_thread_open);
    });
    assert_eq!(test.count("thread-project", cx), 0);

    test.act(cx, |state, cx| {
        let project = Some(project.clone());
        state.assign_worktree(worktree.id.clone(), project, cx);
    });
    assert_eq!(test.count(id("worktree", &worktree.id), cx), 0);
    // Its thread has gone with it.
    assert_eq!(test.count("thread-project", cx), 1);
    test.act(cx, |state, cx| state.open_project(project, cx));
    assert_eq!(test.count(id("worktree", &worktree.id), cx), 1);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_project_is_renamed_and_described_in_one_form(cx: &mut TestAppContext) {
    let test = open("ui-edit-project", 0, cx);
    let project = test.read(cx, |state| state.projects.items()[1].id.clone());
    test.act(cx, |state, cx| state.open_project(project.clone(), cx));
    test.click("edit-project", cx);
    test.press("cmd-a", cx);
    test.write("Diagrams", cx);
    test.press("tab", cx);
    test.press("cmd-a", cx);
    test.write("In the chat", cx);
    test.click("submit-form", cx);
    test.read(cx, |state| {
        let project = state.current_project().unwrap();
        assert_eq!(project.name, "Diagrams");
        assert_eq!(project.description, "In the chat");
    });
    test.capture.expect_errors(&[]);
}

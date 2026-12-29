//! The window over the real backend: a folder on the disk, threads of the proxy and the watch of
//! files by the system.
//!
//! An answer needs no waiting: the call blocks the thread of the test until the proxy has given it,
//! so it is there after `draw`. Only what the backend says by itself has to be waited for, by
//! [`Test::wait_for`].

use std::fs;
use std::path::{Path, PathBuf};

use backend::LocalBackend;
use diagnostics::capture_all_threads;
use domain::ErrorKind;
use gpui_kit::test::TestAppContextExt as _;
use gpui_kit::{Modifiers, VisualTestContext};
use store::Store;

use super::*;

/// Far more than it takes on a busy computer. It is reached only when the thing never comes.
const LIMIT: Duration = Duration::from_secs(20);

/// A home folder and folders of workspaces, removed at the end.
struct Disk {
    folder: tempfile::TempDir,
}

impl Disk {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(folder.path().join("home")).unwrap();
        Self { folder }
    }

    /// Makes a folder with these files, whose text is their path.
    fn folder(&self, name: &str, files: &[&str]) -> PathBuf {
        let cwd = self.folder.path().join(name);
        fs::create_dir(&cwd).unwrap();
        for file in files {
            write(&cwd, file, file);
        }
        cwd
    }
}

fn write(cwd: &Path, file: &str, text: &str) {
    let path = cwd.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Makes the folder a repository on the branch `main` and commits what is in it.
fn commit_all(cwd: &Path) {
    let mut options = git2::RepositoryInitOptions::new();
    options.initial_head("main");
    let repository = git2::Repository::init_opts(cwd, &options).unwrap();
    let mut index = repository.index().unwrap();
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .unwrap();
    index.write().unwrap();
    let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("Test", "test@example.invalid").unwrap();
    repository
        .commit(Some("HEAD"), &who, &who, "first", &tree, &[])
        .unwrap();
}

fn open_real(
    name: &str,
    folders: &[&Path],
    cx: &mut TestAppContext,
) -> Test<LocalBackend> {
    // The events come from other threads and in real time, which GPUI refuses otherwise.
    cx.executor().allow_parking();
    let store = Store::open(&paths::Directory::database_path().unwrap()).unwrap();
    let backend = LocalBackend::new(store);
    for cwd in folders {
        backend.add_workspace(cwd).unwrap();
    }
    open_over(capture_all_threads(name), Arc::new(backend), cx)
}

/// The window over a workspace whose folder was moved away after it was added.
fn open_real_then(
    name: &str,
    cwd: &Path,
    moved: &Path,
    cx: &mut TestAppContext,
) -> Test<LocalBackend> {
    cx.executor().allow_parking();
    let store = Store::open(&paths::Directory::database_path().unwrap()).unwrap();
    let backend = LocalBackend::new(store);
    backend.add_workspace(cwd).unwrap();
    fs::rename(cwd, moved).unwrap();
    open_over(capture_all_threads(name), Arc::new(backend), cx)
}

impl Test<LocalBackend> {
    /// Draws the window again and again until it shows what the backend said by itself.
    async fn wait_for(
        &self,
        cx: &mut TestAppContext,
        mut is_there: impl FnMut(&gpui_kit::Window, &AppState) -> bool,
    ) {
        let state = self.state.clone();
        cx.wait_for(self.window, LIMIT, move |window, cx| {
            is_there(window, state.read(cx))
        })
        .await;
    }

    /// The names in the open tree of files, from the top.
    fn tree(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update_window(self.window, |_, window, _| {
            let rows = window.find_all_by_role(gpui_kit::Role::TreeItem);
            rows.iter()
                .map(|row| row.label().unwrap().to_string())
                .collect()
        })
        .unwrap()
    }

    /// By the place and not by the id: a row and what is in it have the same one.
    fn click_row(&self, name: &str, cx: &mut TestAppContext) {
        let mut cx = VisualTestContext::from_window(self.window, cx);
        let row = cx.update(|window, _| window.find_by_label(name).bounds());
        cx.simulate_click(row.center(), Modifiers::default());
        self.draw(&mut cx);
    }
}

fn is_drawn(window: &gpui_kit::Window, name: &str) -> bool {
    window.try_find_by_label(name).is_some()
}

#[gpui_kit::test]
async fn files_of_the_disk_are_shown_and_a_new_one_appears(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["src/main.rs", "docs/a.md", "README.md"]);
    commit_all(&cwd);
    let test = open_real("real-files", &[&cwd], cx);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    // The repository of git is there too, but it is no file of the project.
    assert_eq!(test.tree(cx), ["docs", "src", "README.md"]);
    test.click_row("src", cx);
    assert_eq!(test.tree(cx), ["docs", "src", "main.rs", "README.md"]);

    test.click_row("main.rs", cx);
    test.read(cx, |state| {
        assert_eq!(state.file.ready().unwrap(), "src/main.rs");
        let git = state.git.ready().unwrap();
        assert_eq!(git.branch.as_deref(), Some("main"));
        assert!(git.changes.is_empty());
    });

    write(&cwd, "src/lib.rs", "");
    test.wait_for(cx, |window, state| {
        is_drawn(window, "lib.rs")
            && state.git.ready().is_some_and(|git| git.changes.len() == 1)
    })
    .await;
    // The folder stayed expanded and the open file stayed open.
    assert_eq!(
        test.tree(cx),
        ["docs", "src", "lib.rs", "main.rs", "README.md"]
    );
    test.read(cx, |state| {
        assert_eq!(state.git.ready().unwrap().changes[0].path, "src/lib.rs");
        assert_eq!(state.active_tab().unwrap().path, "src/main.rs");
    });

    // An expanded folder that is gone takes its files along and is no error.
    fs::remove_dir_all(cwd.join("src")).unwrap();
    test.wait_for(cx, |window, _| !is_drawn(window, "src"))
        .await;
    assert_eq!(test.tree(cx), ["docs", "README.md"]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_folder_that_is_gone_is_told_once_and_found_by_retry(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    let moved = cwd.with_file_name("moved");
    let test = open_real_then("real-gone", &cwd, &moved, cx);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    let kind = test.read(cx, |state| state.git.error().map(|error| error.kind));
    assert_eq!(kind, Some(ErrorKind::NotFound));

    // Each change of the state asks the tree to open. That must not read the folder again: every
    // window with such a workspace would write the same error over and over.
    let failed = "Cannot be read, click to retry";
    let log = test.capture.diagnostics.run_file().to_path_buf();
    let reads = || {
        let log = fs::read_to_string(&log).unwrap();
        log.matches("files failed").count()
    };
    test.act(cx, |state, cx| state.toggle_bottom(cx));
    test.act(cx, |state, cx| state.toggle_bottom(cx));
    assert_eq!((test.tree(cx), reads()), (vec![failed.into()], 1));

    fs::rename(&moved, &cwd).unwrap();
    test.click_row(failed, cx);
    test.act(cx, |state, cx| state.retry(app_state::Slot::Git, cx));
    assert_eq!(test.tree(cx), ["a.txt"]);
    // The folder is in no repository, which is no error.
    let branch = test.read(cx, |state| state.git.ready().unwrap().branch.clone());
    assert_eq!(branch, None);
    test.capture
        .expect_errors(&["files failed", "git_status failed"]);
}

#[gpui_kit::test]
async fn a_file_that_cannot_be_shown_and_what_is_not_offered_are_no_fault(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    fs::write(cwd.join("b.png"), [0x89, b'P', b'N', b'G', 0xff]).unwrap();
    let test = open_real("real-refused", &[&cwd], cx);
    // The backend has no projects yet. The window knows it and does not ask.
    let projects = test.read(cx, |state| state.projects.error().cloned());
    assert_eq!(projects.unwrap().kind, ErrorKind::NotOffered);
    let problems = test.capture.diagnostics.problems();
    let of_backend = problems
        .iter()
        .filter(|it| it.record["target"] == diagnostics::BACKEND);
    assert_eq!(of_backend.count(), 0);

    test.act(cx, |state, cx| state.open_file("b.png".into(), cx));
    let error = test.read(cx, |state| state.file.error().cloned()).unwrap();
    assert_eq!(error.kind, ErrorKind::Refused);
    assert_eq!(error.message, "b.png is not a text file");
    test.capture.expect_errors(&[]);
}

//! The window over the real world: a folder on the disk, threads of the parts and the watch of
//! files by the system.
//!
//! An answer needs no waiting: the call blocks the thread of the test until the part has given it,
//! so it is there after `draw`. Only what the world says by itself has to be waited for, by
//! [`Test::wait_for`].

#[path = "real/languages.rs"]
mod languages;

use grammars::Grammars;
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ::settings::{File, LocalFiles as SettingsFiles, Places};
use db::Database;
use diagnostics::capture_all_threads;
use document::Trouble;
use gpui_kit::test::TestAppContextExt as _;
use search::State;
use window::{LocalParts, Notice};
use workspace::Store as _;

use super::*;

/// Far more than it takes on a busy computer. It is reached only when the thing never comes.
const LIMIT: Duration = Duration::from_secs(20);

/// A home folder and folders of workspaces, removed at the end.
pub struct Disk {
    folder: tempfile::TempDir,
}

impl Disk {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(&folder.path().join("home")).unwrap();
        Self { folder }
    }

    /// Makes a folder with these files, whose text is their path.
    pub fn folder(&self, name: &str, files: &[&str]) -> PathBuf {
        let cwd = self.folder.path().join(name);
        fs::create_dir(&cwd).unwrap();
        for file in files {
            write(&cwd, file, file);
        }
        cwd
    }
}

pub(super) fn write(cwd: &Path, file: &str, text: &str) {
    let path = cwd.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Makes the folder a repository on the branch `main` and commits what is in it.
pub fn commit_all(cwd: &Path) {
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

/// Commits all that is changed, as another program does.
pub(super) fn commit_changes(cwd: &Path) {
    let repository = git2::Repository::open(cwd).unwrap();
    let mut index = repository.index().unwrap();
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .unwrap();
    index.write().unwrap();
    let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("Test", "test@example.invalid").unwrap();
    let parent = repository.head().unwrap().peel_to_commit().unwrap();
    repository
        .commit(Some("HEAD"), &who, &who, "next", &tree, &[&parent])
        .unwrap();
}

/// The window over the folders, which are added as workspaces first.
pub(super) fn open_real(
    name: &str,
    folders: &[&Path],
    cx: &mut TestAppContext,
) -> Test<LocalParts> {
    let world = LocalParts::new(open_store());
    for cwd in folders {
        world.workspaces().add(cwd).unwrap();
    }
    open_again(capture_all_threads(name), world, cx)
}

/// The window over what is in the home folder already, as after another start.
pub fn open_again(
    capture: Capture,
    world: LocalParts,
    cx: &mut TestAppContext,
) -> Test<LocalParts> {
    // The events come from other threads and in real time, which GPUI refuses otherwise.
    cx.executor().allow_parking();
    let world = Arc::new(world);
    let parts = world.parts();
    open_over(capture, world, parts, cx)
}

pub fn open_store() -> Database {
    Database::open(&paths::Directory::database_path().unwrap()).unwrap()
}

impl Test<LocalParts> {
    /// Draws the window again and again until git says it.
    pub async fn wait_for_git(
        &self,
        cx: &mut TestAppContext,
        mut is_there: impl FnMut(&git::Status) -> bool,
    ) {
        let state = self.state.clone();
        cx.wait_for(self.window, LIMIT, move |_, cx| {
            state.read(cx).git_status(cx).is_some_and(&mut is_there)
        })
        .await;
    }

    /// The same for what is in sight.
    pub async fn wait_for_workspaces(
        &self,
        cx: &mut TestAppContext,
        names: &[&str],
    ) {
        let state = self.state.clone();
        cx.wait_for(self.window, LIMIT, move |_, cx| {
            let list = state.read(cx).workspaces(cx).items().iter();
            list.map(|it| it.name.as_str()).eq(names.iter().copied())
        })
        .await;
    }

    pub async fn wait_for(
        &self,
        cx: &mut TestAppContext,
        mut is_there: impl FnMut(&gpui_kit::Window, &WindowState) -> bool,
    ) {
        let state = self.state.clone();
        cx.wait_for(self.window, LIMIT, move |window, cx| {
            is_there(window, state.read(cx))
        })
        .await;
    }

    /// The same for what a part of the application has.
    pub async fn wait_until(
        &self,
        cx: &mut TestAppContext,
        mut is_there: impl FnMut(&WindowState, &gpui_kit::App) -> bool,
    ) {
        let state = self.state.clone();
        cx.wait_for(self.window, LIMIT, move |_, cx| {
            is_there(state.read(cx), cx)
        })
        .await;
    }
}

impl<B> Test<B> {
    /// The names in the open tree, from the top.
    pub(super) fn tree(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update_window(self.window, |_, window, _| {
            let rows = window.find_all_by_role(gpui_kit::Role::TreeItem);
            rows.iter()
                .map(|row| row.label().unwrap().to_string())
                .collect()
        })
        .unwrap()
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
    test.click_label("src", cx);
    assert_eq!(test.tree(cx), ["docs", "src", "main.rs", "README.md"]);

    test.click_label("main.rs", cx);
    test.look(cx, |state, cx| {
        let document = state.active_file(cx).unwrap().document.ready().unwrap();
        assert_eq!(document.read(cx).text(), "src/main.rs");
        let git = state.git_status(cx).unwrap();
        assert_eq!(git.branch.as_deref(), Some("main"));
        assert_eq!(git.changes, [] as [git::Change; 0]);
    });

    write(&cwd, "src/lib.rs", "");
    test.wait_for(cx, |window, _| is_drawn(window, "lib.rs"))
        .await;
    test.wait_for_git(cx, |git| git.changes.len() == 1).await;
    // The folder stayed expanded and the open file stayed open.
    assert_eq!(
        test.tree(cx),
        ["docs", "src", "lib.rs", "main.rs", "README.md"]
    );
    test.look(cx, |state, cx| {
        assert_eq!(state.git_status(cx).unwrap().changes[0].path, "src/lib.rs");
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
fn a_folder_that_cannot_be_read_is_told_once_and_found_by_retry(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    let allow = |mode| {
        fs::set_permissions(&cwd, fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    let test = open_real("real-locked", &[&cwd], cx);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    let is_failed = test.look(cx, |state, cx| {
        let status = state.changes().unwrap().read(cx).status();
        matches!(status.error(), Some(git::Error::Failed { .. }))
    });
    assert!(is_failed);

    // Each change of the state asks the tree to open. That must not read the folder again: every
    // window with such a workspace would write the same error over and over.
    let failed = "Cannot be read, click to retry";
    let log = test.capture.diagnostics.run_file().to_path_buf();
    let reads = || {
        let log = fs::read_to_string(&log).unwrap();
        log.matches("files failed").count()
    };
    test.act(cx, window::WindowState::toggle_sidebar);
    test.act(cx, window::WindowState::toggle_sidebar);
    assert_eq!((test.tree(cx), reads()), (vec![failed.into()], 1));

    allow(0o755);
    test.click_label(failed, cx);
    test.act(cx, |state, cx| {
        state.changes().unwrap().update(cx, git::Changes::retry);
    });
    assert_eq!(test.tree(cx), ["a.txt"]);
    // The folder is in no repository, which is no error.
    let branch =
        test.look(cx, |state, cx| state.git_status(cx).unwrap().branch.clone());
    assert_eq!(branch, None);
    test.capture
        .expect_errors(&["files failed", "git_status failed"]);
}

/// The system tells of more than one change when a folder goes, and each has the tree read again.
#[gpui_kit::test]
async fn a_folder_that_goes_under_the_window_is_told_once(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    let test = open_real("real-folder-goes", &[&cwd], cx);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    assert_eq!(test.tree(cx), ["a.txt"]);
    let told = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let told = told.clone();
        cx.subscribe(&test.state, move |_, notice: &Notice, _| {
            told.borrow_mut().push(notice.message.clone());
        })
        .detach();
    });
    let version =
        |state: &WindowState, cx: &App| state.explorer().unwrap().read(cx).version();
    fs::remove_dir_all(&cwd).unwrap();
    test.wait_for(cx, |window, _| !is_drawn(window, "a.txt"))
        .await;
    // Another change of the folder that is not there.
    let before = test.look(cx, version);
    fs::create_dir(&cwd).unwrap();
    fs::remove_dir(&cwd).unwrap();
    let later = std::time::Instant::now() + Duration::from_secs(2);
    test.wait_until(cx, |state, cx| {
        version(state, cx) > before || std::time::Instant::now() > later
    })
    .await;
    test.draw(cx);
    assert_eq!(told.borrow().len(), 1, "{:?}", told.borrow());
    test.capture.expect_errors(&["files failed"]);
}

#[gpui_kit::test]
fn a_file_that_cannot_be_shown_and_what_is_not_offered_are_no_fault(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    fs::write(cwd.join("b.png"), [0x89, b'P', b'N', b'G', 0xff]).unwrap();
    let test = open_real("real-refused", &[&cwd], cx);
    // Nobody can run workflows here. The window knows it and does not ask.
    assert!(!test.read(cx, window::WindowState::offers_workflows));
    let problems = test.capture.diagnostics.problems();
    let of_backend = problems
        .iter()
        .filter(|it| it.record["target"] == diagnostics::CALL);
    assert_eq!(of_backend.count(), 0);

    test.act(cx, |state, cx| state.open_file("b.png".into(), cx));
    let error = test.read_with(cx, |state, cx| {
        state.active_file(cx).unwrap().document.error().cloned()
    });
    let error = error.unwrap();
    assert_eq!(error.to_string(), "b.png is not a text file");
    test.capture.expect_errors(&[]);
}

/// Nobody would know why there is no completion.
#[gpui_kit::test]
async fn a_plugin_that_cannot_be_installed_for_a_file_is_told(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.rs"]);
    let list = disk.folder("plugins", &[]).join("index.toml");
    fs::write(&list, "[[plugin]]\n").unwrap();
    let files = Places {
        settings: paths::Directory::settings_path().unwrap(),
        keys: paths::Directory::keymap_path().unwrap(),
    };
    let folder = list.parent().unwrap().display();
    let setting = format!("[plugins]\nfolder = \"{folder}\"\n");
    fs::write(&files.settings, setting).unwrap();
    let world = LocalParts::new(open_store())
        .with_settings(Arc::new(SettingsFiles::new(files)));
    world.workspaces().add(&cwd).unwrap();
    let test = open_again(capture_all_threads("real-no-plugin"), world, cx);

    let told = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let told = told.clone();
        cx.subscribe(&test.state, move |_, notice: &Notice, _| {
            told.borrow_mut().push(notice.message.clone());
        })
        .detach();
    });
    test.open_file("a.rs", cx);
    let is_told = told.clone();
    test.wait_until(cx, move |_, _| !is_told.borrow().is_empty())
        .await;
    let told = told.borrow();
    assert!(told[0].contains("index.toml cannot be read"), "{told:?}");
    assert_eq!(told.len(), 1);
    test.capture.expect_errors(&[]);
}

impl Test<LocalParts> {
    /// Opens the file from the tree, as the user does.
    pub(super) fn open_file(&self, name: &str, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
        self.click_label(name, cx);
    }

    /// The text of the editor in sight.
    pub(super) fn text(&self, cx: &TestAppContext) -> String {
        self.read_with(cx, |state, cx| {
            let document = state.active_file(cx).unwrap().document.ready().unwrap();
            document.read(cx).text()
        })
    }

    /// The titles of the tabs of files. A file with something unsaved says so.
    pub(super) fn tabs(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update_window(self.window, |_, window, _| {
            let center = window.within("center-tabs");
            let tabs = center.find_all_by_role(gpui_kit::Role::Tab);
            let labels = tabs.iter().filter_map(|tab| tab.label());
            labels
                .skip(1)
                .map(std::string::ToString::to_string)
                .collect()
        })
        .unwrap()
    }

    pub(crate) fn close_window(&self, cx: &mut TestAppContext) -> bool {
        let mut cx = VisualTestContext::from_window(self.window, cx);
        cx.simulate_close()
    }
}

#[gpui_kit::test]
fn a_file_is_written_and_saved_by_the_keys(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.md", "b.md"]);
    let read = |name: &str| fs::read_to_string(cwd.join(name)).unwrap();
    let test = open_real("real-save", &[&cwd], cx);
    test.open_file("a.md", cx);
    // The editor has the focus right after the file was opened.
    test.write("x", cx);
    assert_eq!(test.text(cx), "xa.md");
    assert_eq!(test.tabs(cx), ["a.md, not saved"]);
    assert_eq!(test.count(("unsaved", 0usize), cx), 1);
    assert!(test.commands("Save", cx).contains(&"Save File".to_string()));
    test.press("cmd-s", cx);
    assert_eq!(read("a.md"), "xa.md");
    assert_eq!(test.tabs(cx), ["a.md"]);
    assert_eq!(test.count(("unsaved", 0usize), cx), 0);
    // There is nothing to save, so there is no command for it.
    let commands = test.commands("Save", cx);
    assert!(!commands.iter().any(|it| it.starts_with("Save")));

    // The text of a tab that is left stays, with its caret, and the keys go to the one in sight.
    test.click_center_tab(1, cx);
    test.write("y", cx);
    test.open_file("b.md", cx);
    test.write("z", cx);
    assert_eq!(test.tabs(cx), ["a.md, not saved", "b.md, not saved"]);
    test.click_center_tab(1, cx);
    test.write("!", cx);
    assert_eq!(test.text(cx), "xy!a.md");
    test.press("cmd-alt-s", cx);
    assert_eq!(
        (read("a.md"), read("b.md")),
        ("xy!a.md".into(), "zb.md".into())
    );
    // The keys of the window hold also where no editor is seen.
    test.click_center_tab(0, cx);
    test.press("cmd-shift-p", cx);
    assert_eq!(test.count("palette", cx), 1);
    test.press("escape", cx);
    test.click_center_tab(2, cx);
    test.press("cmd-w", cx);
    test.press("cmd-w", cx);
    assert_eq!(test.tabs(cx), [""; 0]);
    test.press("cmd-shift-p", cx);
    assert_eq!(test.count("palette", cx), 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_change_on_the_disk_waits_for_the_answer_when_a_text_is_unsaved(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.md"]);
    let read = || fs::read_to_string(cwd.join("a.md")).unwrap();
    let test = open_real("real-conflict", &[&cwd], cx);
    test.open_file("a.md", cx);
    write(&cwd, "a.md", "theirs");
    let shows = |text: &'static str, cx: &TestAppContext| test.text(cx) == text;
    // Nothing is unsaved, so the new text is simply there.
    while !shows("theirs", cx) {
        test.wait_until(cx, |state, cx| {
            state
                .active_file(cx)
                .is_some_and(|it| it.document.ready().is_some())
        })
        .await;
        std::thread::sleep(Duration::from_millis(10));
        test.draw(cx);
    }
    assert_eq!(test.count("file-trouble", cx), 0);
    assert_eq!(test.tabs(cx), ["a.md"]);

    let conflict = |text: &str| write(&cwd, "a.md", text);
    test.write("x", cx);
    conflict("one");
    test.wait_for(cx, |window, _| {
        !window.find_all("overwrite-file").is_empty()
    })
    .await;
    assert_eq!(test.tabs(cx), ["a.md (conflict), not saved"]);
    test.press("cmd-s", cx);
    assert_eq!(read(), "one", "the save was refused");
    test.click("overwrite-file", cx);
    assert_eq!(
        (read(), test.tabs(cx)),
        (test.text(cx), vec!["a.md".into()])
    );
    assert_eq!(test.count("file-trouble", cx), 0);

    // The save itself finds what nobody has told of yet.
    test.write("y", cx);
    conflict("two");
    test.press("cmd-s", cx);
    assert_eq!(
        (read().as_str(), test.count("file-trouble", cx)),
        ("two", 1)
    );
    let mine = test.text(cx);
    test.click("keep-file", cx);
    assert_eq!((read().as_str(), test.text(cx)), ("two", mine.clone()));
    assert_eq!(test.tabs(cx), ["a.md, not saved"]);
    test.press("cmd-s", cx);
    assert_eq!(read(), mine);

    test.write("z", cx);
    conflict("three");
    test.press("cmd-s", cx);
    test.click("load-file", cx);
    assert_eq!(
        (test.text(cx).as_str(), test.tabs(cx)),
        ("three", vec!["a.md".into()])
    );
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_switch_of_the_branch_changes_all_open_files(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let names: Vec<_> = (0..12).map(|number| format!("f{number}.md")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let cwd = disk.folder("app", &names);
    let test = open_real("real-branch", &[&cwd], cx);
    for name in &names {
        test.act(cx, |state, cx| state.open_file(name.to_string(), cx));
    }
    test.act(cx, |state, cx| state.select_tab(3, cx));
    test.write("x", cx);
    // Two are gone in the other branch.
    for (number, name) in names.iter().enumerate() {
        match number {
            0 | 1 => fs::remove_file(cwd.join(name)).unwrap(),
            _ => write(&cwd, name, "the other branch"),
        }
    }
    let texts = test.read_with(cx, |state, cx| {
        let files = state.tabs.iter().map(|tab| state.file_of(tab, cx).unwrap());
        files
            .map(|file| file.document.ready().unwrap().clone())
            .collect::<Vec<_>>()
    });
    let started = std::time::Instant::now();
    let is_done = |cx: &TestAppContext| {
        cx.read(|cx| {
            texts.iter().enumerate().all(|(number, document)| {
                let document = document.read(cx);
                let state = document.state();
                match number {
                    0 | 1 => state.trouble == Some(Trouble::Gone),
                    3 => state.trouble == Some(Trouble::Changed),
                    _ => document.text() == "the other branch" && !state.is_unsaved,
                }
            })
        })
    };
    while !is_done(cx) {
        assert!(started.elapsed() < LIMIT);
        std::thread::sleep(Duration::from_millis(10));
        test.draw(cx);
    }
    let tabs = test.tabs(cx);
    assert_eq!(tabs[0], "f0.md (deleted)");
    assert_eq!(tabs[3], "f3.md (conflict), not saved");
    assert_eq!(tabs[4], "f4.md");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_unsaved_tab_and_the_window_ask_before_they_close(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.md", "b.md"]);
    let read = |name: &str| fs::read_to_string(cwd.join(name)).unwrap();
    let test = open_real("real-close", &[&cwd], cx);
    let open_unsaved = |name: &str, cx: &mut TestAppContext| {
        test.open_file(name, cx);
        test.write("x", cx);
    };
    open_unsaved("a.md", cx);
    // The button of the tab and the key ask the same. Escape closes nothing.
    for answer in ["cancel-close", "escape"] {
        match answer {
            "escape" => test.press("cmd-w", cx),
            _ => test.click(("close-tab", 0usize), cx),
        }
        assert_eq!(test.count("save-files", cx), 1);
        match answer {
            "escape" => test.press("escape", cx),
            button => test.click(button, cx),
        }
        cx.executor().advance_clock(Duration::from_secs(1));
        test.draw(cx);
        assert_eq!(test.count("save-files", cx), 0, "{answer}");
        assert_eq!(test.tabs(cx), ["a.md, not saved"]);
    }
    test.press("cmd-w", cx);
    test.click("save-files", cx);
    assert_eq!((test.tabs(cx).len(), read("a.md")), (0, "xa.md".into()));
    open_unsaved("a.md", cx);
    test.press("cmd-w", cx);
    test.click("discard-files", cx);
    assert_eq!((test.tabs(cx).len(), read("a.md")), (0, "xa.md".into()));

    // The window asks about all of them at once, and a save that is refused keeps it open.
    open_unsaved("a.md", cx);
    open_unsaved("b.md", cx);
    assert!(!test.close_window(cx));
    test.draw(cx);
    write(&cwd, "a.md", "theirs");
    test.click("save-files", cx);
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(
        (read("a.md"), read("b.md")),
        ("theirs".into(), "xb.md".into())
    );
    assert_eq!(test.tabs(cx), ["a.md (conflict), not saved", "b.md"]);
    assert_eq!(test.count("file-trouble", cx), 1, "the tab is in sight");

    assert!(!test.close_window(cx));
    test.draw(cx);
    cx.update_window(test.window, |_, window, cx| {
        window.click("discard-files", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 0);
    assert_eq!(read("a.md"), "theirs");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_read_only_file_says_so_and_takes_no_letters(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.md"]);
    let allow = |mode| {
        let rights = fs::Permissions::from_mode(mode);
        fs::set_permissions(cwd.join("a.md"), rights).unwrap();
    };
    allow(0o444);
    let test = open_real("real-read-only", &[&cwd], cx);
    test.open_file("a.md", cx);
    assert_eq!(test.count("file-trouble", cx), 1);
    test.write("x", cx);
    assert_eq!(test.text(cx), "a.md");
    test.click("check-file", cx);
    assert_eq!(test.count("file-trouble", cx), 1);
    allow(0o644);
    test.click("check-file", cx);
    assert_eq!(test.count("file-trouble", cx), 0);
    test.click_center_tab(1, cx);
    test.act(cx, window::WindowState::select_page_tab);
    test.act(cx, |state, cx| state.select_tab(0, cx));
    test.write("x", cx);
    assert_eq!(test.text(cx), "xa.md");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn unsaved_files_outlive_the_folder_of_their_workspace(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.md"]);
    let test = open_real("real-folder-gone", &[&cwd], cx);
    test.open_file("a.md", cx);
    test.write("x", cx);
    let moved = cwd.with_file_name("moved");
    fs::rename(&cwd, &moved).unwrap();
    let look = |cx: &mut TestAppContext| {
        test.act(cx, WindowState::retry_workspaces);
    };
    look(cx);
    assert!(test.read(cx, |state| state.workspace.clone().unwrap().missing));
    assert_eq!(test.text(cx), "xa.md");
    assert_eq!(test.tabs(cx), ["a.md (deleted), not saved"]);
    fs::rename(&moved, &cwd).unwrap();
    look(cx);
    assert_eq!(test.tabs(cx), ["a.md, not saved"]);
    test.press("cmd-s", cx);
    assert_eq!(fs::read_to_string(cwd.join("a.md")).unwrap(), "xa.md");
    test.capture.expect_errors(&[]);
}

/// The names of the workspaces in the order of the list.
fn names(test: &Test<LocalParts>, cx: &TestAppContext) -> String {
    let names = test.workspaces(cx).into_iter().map(|it| it.name);
    names.collect::<Vec<_>>().join(" ")
}

fn shown_name(test: &Test<LocalParts>, cx: &TestAppContext) -> String {
    test.read(cx, |state| state.workspace.clone().unwrap().name)
}

#[gpui_kit::test]
async fn workspaces_and_the_last_one_are_there_after_a_restart(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let folders = ["a", "b", "c"].map(|name| disk.folder(name, &["x/y", "z"]));
    let test = open_real("real-restart", &[], cx);
    // The first start: there is nothing but the way to the first workspace.
    assert_eq!(test.count("add-first-workspace", cx), 1);
    assert_eq!(test.count_label("Explorer", cx), 0);
    for folder in &folders {
        test.run(AddWorkspace, cx);
        cx.simulate_path_prompt_response(|_| Some(vec![folder.clone()]));
        test.wait_for(cx, |_, state| {
            let name = folder.file_name().unwrap().to_str();
            state.workspace.as_ref().map(|it| it.name.as_str()) == name
        })
        .await;
    }
    // The change of the list is told by an event.
    test.wait_for_workspaces(cx, &["a", "b", "c"]).await;
    assert_eq!(test.count("add-first-workspace", cx), 0);
    let id =
        |index: usize, cx: &TestAppContext| test.workspaces(cx)[index].id.clone();
    let (a, b, c) = (id(0, cx), id(1, cx), id(2, cx));
    test.act(cx, |state, cx| {
        state.rename_workspace(a, "Shop".into(), cx).detach();
        state.move_workspace(c, true, cx);
    });
    test.wait_for_workspaces(cx, &["Shop", "c", "b"]).await;
    test.act(cx, |state, cx| state.remove_workspace(b, cx));
    test.wait_for_workspaces(cx, &["Shop", "c"]).await;
    assert!(folders[1].join("z").is_file(), "its folder stays");
    let c = test.workspaces(cx)[1].clone();
    test.act(cx, |state, cx| state.select_workspace(c, cx));
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    // The end of the application.
    test.act(cx, |state, cx| state.save_layout(cx).detach());
    let Test {
        capture,
        world,
        state,
        window,
        ..
    } = test;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(state);
    cx.run_until_parked();
    drop(world);

    let test = open_again(capture, LocalParts::new(open_store()), cx);
    assert_eq!(names(&test, cx), "Shop c");
    assert_eq!(shown_name(&test, cx), "c");
    assert_eq!(test.tree(cx), ["x", "z"]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn only_what_is_offered_is_shown_and_other_keys_do_nothing(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    commit_all(&cwd);
    let test = open_real("real-offered", &[&cwd], cx);
    let commands = test.commands("", cx);
    // The selected workspace is alone, so it has nowhere to move, and there is no file to close and
    // no place to go back to.
    assert_eq!(
        commands,
        [
            "New Project",
            "New Worktree",
            "Show Overview",
            "Show Explorer",
            "Search in Files",
            "Show Changes",
            "Show Pages",
            "Show Problems",
            "Toggle Sidebar",
            "Go to Workspace",
            "Add Workspace",
            "Rename Workspace",
            "Remove Workspace from the List",
        ]
    );
    // The list shows only so many, the last ones are below them.
    for below in ["Go to File", "Show Palette Modes"] {
        assert_eq!(test.commands(below, cx), [below]);
    }

    assert_eq!(test.count_label("Explorer", cx), 1);
    assert_eq!(test.count_label("Changes", cx), 1);
    for shown in [
        "branch",
        "problems",
        "browse-files",
        "add-workspace",
        "open-palette",
    ] {
        assert_eq!(test.count(shown, cx), 1, "{shown}");
    }
    // There the projects are, with pages or without.
    assert_eq!(test.count_label("Pages", cx), 1);
    assert_eq!(test.count_label("Workflows", cx), 0);
    let hidden = [
        "profile-switcher",
        "toggle-bottom",
        "thread-tabs",
        "new-thread",
        "run-task",
        "app-menu",
        "retry-projects",
        "retry-activity",
    ];
    for hidden in hidden {
        assert_eq!(test.count(hidden, cx), 0, "{hidden}");
    }
    let state = |cx: &TestAppContext| test.read(cx, |state| state.snapshot());
    let before = state(cx);
    for key in ["cmd-j", "cmd-alt-b", "cmd-n", "ctrl-shift-`", "cmd-,"] {
        test.press(key, cx);
        assert_eq!(state(cx), before, "{key}");
        assert_eq!(test.count("submit-form", cx), 0, "{key}");
    }

    // With a prefix that is not offered the palette lists what it can do.
    test.press("cmd-shift-p", cx);
    test.write("show explorer", cx);
    test.press("enter", cx);
    assert_eq!(test.tree(cx), ["a.txt"]);
    for query in ["@", "/", "?"] {
        test.press("cmd-p", cx);
        test.write(query, cx);
        for mode in [
            ">   Run a command",
            ":   Go to a project or another workspace",
        ] {
            assert_eq!(test.count_label(mode, cx), 1, "{query}: {mode}");
        }
        test.press("escape", cx);
        assert_eq!(test.count("palette", cx), 0);
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_workspace_whose_folder_is_gone_says_so_and_comes_back(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let [cwd, other] = ["app", "other"].map(|name| disk.folder(name, &["a.txt"]));
    let store = LocalParts::new(open_store());
    store.workspaces().add(&cwd).unwrap();
    store.workspaces().add(&other).unwrap();
    drop(store);
    let moved = cwd.with_file_name("moved");
    fs::rename(&cwd, &moved).unwrap();

    let world = LocalParts::new(open_store());
    let test = open_again(capture_all_threads("real-gone"), world, cx);
    assert_eq!(names(&test, cx), "app other");
    assert_eq!(test.count("retry-folder", cx), 1);
    assert_eq!(test.count_label("app, its folder is missing", cx), 1);
    // Nothing works over a folder that is not there, so nothing asks for it either.
    assert_eq!(test.count_label("Explorer", cx), 0);
    for hidden in ["branch", "thread-row", "browse-files"] {
        assert_eq!(test.count(hidden, cx), 0, "{hidden}");
    }
    test.click("retry-folder", cx);
    assert_eq!(test.count("retry-folder", cx), 1);

    fs::rename(&moved, &cwd).unwrap();
    test.click("retry-folder", cx);
    assert_eq!(test.count("retry-folder", cx), 0);
    assert_eq!(test.count_label("app, its folder is missing", cx), 0);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    assert_eq!(test.tree(cx), ["a.txt"]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_folder_that_is_a_workspace_is_refused_with_a_word(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    let test = open_real("real-twice", &[&cwd], cx);
    test.act(cx, |state, cx| state.add_workspace(cwd.clone(), cx));
    assert_eq!(names(&test, cx), "app");
    let mut problems = test.capture.diagnostics.problems();
    problems.retain(|it| it.record["target"] == diagnostics::CALL);
    let problems: Vec<_> = problems.iter().map(|it| it.summary()).collect();
    assert!(
        problems[0].contains("is a workspace already"),
        "{problems:?}"
    );
    test.capture.expect_errors(&[]);
}

/// A repository can have a hundred thousand files in `target`.
#[gpui_kit::test]
fn only_an_expanded_folder_is_read(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["src/deep/a.rs", "target/deep/b.o", "c.md"]);
    let other = disk.folder("other", &["d.md"]);
    let test = open_real("real-lazy", &[&cwd, &other], cx);
    test.activate(cx);
    let log = test.capture.diagnostics.run_file().to_path_buf();
    let read = || {
        let log = fs::read_to_string(&log).unwrap();
        log.matches("files is done").count()
    };
    assert_eq!((test.tree(cx).len(), read()), (3, 1));
    test.click_label("src", cx);
    assert_eq!((test.tree(cx).len(), read()), (4, 2));
    test.press("cmd-b", cx);
    let other = test.workspaces(cx)[1].clone();
    test.act(cx, |state, cx| state.select_workspace(other, cx));
    assert_eq!(read(), 2, "the panel is hidden");
    test.press("cmd-b", cx);
    assert_eq!((test.tree(cx), read()), (vec!["d.md".into()], 3));
    test.capture.expect_errors(&[]);
}

impl Test<LocalParts> {
    /// Waits for the end of the search and returns the files and the number of their matches.
    async fn found(&self, cx: &mut TestAppContext) -> (Vec<String>, usize) {
        self.wait_until(cx, |state, cx| {
            let contents = state.search().unwrap().contents.read(cx);
            matches!(contents.state(), State::Done { .. })
        })
        .await;
        self.contents(cx, |it| {
            let files = it.files().iter().map(|it| it.path.clone());
            (files.collect(), it.matches())
        })
    }
}

#[gpui_kit::test]
async fn text_is_found_in_the_files_of_the_disk_and_in_unsaved_ones(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.md", "src/b.rs", "target/c.rs"]);
    write(&cwd, ".gitignore", "/target");
    write(&cwd, "src/b.rs", "one\nčau žlutý kůň, žlutý\n");
    write(&cwd, "target/c.rs", "žlutý");
    commit_all(&cwd);
    let test = open_real("real-search", &[&cwd], cx);
    test.press("cmd-shift-f", cx);
    test.write("ŽLUTÝ", cx);
    test.wait_for_search(cx);
    assert_eq!(test.found(cx).await, (vec!["src/b.rs".to_string()], 2));
    test.expect_rest(cx);
    test.click("search-line-0-0", cx);
    assert_eq!(test.selected(cx), "žlutý");
    let editor = test.shown_editor(cx);
    let caret = cx.read(|cx| editor.read(cx).cursor_position());
    assert_eq!((caret.line, caret.character), (1, 9));

    // What was written and not saved is found, and what it took the place of is not.
    test.write("modrý", cx);
    test.press("cmd-shift-p", cx);
    test.press("escape", cx);
    test.search_plain("modrý kůň", cx);
    assert_eq!(test.found(cx).await, (vec!["src/b.rs".to_string()], 1));
    test.search_plain("žlutý", cx);
    assert_eq!(test.found(cx).await.1, 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_new_file_is_found_by_its_name(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["src/main.rs", "README.md"]);
    let test = open_real("real-find-files", &[&cwd], cx);
    let best = |state: &WindowState, cx: &gpui_kit::App| {
        let names = state.search().unwrap().names.read(cx);
        names.found().items().first().cloned()
    };
    test.press("cmd-p", cx);
    test.write("mai", cx);
    assert_eq!(test.look(cx, best).as_deref(), Some("src/main.rs"));
    // While the palette is open, and also while it is closed.
    write(&cwd, "mai.txt", "");
    test.wait_until(cx, |state, cx| {
        best(state, cx).as_deref() == Some("mai.txt")
    })
    .await;
    test.press("escape", cx);
    let version = test.look(cx, |it, cx| it.explorer().unwrap().read(cx).version());
    write(&cwd, "docs/new.md", "1\n2\n3");
    test.wait_until(cx, |it, cx| {
        it.explorer().unwrap().read(cx).version() > version
    })
    .await;
    test.press("cmd-p", cx);
    test.write("new:2", cx);
    test.press("enter", cx);
    let path = test.read(cx, |state| state.active_tab().unwrap().path.clone());
    assert_eq!(path, "docs/new.md");

    // The Explorer finds them too.
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    assert_eq!(test.count_label("Search files", cx), 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_window_over_a_real_folder_is_not_drawn_at_rest(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["src/a.rs", "b.md"]);
    commit_all(&cwd);
    let test = open_real("real-rest", &[&cwd], cx);
    test.act(cx, |state, cx| state.open_panel(Panel::FileExplorer, cx));
    test.click_label("b.md", cx);
    // The files that were made just now are told by the system with a delay, in real time.
    std::thread::sleep(Duration::from_secs(2));
    test.expect_rest(cx);
    std::thread::sleep(Duration::from_secs(1));
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn the_files_of_settings_and_keys_are_followed_on_the_disk(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt", "b.log"]);
    let files = Places {
        settings: paths::Directory::settings_path().unwrap(),
        keys: paths::Directory::keymap_path().unwrap(),
    };
    let (written, keys) = (files.settings.clone(), files.keys.clone());
    fs::write(&written, "[editor]\ntab-width = 8\n").unwrap();
    let world = LocalParts::new(open_store());
    world.workspaces().add(&cwd).unwrap();
    let world = Arc::new(world);
    let parts = Parts {
        workspaces: Arc::new(world.workspaces().clone()),
        projects: Arc::new(world.projects().clone()),
        worktrees: Arc::new(world.worktrees().clone()),
        settings: Some(Arc::new(SettingsFiles::new(files))),
        ..world.parts()
    };
    cx.executor().allow_parking();
    let test = open_over(capture_all_threads("real-settings"), world, parts, cx);
    let read = |test: &Test<LocalParts>, cx: &TestAppContext| {
        test.look(cx, |it, cx| it.settings(cx).clone())
    };
    assert_eq!(read(&test, cx).editor.tab_width, 8);

    // The file opens in the editor, and its save is a change as from any other program.
    test.act(cx, |it, cx| {
        it.open_file_of_settings(File::Settings, cx);
    });
    test.wait_until(cx, |it, cx| {
        it.active_file(cx)
            .is_some_and(|it| it.document.ready().is_some())
    })
    .await;
    test.write("[files]\nleft-out = [\"*.log\"]\n", cx);
    test.press("cmd-s", cx);
    test.wait_until(cx, |it, cx| it.settings(cx).files.left_out == ["*.log"])
        .await;
    test.find_files("b", cx);
    test.wait_until(cx, |it, cx| {
        let found = it.search().unwrap().names.read(cx).found();
        found.ready().is_some_and(std::vec::Vec::is_empty)
    })
    .await;

    fs::write(
        &keys,
        "[[keys]]\nkey = \"cmd-e\"\naction = \"aigent::ToggleSidebar\"\n",
    )
    .unwrap();
    test.wait_until(cx, |it, cx| {
        it.preferences().read(cx).configuration().keys.len() == 1
    })
    .await;
    test.press("cmd-e", cx);
    assert!(test.read(cx, |it| it.is_sidebar_collapsed));
    assert!(
        fs::read_to_string(&written)
            .unwrap()
            .contains("tab-width = 8")
    );
    test.capture.expect_errors(&[]);
}

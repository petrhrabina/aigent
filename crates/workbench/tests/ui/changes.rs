//! The changes in git in the window: the list, the diff, the commit, throwing away and the marks in
//! the editor. What holds for both worlds runs over both.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use diagnostics::capture_all_threads;
use document::{Copies, Document, Trouble};
use git::{ChangeKind, Staged};
use gpui_kit::component::RopeExt as _;
use gpui_kit::component::input::EditorState;
use window::LocalParts;
use workspace::Store as _;

use super::real::{Disk, open_again, open_store};
use super::*;

/// Far more than it takes on a busy computer. It is reached only when the thing never comes.
const LIMIT: Duration = Duration::from_secs(20);

/// The file that is changed at the start, and one that is not.
const CHANGED: &str = "Taskfile.yml";
const CLEAN: &str = "CLAUDE.md";

/// A window with the panel of changes over a folder where [`CHANGED`] is changed.
struct Start<B> {
    test: Test<B>,
    cwd: PathBuf,
    _disk: Option<Disk>,
}

/// What a test needs of a world besides its trait.
trait World: Sized + 'static {
    fn start(name: &str, cx: &mut TestAppContext) -> Start<Self>;

    /// Writes a file as another program does, `None` removes it.
    fn put(&self, cwd: &Path, path: &str, text: Option<&str>);

    fn on_disk(&self, cwd: &Path, path: &str) -> Option<String>;

    /// The next commit fails with these lines.
    fn refuse_commit(&self, cwd: &Path, lines: &str);

    fn allow_commit(&self, cwd: &Path);
}

impl World for FakeWorld {
    fn start(name: &str, cx: &mut TestAppContext) -> Start<Self> {
        // Nothing runs in this workspace, so the window comes to rest.
        let test = open(name, 4, cx);
        test.act(cx, |state, cx| state.open_panel(Panel::Changes, cx));
        let cwd = test.read(cx, |state| state.cwd().unwrap());
        let content = Copies::open(&*test.world, &cwd, CHANGED).unwrap().text;
        test.world
            .write_file(&cwd, CHANGED, Some(&format!("{content}changed\n")));
        test.draw(cx);
        Start {
            test,
            cwd,
            _disk: None,
        }
    }

    fn put(&self, cwd: &Path, path: &str, text: Option<&str>) {
        self.write_file(cwd, path, text);
    }

    fn on_disk(&self, cwd: &Path, path: &str) -> Option<String> {
        // The world knows files that nobody has written too.
        let opened = Copies::open(self, cwd, path);
        opened.ok().map(|opened| opened.text)
    }

    fn refuse_commit(&self, _: &Path, lines: &str) {
        self.refuse_next_commit(lines);
    }

    fn allow_commit(&self, _: &Path) {}
}

/// The text of the changed file in the last commit.
fn committed() -> String {
    (1..=300)
        .map(|line| format!("line {line}\n"))
        .collect::<Vec<_>>()
        .concat()
}

/// Git with none of the settings of the person who runs the tests, neither the program nor the library.
pub(super) fn without_git_settings() {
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
    for level in [
        git2::ConfigLevel::ProgramData,
        git2::ConfigLevel::System,
        git2::ConfigLevel::XDG,
        git2::ConfigLevel::Global,
    ] {
        #[expect(
            unsafe_code,
            reason = "git2 has only this unsafe call for where it looks for the settings, as libgit2 keeps the answer for the whole process. The test has a process of its own"
        )]
        // SAFETY: as above, and no repository was opened yet.
        unsafe { git2::opts::set_search_path(level, "") }.unwrap();
    }
}

/// Who commits in the repository.
pub(super) fn name_the_user(cwd: &Path) {
    let config = git2::Repository::open(cwd).unwrap().config();
    let mut config = config.unwrap();
    config.set_str("user.name", "Test").unwrap();
    config
        .set_str("user.email", "test@example.invalid")
        .unwrap();
}

impl World for LocalParts {
    fn start(name: &str, cx: &mut TestAppContext) -> Start<Self> {
        without_git_settings();
        let disk = Disk::new();
        let cwd = disk.folder("app", &[CLEAN]);
        fs::write(cwd.join(CHANGED), committed()).unwrap();
        super::real::commit_all(&cwd);
        name_the_user(&cwd);
        fs::write(cwd.join(CHANGED), committed().replace("line 9\n", "nine\n"))
            .unwrap();
        let world = LocalParts::new(open_store());
        world.workspaces().add(&cwd).unwrap();
        let test = open_again(capture_all_threads(name), world, cx);
        test.act(cx, |state, cx| state.open_panel(Panel::Changes, cx));
        let cwd = test.read(cx, |state| state.cwd().unwrap());
        Start {
            test,
            cwd,
            _disk: Some(disk),
        }
    }

    fn put(&self, cwd: &Path, path: &str, text: Option<&str>) {
        let path = cwd.join(path);
        match text {
            Some(text) => fs::write(path, text).unwrap(),
            None => fs::remove_file(path).unwrap(),
        }
    }

    fn on_disk(&self, cwd: &Path, path: &str) -> Option<String> {
        fs::read_to_string(cwd.join(path)).ok()
    }

    fn refuse_commit(&self, cwd: &Path, lines: &str) {
        let hook = cwd.join(".git/hooks/pre-commit");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        let script = format!("#!/bin/sh\ncat <<'END'\n{lines}\nEND\nexit 1\n");
        fs::write(&hook, script).unwrap();
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(hook, mode).unwrap();
    }

    fn allow_commit(&self, cwd: &Path) {
        fs::remove_file(cwd.join(".git/hooks/pre-commit")).unwrap();
    }
}

impl<B: World> Start<B> {
    /// Draws until it is so. The real world tells of the disk by itself and later.
    fn until(
        &self,
        what: &str,
        cx: &mut TestAppContext,
        is_so: impl Fn(&Test<B>, &mut TestAppContext) -> bool,
    ) {
        let started = std::time::Instant::now();
        loop {
            // The pause before the text is compared.
            cx.executor().advance_clock(Duration::from_millis(250));
            self.test.draw(cx);
            if is_so(&self.test, cx) {
                return;
            }
            assert!(started.elapsed() < LIMIT, "it never came: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn put(&self, path: &str, text: Option<&str>) {
        self.test.world.put(&self.cwd, path, text);
    }

    fn on_disk(&self, path: &str) -> Option<String> {
        self.test.world.on_disk(&self.cwd, path)
    }

    /// The changed files as the panel has them.
    fn listed(&self, cx: &TestAppContext) -> Vec<(String, ChangeKind, Staged)> {
        self.test.listed(cx)
    }

    fn row(&self, path: &str, cx: &TestAppContext) -> usize {
        let listed = self.listed(cx);
        listed.iter().position(|(it, ..)| it == path).unwrap()
    }

    /// Clicks on the button of the row, which is seen when the mouse is over it.
    fn ask_to_throw_away(&self, path: &str, cx: &mut TestAppContext) {
        let row = self.row(path, cx);
        cx.update_window(self.test.window, |_, window, cx| {
            window.hover(("change", row), cx);
        })
        .unwrap();
        self.test.draw(cx);
        self.test.click(("throw-away", row), cx);
        assert_eq!(self.test.count("throw-away-changes", cx), 1);
    }

    fn document(&self, cx: &TestAppContext) -> Entity<Document> {
        self.test.read_with(cx, |state, cx| {
            let file = state.active_file(cx).expect("a file is in sight");
            file.document.ready().unwrap().clone()
        })
    }

    fn text(&self, cx: &TestAppContext) -> String {
        let document = self.document(cx);
        cx.read(|cx| document.read(cx).text())
    }

    fn editor(&self, cx: &mut TestAppContext) -> Entity<EditorState> {
        let document = self.document(cx);
        cx.update_window(self.test.window, |_, window, cx| {
            document.update(cx, |it, cx| it.editor(window, cx, |editor| editor))
        })
        .unwrap()
    }

    /// The marks in the margin: the kinds and the lines from zero.
    fn marks(&self, cx: &mut TestAppContext) -> Vec<(char, usize)> {
        let (document, editor) = (self.document(cx), self.editor(cx));
        cx.read(|cx| {
            let text = editor.read(cx).text();
            let marks = document.read(cx).marked_changes(cx).into_iter();
            marks
                .map(|(kind, range)| (kind, text.offset_to_point(range.start).row))
                .collect()
        })
    }
}

impl<B> Test<B> {
    pub(super) fn listed(
        &self,
        cx: &TestAppContext,
    ) -> Vec<(String, ChangeKind, Staged)> {
        self.look(cx, |state, cx| {
            let git = state.git_status(cx);
            let changes = git.into_iter().flat_map(|git| &git.changes);
            changes
                .map(|it| (it.path.clone(), it.kind, it.staged))
                .collect()
        })
    }

    pub(super) fn has(&self, path: &str, cx: &TestAppContext) -> bool {
        self.listed(cx).iter().any(|(it, ..)| it == path)
    }

    /// The patch of the tab in sight, once it is here.
    pub(super) fn patch(&self, cx: &TestAppContext) -> String {
        self.look(cx, |state, cx| {
            let patch = state.active_diff(cx).and_then(|it| it.ready().cloned());
            patch.map_or_default(|it| it.text.clone())
        })
    }
}

fn a_change_is_read_and_committed<B: World>(name: &str, cx: &mut TestAppContext) {
    let start = B::start(name, cx);
    let test = &start.test;
    test.click(("change", start.row(CHANGED, cx)), cx);
    start.until("the diff", cx, |test, cx| !test.patch(cx).is_empty());
    let patch = test.patch(cx);
    assert!(patch.contains("+++ b/Taskfile.yml"), "{patch}");
    start.until("its lines", cx, |test, cx| test.count("source", cx) > 0);
    test.expect_rest(cx);

    // Another program writes the file, and the diff is of the new text.
    let content = start.on_disk(CHANGED).unwrap() + "from outside\n";
    start.put(CHANGED, Some(&content));
    start.until("the new text in the diff", cx, |test, cx| {
        test.patch(cx).contains("\n+from outside\n")
    });
    test.expect_rest(cx);

    // Nothing is checked and there is no message, so the button does nothing.
    test.click("commit", cx);
    assert!(test.has(CHANGED, cx));
    test.click("stage-all", cx);
    start.until("all is staged", cx, |test, cx| {
        test.listed(cx).iter().all(|it| it.2 == Staged::Yes)
    });
    test.click("commit-message", cx);
    test.write("From the window", cx);

    // A hook refuses it: what it said is in the panel, and the message and the index stay.
    test.world
        .refuse_commit(&start.cwd, "the tests\n2 of them failed");
    test.click("commit", cx);
    start.until("the refusal", cx, |test, cx| {
        test.count("commit-error", cx) == 1
    });
    assert!(test.has(CHANGED, cx));
    assert!(test.listed(cx).iter().all(|it| it.2 == Staged::Yes));
    test.world.allow_commit(&start.cwd);

    test.click("commit", cx);
    start.until("the commit", cx, |test, cx| test.listed(cx).is_empty());
    start.until("the end of the commit", cx, |test, cx| {
        test.look(cx, |state, cx| {
            let git = state.changes().unwrap().read(cx);
            !git.is_committing() && git.commit_error().is_none()
        })
    });
    // There is nothing to compare any more.
    assert!(test.read(cx, |state| state.tabs.is_empty()));
    assert_eq!(test.count("stage-all", cx), 0);
    assert_eq!(start.on_disk(CHANGED), Some(content));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_change_is_read_and_committed_in_the_mock(cx: &mut TestAppContext) {
    a_change_is_read_and_committed::<FakeWorld>("changes-commit", cx);
}

#[gpui_kit::test]
fn a_change_is_read_and_committed_for_real(cx: &mut TestAppContext) {
    a_change_is_read_and_committed::<LocalParts>("changes-commit-real", cx);
}

/// A line of git ends only by `\n`, a `\r` inside of it is a character as any other.
fn a_file_with_strange_ends_of_lines_has_a_diff<B: World>(
    name: &str,
    cx: &mut TestAppContext,
) {
    let start = B::start(name, cx);
    let test = &start.test;
    start.put(CHANGED, Some("a\r\nb\rc"));
    test.click(("change", start.row(CHANGED, cx)), cx);
    start.until("the diff", cx, |test, cx| {
        test.patch(cx).contains("+a\r\n+b\rc\n\\ No newline")
    });
    start.until("its lines", cx, |test, cx| test.count("source", cx) > 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_file_with_strange_ends_of_lines_has_a_diff_in_the_mock(
    cx: &mut TestAppContext,
) {
    a_file_with_strange_ends_of_lines_has_a_diff::<FakeWorld>("changes-ends", cx);
}

#[gpui_kit::test]
fn a_file_with_strange_ends_of_lines_has_a_diff_for_real(cx: &mut TestAppContext) {
    a_file_with_strange_ends_of_lines_has_a_diff::<LocalParts>(
        "changes-ends-real",
        cx,
    );
}

fn what_is_thrown_away_is_asked_about<B: World>(
    name: &str,
    cx: &mut TestAppContext,
) {
    let start = B::start(name, cx);
    let test = &start.test;
    let changed = start.on_disk(CHANGED).unwrap();

    // The file is open and all of it is on the disk.
    test.act(cx, |state, cx| state.open_file(CHANGED.into(), cx));
    start.ask_to_throw_away(CHANGED, cx);
    test.click("keep-changes", cx);
    assert_eq!(test.count("throw-away-changes", cx), 0);
    start.ask_to_throw_away(CHANGED, cx);
    // The key Enter answers with the way back.
    test.press("escape", cx);
    assert_eq!(test.count("throw-away-changes", cx), 0);
    assert_eq!(start.on_disk(CHANGED), Some(changed.clone()));
    start.ask_to_throw_away(CHANGED, cx);
    test.click("throw-away-changes", cx);
    start.until("the change is gone", cx, |test, cx| !test.has(CHANGED, cx));
    let committed = start.on_disk(CHANGED).unwrap();
    assert_ne!(committed, changed);
    start.until("the editor has it", cx, |test, cx| {
        test.read_with(cx, |state, cx| {
            let file = state.active_file(cx).unwrap().document.ready().unwrap();
            file.read(cx).text() == committed
        })
    });

    // What is written and not saved is in the editor only. It stays there, and says that the disk has
    // something else.
    start.put(CHANGED, Some(&changed));
    start.until("the change is back", cx, |test, cx| test.has(CHANGED, cx));
    start.until("the editor has it too", cx, |_, cx| {
        start.text(cx) == changed
    });
    start.editor(cx).update(cx, |editor, cx| {
        editor.set_selected_range(0..0, cx);
    });
    let editor = start.editor(cx);
    cx.update_window(test.window, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.insert("mine ", window, cx));
    })
    .unwrap();
    test.draw(cx);
    let mine = start.text(cx);
    assert!(mine.contains("mine "));
    start.ask_to_throw_away(CHANGED, cx);
    let unsaved = test.read(cx, |state| state.throw_away.clone().unwrap().unsaved);
    assert_eq!(unsaved, [CHANGED]);
    test.click("throw-away-changes", cx);
    start.until("the conflict is told", cx, |test, cx| {
        test.read_with(cx, |state, cx| {
            let state = &state.active_file(cx).unwrap().state;
            state.is_unsaved && state.trouble == Some(Trouble::Changed)
        })
    });
    assert_eq!(start.text(cx), mine);
    assert_eq!(start.on_disk(CHANGED), Some(committed));

    // A new file is in no commit, so nothing is left of it here.
    start.put("new.txt", Some("new"));
    start.until("the new file", cx, |test, cx| test.has("new.txt", cx));
    let kind = start.listed(cx)[start.row("new.txt", cx)].1;
    assert_eq!(kind, ChangeKind::Added);
    start.ask_to_throw_away("new.txt", cx);
    test.click("throw-away-changes", cx);
    start.until("it is gone", cx, |test, cx| !test.has("new.txt", cx));
    assert_eq!(start.on_disk("new.txt"), None);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn what_is_thrown_away_is_asked_about_in_the_mock(cx: &mut TestAppContext) {
    what_is_thrown_away_is_asked_about::<FakeWorld>("changes-throw", cx);
}

#[gpui_kit::test]
fn what_is_thrown_away_is_asked_about_for_real(cx: &mut TestAppContext) {
    what_is_thrown_away_is_asked_about::<LocalParts>("changes-throw-real", cx);
}

fn the_editor_marks_what_is_changed<B: World>(name: &str, cx: &mut TestAppContext) {
    let start = B::start(name, cx);
    let test = &start.test;
    // Three more lines on the disk: one is added, one other is changed and one is not there.
    test.act(cx, |state, cx| state.open_file(CLEAN.into(), cx));
    let before = "a\nb\nc\nd\ne\nf\ng\n";
    assert_eq!(start.marks(cx), []);
    assert_eq!(test.count("file-changes", cx), 0);

    // The text of the editor counts, not that of the disk.
    let committed = start.text(cx);
    let editor = start.editor(cx);
    let write = |text: &str, cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
                editor.insert(text, window, cx);
            });
        })
        .unwrap();
        test.draw(cx);
    };
    write(before, cx);
    start.until("the mark of new lines", cx, |_, cx| {
        start.marks(cx) == [('+', 0)]
    });
    test.press("cmd-s", cx);
    start.until("the file is listed", cx, |test, cx| test.has(CLEAN, cx));

    // The commit takes it, and the marks are of the new one.
    test.click(("stage", start.row(CLEAN, cx)), cx);
    start.until("it is staged", cx, |test, cx| {
        let staged =
            |it: &(String, ChangeKind, Staged)| it.0 == CLEAN && it.2 == Staged::Yes;
        test.listed(cx).iter().any(staged)
    });
    test.click("commit-message", cx);
    test.write("Letters", cx);
    test.click("commit", cx);
    start.until("the commit", cx, |test, cx| !test.has(CLEAN, cx));
    start.until("no marks", cx, |_, cx| start.marks(cx).is_empty());
    assert!(test.has(CHANGED, cx), "it was not checked");

    // One line is gone, another is changed.
    editor.update(cx, |editor, cx| editor.set_selected_range(2..4, cx));
    cx.update_window(test.window, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    })
    .unwrap();
    test.run(gpui_kit::component::input::Backspace, cx);
    editor.update(cx, |editor, cx| editor.set_selected_range(6..7, cx));
    test.run(gpui_kit::component::input::Backspace, cx);
    cx.update_window(test.window, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.insert("E", window, cx));
    })
    .unwrap();
    test.draw(cx);
    assert_eq!(start.text(cx), format!("a\nc\nd\nE\nf\ng\n{committed}"));
    start.until("both marks", cx, |_, cx| {
        start.marks(cx) == [('-', 1), ('~', 3)]
    });
    test.expect_rest(cx);

    // The keys go round.
    editor.update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
    let line =
        |cx: &TestAppContext| cx.read(|cx| editor.read(cx).cursor_position().line);
    let mut lines = Vec::new();
    for key in ["f7", "f7", "f7", "shift-f7"] {
        test.press(key, cx);
        lines.push(line(cx));
    }
    assert_eq!(lines, [1, 3, 1, 3]);

    // The diff has the text that is not saved, and a click on a line leads to it.
    test.click("file-changes", cx);
    start.until("the diff", cx, |test, cx| test.patch(cx).contains("\n+E\n"));
    start.until("its lines", cx, |test, cx| test.count("source", cx) > 0);
    editor.update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
    let place = cx
        .update_window(test.window, |_, window, _| {
            let lines = window.find_all("source").into_iter();
            let mut lines = lines.filter(|it| it.value() == Some("E"));
            lines.next_back().expect("the line is drawn").bounds()
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(test.window, cx);
    visual.simulate_click(place.center(), Modifiers::default());
    test.draw(&mut visual);
    let tab = test.read(cx, |state| state.active_tab().cloned().unwrap());
    assert_eq!((tab.path.as_str(), tab.kind), (CLEAN, TabKind::File));
    assert_eq!(line(cx), 3);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_editor_marks_what_is_changed_in_the_mock(cx: &mut TestAppContext) {
    the_editor_marks_what_is_changed::<FakeWorld>("changes-marks", cx);
}

#[gpui_kit::test]
fn the_editor_marks_what_is_changed_for_real(cx: &mut TestAppContext) {
    the_editor_marks_what_is_changed::<LocalParts>("changes-marks-real", cx);
}

fn a_diff_stays_in_its_place<B: World>(name: &str, cx: &mut TestAppContext) {
    let start = B::start(name, cx);
    let test = &start.test;
    // Not open any more, or the text of the open one would count.
    let committed = test.world.on_disk(&start.cwd, CLEAN).unwrap();
    let content = |above: &str| {
        let lines = (1..=400).map(|line| format!("row {line}\n"));
        above.to_string() + &lines.collect::<String>() + &committed
    };
    start.put(CLEAN, Some(&content("")));
    start.until("the file is changed", cx, |test, cx| test.has(CLEAN, cx));
    test.click(("change", start.row(CLEAN, cx)), cx);
    test.click("diff-unified", cx);
    let first = |cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, _| {
            let lines = window.find_all("source").into_iter();
            let lines = lines.map(|it| it.value().unwrap_or_default().to_string());
            lines.collect::<Vec<_>>()
        })
        .unwrap()
    };
    start.until("its lines", cx, |_, cx| {
        first(cx).contains(&"row 1".to_string())
    });

    // At the top the user sees what comes there.
    start.put(CLEAN, Some(&content("one\n")));
    start.until("the new line at the top", cx, |_, cx| {
        first(cx).contains(&"one".to_string())
    });

    // Further down the same lines stay.
    let place = cx
        .update_window(test.window, |_, window, _| {
            window.find_all("source")[5].bounds().center()
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(test.window, cx);
    visual.simulate_event(gpui_kit::ScrollEvent {
        position: place,
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-3000.))),
        ..Default::default()
    });
    test.draw(&mut visual);
    let before = first(cx);
    assert!(!before.contains(&"row 1".to_string()), "{before:?}");
    start.put(CLEAN, Some(&content("one\ntwo\nthree\n")));
    start.until("the next text", cx, |test, cx| {
        test.patch(cx).contains("\n+three\n")
    });
    let after = first(cx);
    let moved = before.iter().position(|it| after.first() == Some(it));
    assert!(
        moved.is_some_and(|rows| rows <= 2),
        "{:?} became {:?}",
        before.first(),
        after.first()
    );
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_diff_stays_in_its_place_in_the_mock(cx: &mut TestAppContext) {
    a_diff_stays_in_its_place::<FakeWorld>("changes-place", cx);
}

#[gpui_kit::test]
fn a_diff_stays_in_its_place_for_real(cx: &mut TestAppContext) {
    a_diff_stays_in_its_place::<LocalParts>("changes-place-real", cx);
}

fn a_file_changed_after_staging_is_staged_partly<B: World>(
    name: &str,
    cx: &mut TestAppContext,
) {
    let start = B::start(name, cx);
    let test = &start.test;
    let is = |staged: Staged| {
        move |test: &Test<B>, cx: &mut TestAppContext| {
            test.listed(cx) == [(CHANGED.into(), ChangeKind::Modified, staged)]
        }
    };
    test.click(("stage", 0usize), cx);
    start.until("it is staged", cx, is(Staged::Yes));
    let content = start.on_disk(CHANGED).unwrap() + "later\n";
    start.put(CHANGED, Some(&content));
    start.until("only a part is", cx, is(Staged::Partly));
    // The first click takes the rest too, the second one takes all out.
    test.click(("stage", 0usize), cx);
    start.until("all of it is", cx, is(Staged::Yes));
    test.click(("stage", 0usize), cx);
    start.until("nothing is", cx, is(Staged::No));

    // All of the changes one under the other, a file that is not in the commit too.
    start.put("new.txt", Some("new\n"));
    start.until("two files", cx, |test, cx| test.listed(cx).len() == 2);
    test.click("all-diffs", cx);
    start.until("both patches", cx, |test, cx| {
        let patch = test.patch(cx);
        patch.contains("+later\n") && patch.contains("+++ b/new.txt\n")
    });
    test.click("throw-away-all", cx);
    test.click("throw-away-changes", cx);
    start.until("nothing is left", cx, |test, cx| test.listed(cx).is_empty());
    assert!(test.read(cx, |state| state.tabs.is_empty()));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_file_changed_after_staging_is_staged_partly_in_the_mock(
    cx: &mut TestAppContext,
) {
    a_file_changed_after_staging_is_staged_partly::<FakeWorld>("changes-part", cx);
}

#[gpui_kit::test]
fn a_file_changed_after_staging_is_staged_partly_for_real(cx: &mut TestAppContext) {
    a_file_changed_after_staging_is_staged_partly::<LocalParts>(
        "changes-part-real",
        cx,
    );
}

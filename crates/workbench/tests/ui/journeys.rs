//! Long ways through the application, as a user goes: over the real parts in a home folder of the test,
//! with real git, `/bin/sh` and the stand-in for Claude Code. All is done by clicks, keys and writing, and
//! what is asserted is in sight. A test of one feature is in the other files, here is what is between them.

use std::cell::RefCell;
use std::ops::Deref;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ::settings::{LocalFiles as SettingsFiles, Places};
use ::transcript::{Item, ItemContent};
use diagnostics::capture_all_threads;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{Role, SharedString};
use plugin::test_support::{Repository, volt_that};
use process::Environment;
use serde_json::json;
use terminal::Programs;
use window::{LocalParts, Notice};
use workflow::Engine as _;

use super::changes::{name_the_user, without_git_settings};
use super::claude::World;
use super::real::{commit_all, open_again, open_store, write};
use super::terminals::{SCREEN, shell};
use super::*;

/// Far more than it takes on a busy computer. It is reached only when the thing never comes.
const LIMIT: Duration = Duration::from_secs(60);

/// All that the application stands on, which outlives its window.
struct Computer {
    world: World,
    programs: Programs,
    environment: Environment,
}

impl Computer {
    fn new() -> Self {
        without_git_settings();
        let world = World::new();
        let (programs, environment) = shell(&world.disk, "echo '{\"tasks\":[]}'");
        Self {
            world,
            programs,
            environment,
        }
    }

    /// A folder with these files, whose text is given, in a repository with all of them committed.
    fn repository(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let cwd = self.world.disk.folder(name, &[]).canonicalize().unwrap();
        for (path, text) in files {
            write(&cwd, path, text);
        }
        commit_all(&cwd);
        name_the_user(&cwd);
        cwd
    }

    fn settings() -> Places {
        Places {
            settings: paths::Directory::settings_path().unwrap(),
            keys: paths::Directory::keymap_path().unwrap(),
        }
    }

    /// The parts as `app` puts them together, but for the grammars from the network.
    fn parts(&self) -> LocalParts {
        let pages = page::Folders {
            pages: paths::Directory::pages_directory().unwrap(),
            of_projects: paths::Directory::PROJECT_PAGES.to_string(),
            schemas: paths::Directory::schema_directory().unwrap(),
        };
        let settings = Arc::new(SettingsFiles::new(Self::settings()));
        LocalParts::in_environment(open_store(), self.environment.clone())
            .with_programs(self.programs.clone())
            .with_pages(pages)
            .unwrap()
            .with_settings(settings)
            .with_claude(self.world.settings())
            .unwrap()
            .with_workflows()
            .unwrap()
    }

    fn start(&self, name: &str, cx: &mut TestAppContext) -> Journey {
        self.start_with(capture_all_threads(name), cx)
    }

    fn start_with(&self, capture: Capture, cx: &mut TestAppContext) -> Journey {
        Journey::over(open_again(capture, self.parts(), cx), cx)
    }
}

/// The window that the user goes through.
struct Journey {
    test: Test<LocalParts>,
    /// What the window has told, as `title: message`.
    told: Rc<RefCell<Vec<String>>>,
}

impl Deref for Journey {
    type Target = Test<LocalParts>;

    fn deref(&self) -> &Self::Target {
        &self.test
    }
}

impl Journey {
    fn over(test: Test<LocalParts>, cx: &mut TestAppContext) -> Self {
        let told = Rc::new(RefCell::new(Vec::new()));
        let taken = told.clone();
        cx.update(|cx| {
            cx.subscribe(&test.state, move |_, notice: &Notice, _| {
                let line = format!("{}: {}", notice.title, notice.message);
                taken.borrow_mut().push(line);
            })
            .detach();
        });
        // The keys go to the window in front.
        cx.update_window(test.window, |_, window, _| window.activate_window())
            .unwrap();
        Self { test, told }
    }

    /// What the window has told since the last time.
    fn take_told(&self) -> Vec<String> {
        self.told.take()
    }

    /// Draws until it is so. The clock of the window goes about as fast as that on the wall.
    fn until(
        &self,
        what: &str,
        cx: &mut TestAppContext,
        is_so: impl Fn(&Self, &mut TestAppContext) -> bool,
    ) {
        let started = Instant::now();
        loop {
            cx.executor().advance_clock(Duration::from_millis(30));
            self.draw(cx);
            if is_so(self, cx) {
                return;
            }
            assert!(
                started.elapsed() < LIMIT,
                "it never came: {what}\ntold: {:?}\nin sight: {:?}",
                self.told.borrow(),
                self.labels(cx)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn until_seen(&self, label: &str, cx: &mut TestAppContext) {
        self.until(label, cx, |it, cx| it.count_label(label, cx) > 0);
    }

    fn until_drawn(&self, id: &'static str, cx: &mut TestAppContext) {
        self.until(id, cx, |it, cx| it.count(id, cx) > 0);
    }

    fn until_on_screen(&self, text: &str, cx: &mut TestAppContext) {
        self.until(text, cx, |it, cx| it.screen(cx).contains(text));
    }

    /// The names of all that is in sight and has a name, for the message of a failure.
    fn labels(&self, cx: &mut TestAppContext) -> Vec<String> {
        let roles = [
            Role::Button,
            Role::Tab,
            Role::TreeItem,
            Role::ListBoxOption,
            Role::Label,
            Role::MenuItem,
        ];
        cx.update_window(self.window, |_, window, _| {
            let all = roles.iter().flat_map(|role| window.find_all_by_role(*role));
            let labels = all.filter_map(|it| it.label().map(ToString::to_string));
            labels.collect()
        })
        .unwrap()
    }

    /// Adds the folder as the user does, in the dialog of the system.
    fn add_workspace(&self, cwd: &Path, cx: &mut TestAppContext) {
        self.command("Add Workspace", cx);
        cx.simulate_path_prompt_response(|_| Some(vec![cwd.to_path_buf()]));
        let name = cwd.file_name().unwrap().to_str().unwrap().to_string();
        self.until("the workspace", cx, |it, cx| {
            it.read(cx, |state| {
                state.workspace.as_ref().is_some_and(|it| it.name == name)
            })
        });
    }

    /// Runs a command of the palette by its name.
    fn command(&self, name: &str, cx: &mut TestAppContext) {
        self.press("cmd-shift-p", cx);
        self.choose(name, name, cx);
    }

    /// Goes to a file by a part of its path.
    fn go_to_file(&self, typed: &str, path: &str, cx: &mut TestAppContext) {
        self.press("cmd-p", cx);
        self.choose(typed, path, cx);
        self.until("the file", cx, |it, cx| {
            it.look(cx, |state, cx| {
                let file = state.active_file(cx);
                file.is_some_and(|it| it.document.ready().is_some())
            })
        });
    }

    /// Writes into the open palette and confirms what is first, once it is this.
    fn choose(&self, typed: &str, first: &str, cx: &mut TestAppContext) {
        self.write(typed, cx);
        self.until(first, cx, |it, cx| {
            let options = cx.update_window(it.window, |_, window, _| {
                let options = window.find_all_by_role(Role::ListBoxOption);
                let label = options.first().and_then(|it| it.label());
                label.is_some_and(|it| it.starts_with(first))
            });
            options.unwrap()
        });
        self.press("enter", cx);
        assert_eq!(self.count("palette", cx), 0, "the palette is still open");
    }

    /// Writes a key after a key, each in an update of its own as the system gives them. In `write` all of
    /// them are in one: a field whose text is kept elsewhere is drawn before it has told of the change,
    /// and the old text comes back.
    fn write_as_the_system(&self, text: &str, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window, cx).simulate_input(text);
        self.draw(cx);
    }

    fn go_to_line(&self, place: &str, cx: &mut TestAppContext) {
        self.press("ctrl-g", cx);
        self.write(place, cx);
        self.press("enter", cx);
    }

    fn commit(&self, message: &str, cx: &mut TestAppContext) {
        self.press("ctrl-shift-g", cx);
        // It is there once git knows of what was saved a moment ago.
        self.until_drawn("stage-all", cx);
        self.click("stage-all", cx);
        self.click("commit-message", cx);
        self.write(message, cx);
        self.until("all is staged", cx, |it, cx| {
            let listed = it.listed(cx);
            !listed.is_empty() && listed.iter().all(|it| it.2 == git::Staged::Yes)
        });
        self.click("commit", cx);
        self.until("the commit", cx, |it, cx| it.listed(cx).is_empty());
    }

    /// Clicks with `cmd` on this text in the terminal.
    fn follow_link(&self, text: &str, cx: &mut TestAppContext) {
        let screen = self.screen(cx);
        let line = screen.lines().position(|it| it.starts_with(text));
        let line = u8::try_from(line.expect(&screen)).unwrap();
        cx.update_window(self.window, |_, window, cx| {
            let options = gpui_kit::test::ClickOptions::new()
                .with_offset(gpui_kit::point(
                    px(20.),
                    px(18. * f32::from(line) + 10.),
                ))
                .with_modifiers(Modifiers::command());
            window.click_with_options(SCREEN, options, cx);
        })
        .unwrap();
        self.draw(cx);
    }

    fn until_matches(&self, count: usize, cx: &mut TestAppContext) {
        self.until("the matches", cx, |it, cx| {
            it.contents(cx, |it| {
                it.matches() == count && matches!(it.state(), State::Done { .. })
            })
        });
    }

    /// What is written in the field for Claude.
    fn message(&self, cx: &mut TestAppContext) -> String {
        cx.update_window(self.window, |_, window, _| {
            let field = window.find_by_label("Message");
            field.value().unwrap_or_default().to_string()
        })
        .unwrap()
    }

    fn until_said(&self, answer: &str, cx: &mut TestAppContext) {
        self.until(answer, cx, |it, cx| {
            it.look(cx, |state, cx| state.conversation(cx).is_some())
                && it.answers(cx).last().is_some_and(|it| it.contains(answer))
        });
    }
}

fn on_disk(cwd: &Path, path: &str) -> String {
    fs::read_to_string(cwd.join(path)).unwrap()
}

#[gpui_kit::test]
fn from_the_first_start_to_the_first_commit(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository(
        "shop",
        &[
            ("src/main.rs", "fn main() {\n    one();\n}\n"),
            ("README.md", "# Shop\n"),
        ],
    );
    let test = computer.start("journey-first", cx);
    // There is nothing to put in a panel yet.
    assert_eq!((test.count("rail", cx), test.count("panel", cx)), (1, 0));
    test.click("add-first-workspace", cx);
    cx.simulate_path_prompt_response(|_| Some(vec![cwd.clone()]));
    test.until("the workspace", cx, |it, cx| {
        it.count("add-first-workspace", cx) == 0 && it.count_label("shop", cx) == 1
    });

    test.go_to_file("main", "src/main.rs", cx);
    assert_eq!(test.tabs(cx), ["main.rs"]);
    test.go_to_line("2:5", cx);
    test.write("// mine ", cx);
    assert_eq!(test.tabs(cx), ["main.rs, not saved"]);
    test.press("cmd-s", cx);
    assert_eq!(
        on_disk(&cwd, "src/main.rs"),
        "fn main() {\n    // mine one();\n}\n"
    );

    test.press("ctrl-shift-g", cx);
    test.until("the change", cx, |it, cx| {
        it.count(("change", 0usize), cx) == 1
    });
    test.click(("change", 0usize), cx);
    test.until("the diff", cx, |it, cx| {
        it.patch(cx).contains("+    // mine one();")
    });
    test.commit("The first one", cx);
    assert_eq!(test.count(("change", 0usize), cx), 0);
    assert_eq!(test.count("commit-error", cx), 0);
    // The diff has nothing to show any more, the file stays.
    assert_eq!(test.tabs(cx), ["main.rs"]);
    let repository = git2::Repository::open(&cwd).unwrap();
    let head = repository.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(head.message(), Ok("The first one\n"));

    // The field is empty for the next message.
    test.click("Explorer", cx);
    test.click("Changes", cx);
    test.click_center_tab(1, cx);
    test.write("x", cx);
    test.press("cmd-s", cx);
    test.commit("The second one", cx);
    let head = repository.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(head.message(), Ok("The second one\n"));
    test.expect_rest(cx);
    let committed = "Committed: The staged changes are in a new commit.";
    assert_eq!(test.take_told(), [committed; 2]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_error_in_the_terminal_is_mended_while_claude_writes(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository(
        "shop",
        &[
            ("src/total.rs", "one\ntwo\n  BAD here\nfour\n"),
            (
                "check.sh",
                "clear\nif grep -n BAD src/total.rs >found; then\n\
                 echo \"src/total.rs:$(cut -d: -f1 found):3 it is wrong\"\nelse echo all good; fi\nrm found\n",
            ),
        ],
    );
    let test = computer.start("journey-mend", cx);
    test.add_workspace(&cwd, cx);
    test.press("cmd-j", cx);
    test.until_on_screen("ready>", cx);
    test.type_line("sh check.sh", cx);
    test.until_on_screen("src/total.rs:3:3 it is wrong", cx);

    test.press("cmd-n", cx);
    test.send("write an answer that goes on", cx);
    test.until_said("goes on", cx);

    test.follow_link("src/total.rs:3:3", cx);
    test.until_seen("Ln 3, Col 3", cx);
    assert_eq!(test.tabs(cx), ["total.rs"]);
    test.press("cmd-shift-k", cx);
    test.press("cmd-s", cx);
    assert_eq!(on_disk(&cwd, "src/total.rs"), "one\ntwo\nfour\n");
    test.click(SCREEN, cx);
    test.type_line("sh check.sh", cx);
    test.until_on_screen("all good", cx);

    // Claude has not noticed anything of it.
    assert_eq!(test.count("stop-thread", cx), 1);
    test.click("stop-thread", cx);
    test.until("the stop", cx, |it, cx| it.count("stop-thread", cx) == 0);
    test.click_label("Message", cx);
    test.send("echo thanks", cx);
    test.until_said("thanks", cx);
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn what_is_found_is_changed_found_again_and_taken_back(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository(
        "shop",
        &[
            ("a.md", "price here\nand a price there\n"),
            ("b.md", "no such word\n"),
        ],
    );
    let test = computer.start("journey-search", cx);
    test.add_workspace(&cwd, cx);
    test.press("cmd-shift-f", cx);
    test.write("price", cx);
    test.until_matches(2, cx);
    test.click("search-line-0-1", cx);
    test.until_seen("Ln 2, Col 12", cx);
    assert_eq!(test.selected(cx), "price");
    test.write("cost", cx);
    assert_eq!(test.text(cx), "price here\nand a cost there\n");

    // It is found in what nobody has saved.
    test.press("cmd-shift-f", cx);
    test.press("cmd-a", cx);
    test.write("cost", cx);
    test.until_matches(1, cx);
    test.click("search-line-0-0", cx);
    test.until("the word", cx, |it, cx| it.selected(cx) == "cost");

    test.press("cmd-alt-f", cx);
    test.press("cmd-a", cx);
    test.write("here", cx);
    test.press("tab", cx);
    test.write("everywhere", cx);
    test.click("replace-all", cx);
    assert_eq!(test.text(cx), "price everywhere\nand a cost teverywhere\n");
    test.press("escape", cx);
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), "price here\nand a cost there\n");
    // The first letter has taken the place of what was selected, that is a step of its own.
    test.press("cmd-z", cx);
    test.press("cmd-z", cx);
    assert_eq!(test.text(cx), "price here\nand a price there\n");
    assert_eq!(test.tabs(cx), ["a.md"], "it is as on the disk");
    test.press("cmd-shift-z", cx);
    test.press("cmd-shift-z", cx);
    test.press("cmd-s", cx);
    assert_eq!(on_disk(&cwd, "a.md"), "price here\nand a cost there\n");
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

/// A switch closes the files of the workspace, so it asks about what is not saved. The terminals and the
/// threads go on, and what was not sent waits.
#[gpui_kit::test]
fn two_workspaces_keep_what_is_their_own(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let names = ["bakery", "garden"];
    let folders = names.map(|name| {
        let text = format!("of {name}\n");
        computer.repository(name, &[("notes.md", &text), (name, &text)])
    });
    let test = computer.start("journey-two", cx);
    let go_to = |name: &str, cx: &mut TestAppContext| {
        test.press("cmd-shift-p", cx);
        test.press("cmd-a", cx);
        test.choose(&format!(":{name}"), name, cx);
    };
    let is_in = |name: &'static str, cx: &mut TestAppContext| {
        test.until(name, cx, |it, cx| {
            it.read(cx, |state| {
                state.workspace.as_ref().is_some_and(|it| it.name == name)
            })
        });
    };
    for (name, cwd) in names.iter().zip(&folders) {
        test.add_workspace(cwd, cx);
        test.press("ctrl-shift-`", cx);
        test.until_on_screen("ready>", cx);
        test.type_line(&format!("echo {name}-$((6*7))"), cx);
        test.until_on_screen(&format!("{name}-42"), cx);
        test.press("cmd-n", cx);
        test.send(&format!("echo hello {name}"), cx);
        test.until_said(&format!("hello {name}"), cx);
        test.write(&format!("draft of {name}"), cx);
    }

    // Each has its text that is not saved, with the caret and the undo.
    for (from, to) in [(1, 0), (0, 1)] {
        let name = names[from];
        is_in(name, cx);
        test.go_to_file("notes", "notes.md", cx);
        test.press("cmd-right", cx);
        test.write(" mine", cx);
        go_to(names[to], cx);
        is_in(names[to], cx);
        assert!(test.question(cx).is_none());
    }
    for (from, to) in [(1, 0), (0, 1), (1, 0), (0, 1)] {
        let name = names[from];
        is_in(name, cx);
        assert_eq!(test.tabs(cx), ["notes.md, not saved"]);
        assert_eq!(test.text(cx), format!("of {name} mine\n"));
        test.click_center_tab(1, cx);
        test.press("cmd-z", cx);
        assert_eq!(test.text(cx), format!("of {name}\n"));
        test.write(" mine", cx);
        for (folder, name) in folders.iter().zip(names) {
            assert_eq!(on_disk(folder, "notes.md"), format!("of {name}\n"));
        }
        go_to(names[to], cx);

        let name = names[to];
        test.until("the thread", cx, |it, cx| {
            let tabs = it.look(cx, |state, cx| {
                let tabs = state.thread_tabs(cx).into_iter();
                tabs.map(|it| it.title.clone()).collect::<Vec<_>>()
            });
            tabs == [format!("echo hello {name}")]
        });
        assert_eq!(test.terminals(cx).len(), 1, "{name}");
        assert!(test.screen(cx).contains(&format!("{name}-42")));
        let thread = test.thread(name, cx);
        let shown = test.look(cx, |state, _| state.shown_thread().cloned());
        assert_eq!(shown, Some(thread));
        assert_eq!(test.answers(cx), [format!("hello {name}")]);
        assert_eq!(test.message(cx), format!("draft of {name}"));
        // The tools are over its folder.
        test.press("cmd-shift-e", cx);
        test.until("its files", cx, |it, cx| it.tree(cx) == [name, "notes.md"]);
    }
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_worktree_comes_and_goes_beside_unsaved_work(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository("shop", &[("a.md", "price of all\n")]);
    let test = computer.start("journey-worktree", cx);
    test.add_workspace(&cwd, cx);
    test.go_to_file("a.md", "a.md", cx);
    test.write("main ", cx);

    // The branch of the folder says that it is a repository, and then the menu offers worktrees.
    test.until("the repository", cx, |it, cx| {
        it.look(cx, WindowState::offers_worktrees)
    });
    test.add_from_menu("New worktree…", cx);
    test.write("prices", cx);
    test.click("submit-form", cx);
    let is_in = |name: &str, cx: &mut TestAppContext| {
        test.until(name, cx, |it, cx| {
            it.read(cx, |state| {
                state.workspace.as_ref().is_some_and(|it| it.name == name)
            })
        });
    };
    is_in("prices", cx);
    let worktree = test.only_worktree(cx);
    assert_eq!(worktree.cwd, cwd.join(".claude/worktrees/prices"));
    // Claude and the terminal are in its folder.
    test.press("cmd-n", cx);
    test.send("echo hello", cx);
    test.until_said("hello", cx);
    assert_eq!(test.detail(cx).thread.cwd, worktree.cwd);
    test.press("ctrl-shift-`", cx);
    test.until_on_screen("ready>", cx);
    test.type_line("basename $PWD", cx);
    test.until_on_screen("\nprices", cx);

    // The same path in the worktree is another file, with a tab of its own.
    test.go_to_file("a.md", "a.md", cx);
    assert_eq!(test.text(cx), "price of all\n");
    test.write("tree ", cx);
    test.press("cmd-s", cx);
    assert_eq!(on_disk(&worktree.cwd, "a.md"), "tree price of all\n");
    assert_eq!(on_disk(&cwd, "a.md"), "price of all\n");
    test.press("cmd-shift-f", cx);
    test.write("tree", cx);
    test.until_matches(1, cx);
    test.press("ctrl-shift-g", cx);
    test.until("the change", cx, |it, cx| it.has("a.md", cx));
    test.commit("In the worktree", cx);

    // The worktree goes with its tab, and what is not saved in the main folder stays.
    test.open_tab_menu("prices", cx);
    test.click_label("Delete worktree…", cx);
    test.until("the question", cx, |it, cx| it.question(cx).is_some());
    test.click("remove-worktree", cx);
    is_in("shop", cx);
    test.until("the end of the worktree", cx, |it, cx| {
        it.look(cx, |state, cx| state.worktrees(cx).items().is_empty())
    });
    assert!(!worktree.cwd.exists());
    assert_eq!(test.workspaces(cx).len(), 1);
    // Its thread is at the repository.
    test.thread("echo hello", cx);
    assert_eq!(test.tabs(cx), ["a.md, not saved"]);
    test.click_center_tab(1, cx);
    assert_eq!(test.text(cx), "main price of all\n");
    test.press("cmd-shift-f", cx);
    test.press("cmd-a", cx);
    test.write("main", cx);
    test.until_matches(1, cx);
    test.click_center_tab(1, cx);
    test.press("cmd-s", cx);
    test.press("ctrl-shift-g", cx);
    test.until("the change of the main folder", cx, |it, cx| {
        it.has("a.md", cx)
    });
    test.expect_rest(cx);
    let committed = "Committed: The staged changes are in a new commit.";
    let removed = "The worktree was deleted: Its threads stay.";
    assert_eq!(test.take_told(), [committed, removed]);
    test.capture.expect_errors(&[]);
}

/// From its first page to what Claude reads of it.
#[gpui_kit::test]
fn a_project_is_made_described_and_put_away(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository("shop", &[("a.md", "a\n")]);
    let test = computer.start("journey-project", cx);
    test.add_workspace(&cwd, cx);
    let until_page = |text: &str, cx: &mut TestAppContext| {
        test.until(text, cx, |it, cx| {
            it.look(cx, |state, cx| {
                let page = state.page(cx).and_then(|it| it.ready());
                page.is_some_and(|it| page::markdown(it).contains(text))
            })
        });
    };
    test.command("New Project", cx);
    test.write("Returns", cx);
    test.press("tab", cx);
    test.write("Goods that came back", cx);
    test.click("submit-form", cx);
    until_page("## Returns\n\nGoods that came back", cx);
    test.until_seen("About the project", cx);

    // The open page follows what is written about the project.
    test.right_click_label("Returns", cx);
    test.click_label("Rename and describe…", cx);
    test.press("cmd-a", cx);
    test.write("In/out", cx);
    test.click("submit-form", cx);
    until_page("## In/out", cx);

    test.press("cmd-n", cx);
    test.send(
        r#"tool read_page {"page":"projects/In%2Fout/project.mdx"}"#,
        cx,
    );
    test.until_said("Goods that came back", cx);

    test.right_click_label("In/out", cx);
    test.click_label("Archive…", cx);
    test.click("ok", cx);
    test.until_seen("No projects", cx);
    test.send("tool list_pages {}", cx);
    test.until_said("# Workspace", cx);
    let said = test.answers(cx).pop().unwrap();
    assert!(!said.contains("In/out"), "{said}");
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

/// A workflow checks the code against the page of a project, which is chosen before the start.
#[gpui_kit::test]
fn a_review_gets_the_page_of_a_project(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository("shop", &[("a.md", "a\n")]);
    let schemas = paths::Directory::schema_directory().unwrap();
    for (name, schema) in [
        (
            "asked",
            json!({ "type": "object", "required": ["page"],
                "properties": { "page": { "type": "string", "format": "page" } } }),
        ),
        (
            "findings",
            json!({ "type": "object", "required": ["title"],
                "properties": { "title": { "type": "string" } } }),
        ),
    ] {
        let path = schemas.join(format!("{name}.json"));
        fs::write(path, schema.to_string()).unwrap();
    }
    let test = computer.start("journey-review", cx);
    test.add_workspace(&cwd, cx);
    test.command("New Project", cx);
    test.write("Returns", cx);
    test.press("tab", cx);
    test.write("Goods that came back", cx);
    test.click("submit-form", cx);
    test.until_seen("About the project", cx);

    let workspace = test.read(cx, |state| state.workspace.clone().unwrap().id);
    let definition = json!({ "name": "Code review", "input": "asked", "steps": [{
        "id": "review", "brick": "agent", "from": ["run"], "input": "asked",
        "output": "findings", "record": {},
        "settings": { "instructions": r#"json {"title":"All is well"}"#,
            "model": "haiku", "folder": true, "tools": ["Read"] }
    }] });
    let engine = test.world.workflows().unwrap();
    let workflow = engine.save(&workspace, None, &definition).unwrap();
    test.act(cx, |state, cx| {
        let workflows = state.workflows().unwrap().clone();
        workflows.update(cx, |it, cx| it.show(Some(workspace.clone()), cx));
    });
    test.until("the workflow", cx, |it, cx| {
        it.look(cx, |state, cx| state.find_workflow(&workflow, cx).is_some())
    });
    test.act(cx, |state, cx| state.ask_to_start(workflow.clone(), cx));
    let field = SharedString::from("start/page");
    test.click(field, cx);
    test.write("returns", cx);
    test.until_seen("Returns: About the project", cx);
    test.click_label("Returns: About the project", cx);
    test.click("confirm-start", cx);
    test.until("the end of the run", cx, |it, cx| {
        it.look(cx, |state, cx| {
            let run = state.shown_run(cx);
            run.is_some_and(|it| it.state == workflow::State::Done)
        })
    });
    let run = test.look(cx, |state, cx| state.shown_run(cx).unwrap().id.clone());
    let run = engine.run(&run).unwrap();
    let input = json!({ "page": "projects/Returns/project.mdx" });
    assert_eq!(run.input, Some(input));
    let prompt = run.steps[0].calls[0].prompt.as_deref().unwrap();
    assert!(prompt.contains("Goods that came back"), "{prompt}");
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_settings_are_changed_broken_and_mended(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository("shop", &[("a.md", "one\n")]);
    let test = computer.start("journey-settings", cx);
    test.add_workspace(&cwd, cx);
    test.press("cmd-,", cx);
    test.click_label("Theme: Dark", cx);
    test.click_label("Light", cx);
    let size = |cx: &TestAppContext| cx.read(|cx| cx.theme().font_size);
    let theme =
        |cx: &TestAppContext| cx.read(|cx| cx.theme().theme_name().to_string());
    test.until("the theme", cx, |_, cx| theme(cx) == "Default Light");
    test.press("cmd-+", cx);
    let larger = size(cx);
    let file = Computer::settings().settings;
    let written = || fs::read_to_string(&file).unwrap_or_default();
    test.until("the file", cx, |_, _| {
        written().contains("theme = \"light\"") && written().contains("zoom")
    });

    // A key, in the file that the window opens.
    test.press("cmd-,", cx);
    test.click("open-keymap-file", cx);
    test.until("the file of the keys", cx, |it, cx| {
        it.look(cx, |state, cx| {
            let file = state.active_file(cx);
            file.is_some_and(|it| it.document.ready().is_some())
        })
    });
    test.press("cmd-down", cx);
    let key =
        "\n[[keys]]\nkey = \"ctrl-alt-b\"\naction = \"aigent::ToggleSidebar\"\n";
    test.write(key, cx);
    test.press("cmd-s", cx);
    test.until("the key", cx, |it, cx| {
        it.press("ctrl-alt-b", cx);
        it.read(cx, |state| state.is_sidebar_collapsed)
    });
    test.press("ctrl-alt-b", cx);
    assert!(!test.read(cx, |state| state.is_sidebar_collapsed));

    // Broken by hand: it is told once, all holds, and the window does not write over it.
    let good = written();
    fs::write(&file, format!("{good}\n[editor\n")).unwrap();
    test.until("the mistake", cx, |it, _| !it.told.borrow().is_empty());
    test.press("cmd-,", cx);
    test.press("cmd-+", cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    test.draw(cx);
    // It could not be written, so it does not hold.
    assert_eq!((theme(cx).as_str(), size(cx)), ("Default Light", larger));
    assert!(written().ends_with("[editor\n"));
    let told = test.take_told();
    assert!(
        told[0].starts_with("There is a mistake in settings.toml"),
        "{told:?}"
    );
    fs::write(&file, good.replace("light", "dark")).unwrap();
    test.until("the theme", cx, |_, cx| theme(cx) == "One Dark");
    test.press("cmd-0", cx);
    test.until("the size", cx, |_, cx| size(cx) == px(16.));
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_second_profile_is_written_used_and_taken_out(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository("shop", &[("a.md", "one\n")]);
    let test = computer.start("journey-profiles", cx);
    test.add_workspace(&cwd, cx);
    test.click("new-thread", cx);
    test.send("echo first", cx);
    test.until_said("first", cx);

    let folder = |name: &str| computer.world.disk.folder(name, &[]);
    let (ultra, work) = (folder("ultra"), folder("work"));
    let profile = |name: &str, folder: &Path| {
        let folder = folder.display();
        format!("[[claude.profiles]]\nname = '{name}'\nconfig_dir = '{folder}'\n")
    };
    let (ultra, file) = (profile("Ultra", &ultra), Computer::settings().settings);
    fs::write(&file, format!("{ultra}{}", profile("Work", &work))).unwrap();
    test.until("the profiles", cx, |it, cx| {
        it.look(cx, |state, cx| {
            let threads = state.threads().unwrap().read(cx);
            threads.profiles().items().len() == 2
        })
    });
    // The one that is open is of a folder without a profile now, and goes on.
    test.click_label("Message", cx);
    test.send("echo on", cx);
    test.until_said("on", cx);
    test.click("new-thread", cx);
    test.click_label("Work", cx);
    test.send("env CLAUDE_CONFIG_DIR", cx);
    test.until_said(work.to_str().unwrap(), cx);

    fs::write(&file, &ultra).unwrap();
    test.until("one profile", cx, |it, cx| {
        it.look(cx, |state, cx| {
            let threads = state.threads().unwrap().read(cx);
            threads.profiles().items().len() == 1
        })
    });
    test.send("echo still here", cx);
    test.until_said("still here", cx);
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

/// Where [`the_server_of_a_journey`] is asked to be a server.
const SERVER: &str = "AIGENT_TEST_JOURNEY_SERVER";

/// A language server, when a script starts this program as one: it marks each `BAD` in a file, and
/// formats a file to one line. As a test it has nothing to do.
#[test]
fn the_server_of_a_journey() {
    use std::io::{BufRead, Read, Write};

    if std::env::var_os(SERVER).is_none() {
        return;
    }
    let mut input = std::io::stdin().lock();
    // What a test prints is no part of the protocol, the server has the third output.
    let mut output = fs::File::options().write(true).open("/dev/fd/3").unwrap();
    let mut say = |message: serde_json::Value| {
        let text = message.to_string();
        write!(output, "Content-Length: {}\r\n\r\n{text}", text.len()).unwrap();
    };
    let mut length = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).unwrap() == 0 {
            return;
        }
        if let Some(count) = line.strip_prefix("Content-Length: ") {
            length = count.trim().parse().unwrap();
        }
        if line != "\r\n" {
            continue;
        }
        let mut body = vec![0; length];
        input.read_exact(&mut body).unwrap();
        let message: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let (id, params) = (&message["id"], &message["params"]);
        let document = &params["textDocument"];
        let text = match message["method"].as_str() {
            Some("initialize") => {
                let can = json!({ "textDocumentSync": 1, "documentFormattingProvider": true });
                let result = json!({ "capabilities": can });
                say(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
                continue;
            }
            Some("textDocument/formatting") => {
                let place = |line| json!({ "line": line, "character": 0 });
                let range = json!({ "start": place(0), "end": place(100) });
                let edit = json!([{ "range": range, "newText": "formatted\n" }]);
                say(json!({ "jsonrpc": "2.0", "id": id, "result": edit }));
                continue;
            }
            Some("shutdown") => {
                say(json!({ "jsonrpc": "2.0", "id": id, "result": null }));
                continue;
            }
            Some("exit") => return,
            Some("textDocument/didOpen") => &document["text"],
            Some("textDocument/didChange") => &params["contentChanges"][0]["text"],
            _ => continue,
        };
        let lines = text.as_str().unwrap().lines().enumerate();
        let marks = lines.filter_map(|(line, text)| {
            let column = text.find("BAD")?;
            let place = |column| json!({ "line": line, "character": column });
            let range = json!({ "start": place(column), "end": place(column + 3) });
            Some(json!({ "range": range, "severity": 1, "message": "it is bad" }))
        });
        let marks: Vec<_> = marks.collect();
        let params = json!({ "uri": document["uri"], "diagnostics": marks });
        let method = "textDocument/publishDiagnostics";
        say(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }
}

/// A repository of plugins with one for Rust, which starts that server.
fn plugins(computer: &Computer) -> PathBuf {
    let folder = computer.world.disk.folder("plugins", &["server"]);
    let script = folder.join("server");
    let program = std::env::current_exe().unwrap();
    let test = concat!("journeys::", "the_server_of_a_journey");
    let lines = format!(
        "#!/bin/sh\nexport {SERVER}=1\nexec '{}' --exact {test} 3>&1 >/dev/null\n",
        program.display()
    );
    fs::write(&script, lines).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let start = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "host/startLspServer",
        "params": {
            "serverUri": format!("file://{}", script.display()),
            "serverArgs": [],
            "documentSelector": [{ "language": "rust" }],
            "options": null,
        },
    })
    .to_string();
    let then = format!(
        "(call $write (i32.const 1) (i32.const 5000) (i32.const {}))\n(call $host_handle_rpc)",
        start.len()
    );
    let wat = volt_that("wasi_snapshot_preview1", 1, &[(5000, &start)], &then);
    Repository::new(&folder).add_volt("rust", &["rust"], "", &wat);
    folder
}

#[gpui_kit::test]
fn a_plugin_is_installed_by_a_file_and_leaves_with_its_server(
    cx: &mut TestAppContext,
) {
    let computer = Computer::new();
    let folder = plugins(&computer);
    let cwd = computer.repository("shop", &[("a.rs", "fine\nBAD\n")]);
    let test = computer.start("journey-plugin", cx);
    test.add_workspace(&cwd, cx);
    test.press("cmd-,", cx);
    test.click_label("Plugins", cx);
    test.until("the notice", cx, |it, cx| {
        it.count("plugins-notice", cx) == 1
    });
    test.click_label("Folder of plugins", cx);
    test.write_as_the_system(folder.to_str().unwrap(), cx);
    let button = |action: &str| SharedString::from(format!("{action}-test.rust"));
    let until = |action: &str, cx: &mut TestAppContext| {
        test.until(action, cx, |it, cx| it.count(button(action), cx) == 1);
    };
    until("install", cx);
    let errors = |it: &Journey, cx: &TestAppContext| {
        it.look(cx, |state, cx| state.code_problems(cx).unwrap().errors)
    };

    test.go_to_file("a.rs", "a.rs", cx);
    test.until("the problem", cx, |it, cx| errors(it, cx) == 1);
    test.go_to_line("2:1", cx);
    test.press("cmd-shift-k", cx);
    test.until("no problem", cx, |it, cx| errors(it, cx) == 0);
    test.press("alt-shift-f", cx);
    test.until("the format", cx, |it, cx| it.text(cx) == "formatted\n");
    test.press("cmd-z", cx);
    test.press("cmd-z", cx);
    test.until("the problem again", cx, |it, cx| errors(it, cx) == 1);

    test.press("cmd-,", cx);
    test.click(button("turn-off"), cx);
    until("turn-on", cx);
    test.until("no word of the server", cx, |it, cx| errors(it, cx) == 0);
    test.click(button("turn-on"), cx);
    until("turn-off", cx);
    test.click_center_tab(1, cx);
    test.until("the server is back", cx, |it, cx| errors(it, cx) == 1);

    test.press("cmd-,", cx);
    test.click(button("remove"), cx);
    test.press("enter", cx);
    until("install", cx);
    test.until("no word of the server", cx, |it, cx| errors(it, cx) == 0);
    test.click_center_tab(1, cx);
    test.press("alt-shift-f", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    test.draw(cx);
    assert_eq!(test.text(cx), "fine\nBAD\n");
    // It does not come back with the next file.
    test.press("cmd-w", cx);
    test.go_to_file("a.rs", "a.rs", cx);
    test.press("cmd-,", cx);
    until("install", cx);
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn all_is_where_it_was_after_the_end(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository("shop", &[("a.md", "a\n"), ("b.md", "b\n")]);
    let test = computer.start("journey-end", cx);
    test.add_workspace(&cwd, cx);
    for name in ["a.md", "b.md"] {
        test.go_to_file(name, name, cx);
        test.write("mine ", cx);
    }
    test.press("cmd-j", cx);
    test.until_on_screen("ready>", cx);
    test.press("cmd-d", cx);
    test.until_on_screen("ready>", cx);
    test.press("cmd-t", cx);
    test.until_on_screen("ready>", cx);
    test.type_line("sleep 100", cx);
    test.press("cmd-n", cx);
    test.send("write what goes on", cx);
    test.until_said("goes on", cx);
    test.write("not sent", cx);
    test.press("ctrl-shift-g", cx);

    // It asks about all of it at once, and an answer that closes nothing leaves all as it was.
    test.press("cmd-q", cx);
    let question = test.question(cx).unwrap();
    assert_eq!(question.files, ["a.md", "b.md"]);
    assert_eq!((question.threads.len(), question.programs.len()), (1, 1));
    test.press("escape", cx);
    assert_eq!(test.question(cx), None);
    assert_eq!(test.count("stop-thread", cx), 1);
    test.press("cmd-q", cx);
    cx.update_window(test.window, |_, window, cx| window.click("save-files", cx))
        .unwrap();
    let started = Instant::now();
    while !cx.windows().is_empty() {
        assert!(started.elapsed() < LIMIT, "the window did not close");
        cx.executor().advance_clock(Duration::from_millis(30));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        (on_disk(&cwd, "a.md"), on_disk(&cwd, "b.md")),
        ("mine a\n".into(), "mine b\n".into())
    );
    let Journey { test, told } = test;
    assert_eq!(told.take(), [""; 0]);
    // As `app` does it.
    test.state.update(cx, |state, cx| {
        state.save_waiting(cx).detach();
        state.end(cx);
    });
    let Test {
        capture,
        world,
        state,
        ..
    } = test;
    drop(state);
    cx.run_until_parked();
    drop(world);

    let test = computer.start_with(capture, cx);
    test.until_on_screen("ready>", cx);
    assert_eq!(test.terminals(cx).len(), 3);
    test.read_with(cx, |state, cx| {
        assert_eq!(state.workspace.as_ref().unwrap().name, "shop");
        assert_eq!(state.shown_panel(cx), Some(Panel::Changes));
        assert!(state.is_bottom_open && state.is_thread_open);
    });
    test.until("the changes", cx, |it, cx| it.listed(cx).len() == 2);
    assert_eq!(test.message(cx), "not sent");
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn what_fails_is_told_once_and_the_window_goes_on(cx: &mut TestAppContext) {
    let computer = Computer::new();
    let cwd = computer.repository("shop", &[("a.md", "a\n"), ("src/b.md", "b\n")]);
    let other = computer.repository("other", &[("c.md", "c\n")]);
    let test = computer.start("journey-fails", cx);
    test.add_workspace(&other, cx);
    test.add_workspace(&cwd, cx);

    // A file that nobody may read.
    let rights = |mode| {
        let rights = fs::Permissions::from_mode(mode);
        fs::set_permissions(cwd.join("a.md"), rights).unwrap();
    };
    rights(0o000);
    test.open_file("a.md", cx);
    test.until("the refusal", cx, |it, cx| {
        it.look(cx, |state, cx| {
            state
                .active_file(cx)
                .is_some_and(|it| it.document.error().is_some())
        })
    });
    let told = test.take_told();
    assert_eq!(told.len(), 1, "{told:?}");
    rights(0o644);
    test.press("cmd-w", cx);
    test.open_file("a.md", cx);
    test.write("mine ", cx);
    test.press("cmd-s", cx);
    assert_eq!(on_disk(&cwd, "a.md"), "mine a\n");

    // Another git holds the index.
    let lock = cwd.join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    test.press("ctrl-shift-g", cx);
    test.until("the change", cx, |it, cx| it.has("a.md", cx));
    test.click("stage-all", cx);
    test.until("the word of git", cx, |it, _| !it.told.borrow().is_empty());
    fs::remove_file(&lock).unwrap();
    let told = test.take_told();
    assert_eq!(told.len(), 1, "{told:?}");
    test.commit("After the lock", cx);
    assert_eq!(
        test.take_told(),
        ["Committed: The staged changes are in a new commit."]
    );

    // The shell is killed, the next one starts.
    test.press("cmd-j", cx);
    test.until_on_screen("ready>", cx);
    test.type_line("kill -9 $$", cx);
    test.until_drawn("terminal-end", cx);
    assert_eq!(test.take_told(), [""; 0], "the terminal itself says it");
    test.press("cmd-t", cx);
    test.until_on_screen("ready>", cx);
    test.type_line("echo on-$((1+1))", cx);
    test.until_on_screen("on-2", cx);

    // Claude dies in an answer.
    test.press("cmd-n", cx);
    test.send("crash", cx);
    test.until("the end of Claude", cx, |it, cx| {
        it.look(cx, |state, cx| {
            let detail = state.conversation(cx);
            detail.is_some_and(|it| it.thread.status == ThreadStatus::Failed)
        })
    });
    test.press("cmd-a", cx);
    test.send("echo alive", cx);
    test.until_said("alive", cx);
    // The conversation in sight says it, so there is no notification.
    let items = test.detail(cx).items;
    let is_error = |it: &&Arc<Item>| matches!(it.content, ItemContent::Error(_));
    assert_eq!(items.iter().filter(is_error).count(), 1);
    assert_eq!(test.take_told(), [""; 0]);

    // The folder goes under all of it.
    fs::rename(&cwd, cwd.with_file_name("gone")).unwrap();
    test.press("cmd-shift-e", cx);
    test.until("the files are gone", cx, |it, cx| {
        !it.tree(cx).contains(&"a.md".into())
    });
    cx.executor().advance_clock(Duration::from_secs(5));
    test.draw(cx);
    let told = test.take_told();
    assert_eq!(told.len(), 1, "{told:?}");
    test.press("cmd-shift-p", cx);
    test.press("cmd-a", cx);
    test.choose(":other", "other", cx);
    test.go_to_file("c.md", "c.md", cx);
    assert_eq!(test.text(cx), "c\n");
    // The editor has the only text of the file that went with the folder.
    test.act(cx, |state, cx| assert!(!state.close_window(cx)));
    assert_eq!(test.question(cx).unwrap().files, ["a.md in shop"]);
    test.press("escape", cx);
    test.expect_rest(cx);
    assert_eq!(test.take_told(), [""; 0]);
    test.capture.expect_errors(&[
        "open failed: The file a.md cannot be read",
        "the thread failed",
        "files failed",
    ]);
}

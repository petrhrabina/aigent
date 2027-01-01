//! A user who does anything that can be done, over the mock world. After each step the window draws, nothing
//! has panicked and nothing has failed but what the world has broken on purpose. At the end it comes to rest.

use std::cell::RefCell;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::test::TestQueryExt as _;
use gpui_kit::{
    ElementId, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, px,
};
use proptest::prelude::*;

use document::FileId;
use window::EditorTab;

use super::*;

/// What the world has broken on purpose, and what is a fault of what the user wrote.
const EXPECTED: [&str; 5] = [
    // The file `locked.txt` of each workspace.
    "The file locked.txt cannot be read: permission denied",
    // The world has its settings in memory, so there is no file of them to open.
    "toml cannot be written: unsupported",
    // One thread has a lock on its archive.
    "The thread “Thread with a locked archive” cannot be archived",
    // The threads of one workspace fail at the first reading.
    "The threads cannot be loaded: cannot read ~/.claude/projects",
    // Two workspaces have a page that is no text.
    "rollback.mdx cannot be read: stream did not contain valid UTF-8",
];

/// The platform of the tests panics when it is asked for these, they are of macOS: Finder, the Dock, the size
/// of the window and the hiding of applications. By the name of the action and by the label in a menu.
const OF_MACOS: [&str; 16] = [
    "aigent::Minimize",
    "Minimize",
    "aigent::ZoomWindow",
    "Zoom",
    "aigent::HideAigent",
    "aigent::HideOthers",
    "aigent::ShowOthers",
    "aigent::ShowInFinder",
    "aigent::ShowLog",
    "Hide Aigent",
    "Hide Others",
    "Show All",
    "Show File in Finder",
    "Show Log in Finder",
    "Show in Finder",
    "Show Log",
];

/// The buttons that answer a question of the window or of Claude.
const ANSWERS: [&str; 24] = [
    "allow",
    "allow-always",
    "cancel-close",
    "cancel-form",
    "cancel-start",
    "cancel-turn",
    "check-file",
    "confirm-start",
    "discard-files",
    "end-threads",
    "keep-changes",
    "keep-mine",
    "load-from-disk",
    "ok",
    "cancel",
    "overwrite",
    "reject",
    "remove-worktree",
    "remove-worktree-and-branch",
    "save-files",
    "send-answers",
    "submit-form",
    "throw-away-changes",
    "dismiss-commit-error",
];

/// Keys that every field, list and dialog knows. Those of the window are in the keymap.
const PLAIN_KEYS: [&str; 16] = [
    "enter",
    "escape",
    "tab",
    "shift-tab",
    "up",
    "down",
    "left",
    "right",
    "shift-down",
    "backspace",
    "cmd-a",
    "cmd-c",
    "cmd-v",
    "cmd-x",
    "cmd-z",
    "cmd-shift-z",
];

/// One thing that the user or the world around does.
#[derive(Clone)]
enum Act {
    Wait(Duration),
    Click {
        what: String,
        at: Point<Pixels>,
        button: MouseButton,
        count: usize,
    },
    /// The keys one after another, such as `cmd-k cmd-s`.
    Press(String),
    /// By the palette, the keys one after another.
    GoToFile(&'static str),
    /// A command by the name of its action, as from the palette.
    Run(String),
    Write(String),
    /// In the dialog of the system.
    ChooseFolder(Option<PathBuf>),
    /// Another program deletes the worktree over the folder, or makes one with this branch there.
    DeleteWorktree(PathBuf),
    MakeWorktree {
        main: PathBuf,
        branch: &'static str,
    },
    /// Another program writes the file, `None` removes it.
    Change {
        cwd: PathBuf,
        path: String,
        text: Option<String>,
    },
    WriteSettings(&'static str),
    Resize(f32, f32),
    Zoom(f64),
}

impl Act {
    /// The same for an element that has moved.
    fn name(&self) -> String {
        match self {
            Self::Click {
                what,
                button,
                count,
                ..
            } => format!("{what} {button:?} {count}"),
            other => format!("{other:?}"),
        }
    }

    /// Whether it is an answer to the question about unsaved texts: a button of the dialog, or the key of
    /// the one that is chosen in it.
    fn can_close_unsaved(&self) -> bool {
        const BUTTONS: [&str; 4] = [
            "discard-files ",
            "save-files ",
            "remove-worktree ",
            "remove-worktree-and-branch ",
        ];
        match self {
            Self::Click { what, .. } => {
                BUTTONS.iter().any(|it| what.starts_with(it))
            }
            Self::Press(key) => key == "enter",
            _ => false,
        }
    }
}

/// As a person would tell it.
impl fmt::Debug for Act {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wait(time) => write!(f, "waits {time:?}"),
            Self::Click {
                what,
                at,
                button,
                count,
            } => {
                write!(f, "clicks on {what} at {at:?}, {button:?}, {count} times")
            }
            Self::Press(keys) => write!(f, "presses {keys}"),
            Self::GoToFile(path) => write!(f, "goes to {path} by the palette"),
            Self::Run(action) => write!(f, "runs {action}"),
            Self::Write(text) => write!(f, "writes {text:?}"),
            Self::ChooseFolder(folder) => write!(f, "chooses the folder {folder:?}"),
            Self::DeleteWorktree(cwd) => {
                write!(f, "another program deletes the worktree {}", cwd.display())
            }
            Self::MakeWorktree { main, branch } => {
                write!(f, "another program makes {branch} in {}", main.display())
            }
            Self::Change { path, text, .. } => {
                write!(f, "another program writes {text:?} to {path}")
            }
            Self::WriteSettings(text) => {
                write!(f, "another program writes {text:?} to settings.toml")
            }
            Self::Resize(width, height) => {
                write!(f, "makes the window {width} x {height}")
            }
            Self::Zoom(zoom) => write!(f, "makes the letters {zoom} times larger"),
        }
    }
}

/// Which of the acts that can be done now it is, so a step never has nothing to do. It is the act whose name
/// fits the number best, not the one at some place: once a step before it is left out, the same act is chosen
/// as long as it is there. A failure would not shrink otherwise.
#[derive(Clone, Copy, Debug)]
struct Step(u64);

impl Step {
    fn fits(self, name: impl Hash) -> u64 {
        let mut hasher = DefaultHasher::new();
        (self.0, name).hash(&mut hasher);
        hasher.finish()
    }
}

fn step() -> impl Strategy<Value = Step> {
    any::<u64>().no_shrink().prop_map(Step)
}

/// The kinds of what can be done now: the name of the kind, how often it is to be chosen, and its acts.
fn possible(
    test: &Test,
    cx: &mut TestAppContext,
) -> Vec<(&'static str, usize, Vec<Act>)> {
    let waits = [100, 1_000, 60_000].map(|it| Act::Wait(Duration::from_millis(it)));
    let clicks = clicks(test, cx);
    let answers: Vec<_> = clicks
        .iter()
        .filter(|(id, _)| ANSWERS.contains(&id.as_str()))
        .map(|(_, act)| act.clone())
        .chain(
            cx.did_prompt_for_paths()
                .then(|| folders(test, cx))
                .into_iter()
                .flatten()
                .map(Act::ChooseFolder),
        )
        .collect();
    let others = clicks.iter().flat_map(|(_, act)| {
        let with = |other: MouseButton, times: usize| match act.clone() {
            Act::Click { what, at, .. } => Act::Click {
                what,
                at,
                button: other,
                count: times,
            },
            act => act,
        };
        [with(MouseButton::Right, 1), with(MouseButton::Left, 2)]
    });
    let others: Vec<_> = others.filter(|it| !zooms_window(it, test, cx)).collect();
    let texts = [
        "a",
        "x y",
        "fn main() {",
        "ěšč",
        "🦭",
        "@",
        ">",
        ":",
        "#a",
        "+3",
        "/",
        "*",
        "?",
        "=",
        "%",
        "12",
        "\"",
        "echo hi",
        "ask me",
    ];
    let texts = texts.map(|it| Act::Write(it.to_string()));
    let plain = PLAIN_KEYS.map(|it| Act::Press(it.to_string()));
    let sizes = [(720., 480.), (900., 600.), (1440., 900.), (2560., 1440.)];
    let sizes = sizes.map(|(width, height)| Act::Resize(width, height));
    vec![
        ("wait", 6, waits.to_vec()),
        (
            "click",
            30,
            clicks.into_iter().map(|(_, act)| act).collect(),
        ),
        ("answer", 12, answers),
        ("other click", 6, others),
        ("command", 14, commands(test, cx)),
        ("file", 8, files(test, cx)),
        ("plain key", 10, plain.to_vec()),
        ("key", 10, keys()),
        ("text", 10, texts.to_vec()),
        ("change", 5, changes(test, cx)),
        ("worktree", 4, worktrees(test, cx)),
        ("size", 2, sizes.to_vec()),
        ("zoom", 1, [0.5, 1., 1.5, 3.].map(Act::Zoom).to_vec()),
    ]
}

/// Whether the kit would zoom the window by it: by two clicks on the title bar, but not on a Mac, where the
/// system does it. The platform of the tests panics when it is asked for that.
fn zooms_window(act: &Act, test: &Test, cx: &mut TestAppContext) -> bool {
    let Act::Click { at, count: 2, .. } = act else {
        return false;
    };
    cx.update_window(test.window, |_, window, _| {
        let mut elements = window.elements().into_iter();
        elements.any(|it| {
            let id = it.path().last().map_or_default(ElementId::to_string);
            id == "title-bar" && it.bounds().contains(at)
        })
    })
    .unwrap()
}

/// A click on each element that is drawn and can be asked for, with the last part of its id.
fn clicks(test: &Test, cx: &mut TestAppContext) -> Vec<(String, Act)> {
    cx.update_window(test.window, |_, window, _| {
        let size = window.viewport_size();
        let is_reached = |at: Point<Pixels>| {
            at.x >= px(0.)
                && at.y >= px(0.)
                && at.x < size.width
                && at.y < size.height
        };
        let elements = window.elements().into_iter();
        let elements = elements.filter(|it| {
            let label = it.label().unwrap_or_default();
            it.visible()
                && is_reached(it.bounds().center())
                && !OF_MACOS.contains(&label)
        });
        let clicks = elements.map(|it| {
            let id = it.path().last().map_or_default(ElementId::to_string);
            let label = it.label().unwrap_or_default();
            let click = Act::Click {
                what: format!("{id} {label:?}"),
                at: it.bounds().center(),
                button: MouseButton::Left,
                count: 1,
            };
            (id, click)
        });
        clicks.collect()
    })
    .unwrap()
}

/// The commands that do something from where the user is.
fn commands(test: &Test, cx: &mut TestAppContext) -> Vec<Act> {
    cx.update_window(test.window, |_, window, cx| {
        let commands = workbench::command_keys(window, cx).into_iter();
        let commands = commands.filter(|it| !OF_MACOS.contains(&&*it.action));
        let commands = commands.filter(|it| {
            let action = cx.build_action(&it.action, None).unwrap();
            window.is_action_available(action.as_ref(), cx)
        });
        commands.map(|it| Act::Run(it.action.to_string())).collect()
    })
    .unwrap()
}

/// The keys of the window.
fn keys() -> Vec<Act> {
    let rows = ::settings::default_keys().into_iter();
    let rows = rows.filter(|it| !OF_MACOS.contains(&it.action.as_str()));
    rows.map(|it| Act::Press(it.key)).collect()
}

/// Files that each workspace has, where the palette can be opened.
fn files(test: &Test, cx: &mut TestAppContext) -> Vec<Act> {
    let can_open = cx.update_window(test.window, |_, window, cx| {
        window.is_action_available(&OpenPalette, cx)
    });
    let files = ["README.md", "Taskfile.yml", "CLAUDE.md", "locked.txt"];
    let files = files.map(Act::GoToFile);
    if can_open.unwrap() {
        files.to_vec()
    } else {
        Vec::new()
    }
}

/// What another program can do to the files that are open, to one that need not be, and to the settings.
fn changes(test: &Test, cx: &TestAppContext) -> Vec<Act> {
    let settings = [
        "",
        "[window]\ntheme = \"light\"\n",
        "[editor]\nformat_on_save = true\nautosave_delay = 1000\n",
        "[editor]\ntab-width = 2\n",
        "[[claude.profiles]]\nname = \"Ultra\"\nconfig_dir = \"~/.claude\"\n\
         [[claude.profiles]]\nname = \"Work\"\nconfig_dir = \"~/.claude-work\"\n\
         presets = [\"Plan\"]\n",
        "[editor\n",
        "[window]\nfont_size = \"big\"\n",
    ];
    let settings = settings.map(Act::WriteSettings);
    let files: Vec<_> = test.read(cx, |state| {
        let open = state.tabs.iter().filter(|it| it.kind == TabKind::File);
        let open = open.map(|it| (it.cwd.clone(), it.path.clone()));
        open.chain(state.cwd().map(|cwd| (cwd, "new.md".to_string())))
            .collect()
    });
    let texts = [Some(""), Some("other\n"), Some("a\r\nb\rc"), None];
    let files = files.into_iter().flat_map(|(cwd, path)| {
        texts.map(|text| Act::Change {
            cwd: cwd.clone(),
            path: path.clone(),
            text: text.map(str::to_string),
        })
    });
    files.chain(settings).collect()
}

/// What the user can choose in the dialog of the system: nothing, any folder, and one that is a worktree.
fn folders(test: &Test, cx: &TestAppContext) -> Vec<Option<PathBuf>> {
    let worktrees = test.look(cx, |state, cx| {
        let all = state.worktrees(cx).items().iter().take(2);
        all.map(|it| Some(it.cwd.clone())).collect::<Vec<_>>()
    });
    let plain = ["/code/shop", "/code/mill"].map(|it| Some(it.into()));
    [None].into_iter().chain(plain).chain(worktrees).collect()
}

/// What another program can do to the worktrees of the repository in sight.
fn worktrees(test: &Test, cx: &TestAppContext) -> Vec<Act> {
    test.look(cx, |state, cx| {
        let all = state.worktrees(cx).items().iter();
        let deleted = all.map(|it| Act::DeleteWorktree(it.cwd.clone()));
        let main = state.workspace.as_ref().map(|it| it.main.clone());
        let made = main.map(|main| Act::MakeWorktree {
            main,
            branch: "by-claude",
        });
        deleted.chain(made).collect()
    })
}

/// The step as an act that can be done now.
fn choose(step: Step, test: &Test, cx: &mut TestAppContext) -> Act {
    let possible = possible(test, cx).into_iter();
    // A kind has as many tickets as it is to be chosen often, one with no act has none.
    let kind = possible.max_by_key(|(kind, often, acts)| {
        let tickets = if acts.is_empty() { 0 } else { *often };
        (0..tickets).map(|it| step.fits((*kind, it))).max()
    });
    let (_, _, acts) = kind.expect("there are kinds");
    let act = acts.into_iter().max_by_key(|it| step.fits(it.name()));
    act.expect("the user can always wait, so a kind with an act was chosen")
}

fn perform(act: &Act, test: &Test, cx: &mut TestAppContext) {
    match act {
        Act::Wait(time) => {
            test.world.skip(*time);
            cx.executor().advance_clock(*time);
        }
        Act::Click {
            at, button, count, ..
        } => {
            let mut cx = VisualTestContext::from_window(test.window, cx);
            let modifiers = Modifiers::default();
            cx.simulate_mouse_move(*at, None, modifiers);
            for click_count in 1..=*count {
                // A press can close the window or what was under the mouse.
                if cx.windows().is_empty() {
                    return;
                }
                cx.simulate_event(MouseDownEvent {
                    button: *button,
                    position: *at,
                    modifiers,
                    click_count,
                    first_mouse: false,
                });
                if cx.windows().is_empty() {
                    return;
                }
                cx.simulate_event(MouseUpEvent {
                    button: *button,
                    position: *at,
                    modifiers,
                    click_count,
                });
            }
        }
        Act::Press(keys) => {
            for key in keys.split(' ') {
                cx.simulate_keystrokes(test.window, key);
            }
        }
        Act::GoToFile(path) => {
            perform(&Act::Press("cmd-p".to_string()), test, cx);
            perform(&Act::Write((*path).to_string()), test, cx);
            perform(&Act::Wait(Duration::from_millis(300)), test, cx);
            perform(&Act::Press("enter".to_string()), test, cx);
        }
        Act::Run(action) => {
            cx.update_window(test.window, |_, window, cx| {
                let action = cx.build_action(action, None).unwrap();
                window.dispatch_action(action, cx);
            })
            .unwrap();
        }
        Act::Write(letters) => {
            for letter in letters.chars().map(|it| it.to_string()) {
                let key = if letter == " " { "space" } else { &letter };
                cx.simulate_keystrokes(test.window, key);
            }
        }
        Act::ChooseFolder(folder) => {
            let folder = folder.clone().map(|it| vec![it]);
            cx.simulate_path_prompt_response(|_| folder);
        }
        Act::Change { cwd, path, text } => {
            test.world.write_file(cwd, path, text.as_deref());
        }
        Act::DeleteWorktree(cwd) => {
            let main = test.read(cx, |it| it.workspace.clone().unwrap().main);
            let store: &dyn worktree::Store = test.world.as_ref();
            let id = worktree::WorktreeId::new(cwd.to_string_lossy());
            // git refuses it where something works, and then it stays.
            if let Ok(loss) = store.loss(&main, &id) {
                store.remove(&main, &id, &loss, false).unwrap();
            }
        }
        Act::MakeWorktree { main, branch } => {
            let new = worktree::New {
                main: main.clone(),
                branch: (*branch).to_string(),
                from: None,
                folder: None,
            };
            let store: &dyn worktree::Store = test.world.as_ref();
            // The second one is refused.
            if let Err(error) = store.add(&new) {
                assert!(diagnostics::Failure::is_refusal(&error), "{error}");
            }
        }
        Act::WriteSettings(all) => test.world.write_settings(all),
        Act::Resize(width, height) => test.resize(*width, *height, cx),
        Act::Zoom(zoom) => test.zoom(*zoom, cx),
    }
    cx.run_until_parked();
}

fn expect_no_other_error(test: &Test) {
    let problems = test.capture.diagnostics.problems();
    let errors = problems.iter().filter(|it| it.level() != "WARN");
    let errors: Vec<_> = errors
        .map(|it| it.summary())
        .filter(|it| !EXPECTED.iter().any(|part| it.contains(part)))
        .collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:#?}");
}

/// Claude and the runs come to their ends or to a question. What is at work turns its wheel, so the window
/// rests only after that.
fn let_work_end(test: &Test, cx: &mut TestAppContext) {
    let works = |cx: &TestAppContext| {
        test.look(cx, |state, cx| {
            // The tab of a workspace out of sight has the wheel too.
            let busy = Conversations::busy(test.world.as_ref());
            let mut busy = busy.iter();
            busy.any(|(_, it)| it.status == ThreadStatus::Working)
                || state.running_run(cx).is_some()
        })
    };
    let mut left = 60;
    while works(cx) {
        assert!(left > 0, "Claude or a workflow works for ever");
        left -= 1;
        perform(&Act::Wait(Duration::from_secs(60)), test, cx);
        test.draw(cx);
    }
}

/// The files whose text is only in the editor, those of the workspaces out of sight too.
fn unsaved(test: &Test, cx: &TestAppContext) -> Vec<FileId> {
    test.look(cx, |state, cx| {
        let files = state.documents().unwrap().read(cx).files();
        let files = files.filter(|(_, it)| it.state.is_unsaved);
        files.map(|(id, _)| id.clone()).collect()
    })
}

/// Goes through the steps and writes down each act before it is done. When the window is closed, the
/// application starts again over the same world.
fn go(workspace: usize, steps: &[Step], done: &RefCell<Vec<Act>>) {
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    // One that asks for a page before its start and has another in the context.
    let mut review = super::workflows::review();
    review["steps"][0]["settings"]["context"] =
        serde_json::json!([{ "page": "projects/Remove ACP/task.mdx" }]);
    let aigent = workspace::WorkspaceId::new("aigent");
    workflow::Engine::save(world.as_ref(), &aigent, None, &review).unwrap();
    let mut left = steps;
    let mut is_first = true;
    while is_first || !left.is_empty() {
        let cx = &mut TestAppContext::single();
        let test = open_over(capture("chance"), world.clone(), world.parts(), cx);
        if is_first {
            test.act(cx, |state, cx| {
                let workspace = state.workspaces(cx).items()[workspace].clone();
                state.select_workspace(workspace, cx);
            });
        }
        is_first = false;
        test.activate(cx);
        left = go_until_closed(&test, left, done, cx);
    }
}

/// Returns the steps that are left when the window is closed.
fn go_until_closed<'a>(
    test: &Test,
    steps: &'a [Step],
    done: &RefCell<Vec<Act>>,
    cx: &mut TestAppContext,
) -> &'a [Step] {
    for (index, step) in steps.iter().enumerate() {
        let act = choose(*step, test, cx);
        done.borrow_mut().push(act.clone());
        let before = unsaved(test, cx);
        perform(&act, test, cx);
        let is_closed = cx.windows().is_empty();
        let is_open = |file: &FileId| {
            test.look(cx, |state, cx| {
                // Without a tab nobody would be asked about it.
                state.documents().unwrap().read(cx).file(file).is_some()
                    && state.has_tab(&EditorTab::of(file.clone()))
            })
        };
        let mut lost = before.iter().filter(|it| is_closed || !is_open(it));
        let lost = lost.next();
        assert!(
            lost.is_none() || act.can_close_unsaved(),
            "{lost:?} was closed with a text that is not saved and nobody was asked"
        );
        if is_closed {
            expect_no_other_error(test);
            return &steps[index + 1..];
        }
        test.draw(cx);
        assert_eq!(test.count("rail", cx), 1, "the rail is always in sight");
        expect_no_other_error(test);
    }
    let_work_end(test, cx);
    test.expect_rest(cx);
    expect_no_other_error(test);
    &[]
}

mod properties {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

    use proptest::test_runner::{
        Config, FileFailurePersistence, TestError, TestRunner,
    };

    use super::*;

    /// One walk takes as long as thousands of inputs of a pure function, so there are fewer of them than
    /// `PROPTEST_CASES` says.
    const FEWER: u32 = 1000;

    /// Without that variable the walks of one test fit into a minute.
    const LEAST: u32 = 4;

    /// In milliseconds. By then few steps are left.
    const SHRINKING: u32 = 120_000;

    #[test]
    fn whatever_the_user_does_the_window_goes_on() {
        let config = Config::default();
        let config = Config {
            cases: config.cases.div_ceil(FEWER).max(LEAST),
            // Next to this file, which the usual way does not find for a test like this.
            failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/ui/chance.proptest-regressions"
                ),
            ))),
            source_file: Some(file!()),
            max_shrink_time: SHRINKING,
            ..config
        };
        // In parts, as a failure shrinks first by whole parts of the outer list. It can shrink to one step.
        let part = prop::collection::vec(step(), 1..=10);
        let walk = (0..6_usize, prop::collection::vec(part, 1..=16));
        let (walks, steps) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        // The acts of the last walk that has failed, which is the shortest one.
        let failed = RefCell::new(Vec::new());
        let fault = RefCell::new(None);
        let result = TestRunner::new(config).run(&walk, |(workspace, input)| {
            let done = RefCell::new(Vec::new());
            let end = catch_unwind(AssertUnwindSafe(|| {
                go(workspace, &input.concat(), &done);
            }));
            walks.set(walks.get() + 1);
            steps.set(steps.get() + done.borrow().len());
            if let Err(why) = end {
                // The shorter walk has to fail by the same, or the first fault would be forgotten.
                let said = why.downcast_ref::<String>().cloned();
                let said = said.unwrap_or_else(|| "a panic".to_string());
                if *fault.borrow_mut().get_or_insert(said.clone()) != said {
                    return Ok(());
                }
                failed.replace(done.into_inner());
                resume_unwind(why);
            }
            Ok(())
        });
        println!("{} walks, {} steps", walks.get(), steps.get());
        match result {
            Ok(()) => {}
            // The input is only numbers, the acts say what they were.
            Err(TestError::Fail(why, (workspace, _))) => panic!(
                "{why}\nIn the workspace {workspace} the user: {:#?}",
                failed.borrow()
            ),
            Err(error) => panic!("{error}"),
        }
    }
}

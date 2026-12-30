//! Measures how fast the editor is with a large file over the real backend: opening it, one key,
//! one frame of scrolling, an undo, and a key while something is searched for. It draws the whole
//! window with real fonts and without showing it, so the time of the graphics card is not in the
//! numbers.
//!
//! A step is what the thread of the window does. What waits for another thread in the application is
//! counted on its own, as *after*.
//!
//! The names that begin with `diff` are diffs of large files. LONG in `diff_view` comes from them.
//!
//! `cargo run --release -p workbench --example large [-- part of a name]`

use std::cell::RefCell;
use std::env;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_state::{AppState, Layout, Parts};
use backend::LocalBackend;
use db::Database;
use explorer::LocalFiles;
use git::LocalRepositories;
use gpui_kit::component::RopeExt as _;
use gpui_kit::component::diff::{DiffFile, DiffState};
use gpui_kit::component::input::{EditorState, Redo, Undo};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Entity, HeadlessAppContext, Keystroke,
    Point, TaskExt, Window, WindowBounds, WindowOptions, init, open_window,
    platform, px, size,
};
use search::LocalSearcher;
use workbench::Workbench;
use workspace::Store as _;

const MB: usize = 1024 * 1024;

/// The name of the file and its text.
fn files() -> Vec<(&'static str, String)> {
    let lines = |count: usize| {
        let lines = (0..count).map(|ix| match ix % 5 {
            0 => format!(
                "/// The value {ix}.\npub fn value_{ix}(from: &str) -> usize {{\n"
            ),
            1 => format!("    let text = \"{ix} and {}\";\n", ix * 7),
            2 => "    if from.is_empty() {\n        return 0;\n    }\n".to_string(),
            3 => "    from.len() + text.len()\n".to_string(),
            _ => "}\n\n".to_string(),
        });
        lines.collect::<String>()
    };
    let of_size = |size: usize| {
        let part = lines(5_000);
        part.repeat(size.div_ceil(part.len()))
    };
    let long_line = |size: usize| {
        let item = r#"{"name":"value","count":12,"list":[1,2,3]},"#;
        let line = item.repeat(size / item.len());
        format!("[\n{line}\n1]\n")
    };
    vec![
        ("small.rs", lines(500)),
        ("1mb.rs", of_size(MB)),
        ("lines-200k.rs", {
            let text = lines(200_000);
            let end = text.match_indices('\n').nth(199_999);
            text[..=end.expect("it is longer").0].to_string()
        }),
        ("20mb.rs", of_size(20 * MB)),
        ("20mb.txt", of_size(20 * MB)),
        ("50mb.txt", of_size(50 * MB)),
        ("100mb.txt", of_size(100 * MB)),
        ("line-100kb.json", long_line(100 * 1024)),
        ("line-1mb.json", long_line(MB)),
        ("line-1mb.txt", long_line(MB)),
        ("line-10mb.txt", long_line(10 * MB)),
    ]
}

struct Bench {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    state: Entity<AppState>,
}

impl Bench {
    fn in_window<T>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let window = self.window;
        let done = self
            .cx
            .update_window(window, |_, window, cx| act(window, cx));
        done.expect("the window is open")
    }

    fn frame(&mut self) {
        self.in_window(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn editor(&mut self) -> Option<Entity<EditorState>> {
        let state = self.state.clone();
        self.in_window(|window, cx| {
            let document = state.read(cx).active_file(cx)?.document.ready()?.clone();
            let made = |editor| editor;
            Some(document.update(cx, |it, cx| it.editor(window, cx, made)))
        })
    }

    /// Does `step` with a frame after it again and again. Prints how long both take on the thread of
    /// the window, and what comes after them.
    fn measure(
        &mut self,
        name: &str,
        count: usize,
        step: impl Fn(&mut Window, &mut App, usize),
    ) {
        let (mut steps, mut after) = (Vec::new(), Vec::new());
        for ix in 0..count {
            let started = Instant::now();
            self.in_window(|window, cx| step(window, cx, ix));
            self.frame();
            steps.push(started.elapsed());
            let started = Instant::now();
            self.cx.run_until_parked();
            self.cx.advance_clock(Duration::from_millis(400));
            self.cx.run_until_parked();
            after.push(started.elapsed());
        }
        steps.sort();
        after.sort();
        println!(
            "  {name:<18} median {:8.1} ms   worst {:8.1} ms   after {:8.1} ms",
            ms(steps[count / 2]),
            ms(steps[count - 1]),
            ms(after[count / 2]),
        );
    }
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.
}

fn key(key: &'static str) -> Keystroke {
    Keystroke::parse(key).expect("a key")
}

fn open(folder: &Path) -> Bench {
    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(ui::Assets),
        platform::current_headless_renderer,
    );
    // The proxy answers from its own threads.
    cx.allow_parking();
    cx.update(|cx| {
        init(cx);
        ui::init(cx);
        workbench::init(cx);
        cx.set_reduce_motion(true);
    });
    let store = Database::open(&folder.join("aigent.db")).expect("a new database");
    let backend = LocalBackend::new(store);
    let cwd = folder.join("files");
    backend.workspaces().add(&cwd).expect("the folder is new");
    let capture = diagnostics::capture("large-speed");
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
        let opened = opened.clone();
        open_window(options, cx, move |window, cx| {
            let diagnostics = capture.diagnostics.clone();
            let layout = Layout::default();
            let git = LocalRepositories::new(backend.roots().clone());
            let searcher = LocalSearcher::new(backend.roots().clone());
            let pages = backend.pages().map(|it| it as Arc<dyn page::Source>);
            let workflows = backend.workflows();
            let workflows = workflows.map(|it| it as Arc<dyn workflow::Engine>);
            let files = LocalFiles::new(backend.roots().clone());
            let servers = lsp::LocalHost::new(backend.roots().clone());
            let documents = document::LocalCopies::new(backend.roots().clone());
            let parts = Parts {
                workspaces: Arc::new(backend.workspaces().clone()),
                projects: Arc::new(backend.projects().clone()),
                worktrees: Arc::new(backend.worktrees().clone()),
                repositories: Some(Arc::new(git)),
                searcher: Some(Arc::new(searcher)),
                files: Some(Arc::new(files)),
                pages,
                workflows,
                threads: None,
                servers: Some(Arc::new(servers)),
                documents: Some(Arc::new(documents)),
                settings: None,
                backend: Arc::new(backend),
                shells: None,
                tasks: None,
            };
            let state = cx.new(|cx| AppState::new(parts, diagnostics, layout, cx));
            *opened.borrow_mut() = Some((window.window_handle(), state.clone()));
            cx.new(|cx| Workbench::new(state, window, cx))
        })
        .detach_and_log_err(cx);
    });
    cx.run_until_parked();
    let (window, state) = opened.borrow().clone().expect("the window is open");
    Bench { cx, window, state }
}

/// The diffs of a file with this many lines: every tenth line is another one, or all of them are new.
const DIFFS: [(&str, usize, bool); 6] = [
    ("diff-10k", 10_000, false),
    ("diff-50k", 50_000, false),
    ("diff-100k", 100_000, false),
    ("diff-300k", 300_000, false),
    ("diff-new-100k", 100_000, true),
    ("diff-new-300k", 300_000, true),
];

/// Opens the diffs, scrolls them, and lets the file change on the disk while they are open.
fn diffs(bench: &mut Bench, cwd: &Path, wanted: &str) {
    let repository = git2::Repository::init(cwd).expect("a new repository");
    for (name, count, is_new) in DIFFS {
        if !name.contains(wanted) {
            continue;
        }
        println!("{name}: {count} lines");
        let text = |round: usize| {
            let lines = (0..count).map(|ix| match ix % 10 {
                0 if round > 0 => format!("    let value_{ix} = from({round});\n"),
                _ => format!("    let value_{ix} = from(\"{ix}\");\n"),
            });
            lines.collect::<String>()
        };
        let file = format!("{name}.rs");
        if !is_new {
            fs::write(cwd.join(&file), text(0)).expect("the file is written");
            let mut index = repository.index().expect("the index");
            index.add_path(Path::new(&file)).expect("it is there");
            let tree = index.write_tree().expect("the tree");
            index.write().expect("the index is written");
            let tree = repository.find_tree(tree).expect("the tree");
            let who = git2::Signature::now("Bench", "bench@example.invalid");
            let who = who.expect("a name");
            let head = repository.head().ok().and_then(|it| it.target());
            let head = head.map(|id| repository.find_commit(id).expect("it"));
            let parents: Vec<_> = head.iter().collect();
            repository
                .commit(Some("HEAD"), &who, &who, name, &tree, &parents)
                .expect("the commit");
        }
        let state = bench.state.clone();
        for round in 1..=3 {
            fs::write(cwd.join(&file), text(round)).expect("the file is written");
            let started = Instant::now();
            bench.in_window(|_, cx| {
                state.update(cx, |state, cx| state.open_diff(file.clone(), cx));
            });
            bench.cx.run_until_parked();
            let read = started.elapsed();
            let started = Instant::now();
            bench.frame();
            println!(
                "  round {round}: all {:.0} ms, frame {:.1} ms",
                ms(read),
                ms(started.elapsed()),
            );
            bench.cx.run_until_parked();
        }
        // What of it the thread of the window does.
        let patch = bench.in_window(|_, cx| {
            let patch = state.read(cx).active_diff(cx).and_then(|it| it.ready());
            patch.expect("the diff is loaded").text.clone()
        });
        let parse = || DiffFile::parse(&patch).expect("a patch");
        let started = Instant::now();
        let files = parse();
        let parsed = started.elapsed();
        let next = parse();
        let (made, renewed) = bench.in_window(|_, cx| {
            let started = Instant::now();
            let diff = cx.new(|cx| DiffState::new(files, cx));
            let made = started.elapsed();
            let started = Instant::now();
            diff.update(cx, |diff, cx| diff.set_files(next, cx));
            (made, started.elapsed())
        });
        println!(
            "  {} lines of a patch: parse {:.0} ms, first {:.0} ms, next {:.0} ms",
            patch.lines().count(),
            ms(parsed),
            ms(made),
            ms(renewed),
        );
        bench.measure("next change", 20, |window, cx, _| {
            window.dispatch_keystroke(key("f7"), cx);
        });
        bench.in_window(|_, cx| {
            state.update(cx, |state, cx| state.close_tab(0, cx));
        });
        bench.cx.run_until_parked();
    }
}

fn main() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    paths::Directory::set_home(&folder.path().join("home"))
        .expect("nothing has asked for the home folder yet");
    fs::create_dir(folder.path().join("files")).expect("a new folder");
    let mut bench = open(folder.path());
    let wanted = env::args().nth(1).unwrap_or_default();
    diffs(&mut bench, &folder.path().join("files"), &wanted);
    for (name, text) in files() {
        if !name.contains(&wanted) {
            continue;
        }
        println!(
            "{name}: {} MB, {} lines",
            text.len() / MB,
            text.lines().count()
        );
        fs::write(folder.path().join("files").join(name), &text)
            .expect("the file is written");
        let state = bench.state.clone();

        let started = Instant::now();
        bench.in_window(|_, cx| {
            state.update(cx, |state, cx| state.open_file(name.into(), cx));
        });
        bench.cx.run_until_parked();
        let read = started.elapsed();
        let started = Instant::now();
        bench.frame();
        let first = started.elapsed();
        let started = Instant::now();
        bench.cx.run_until_parked();
        println!(
            "  open: read and editor {:.1} ms, first frame {:.1} ms, after {:.1} ms",
            ms(read),
            ms(first),
            ms(started.elapsed()),
        );
        let Some(editor) = bench.editor() else {
            let why = bench.in_window(|_, cx| {
                let file = state.read(cx).active_file(cx);
                file.and_then(|it| it.document.error().cloned())
            });
            println!("  not opened: {why:?}");
            continue;
        };

        let middle = text.len() / 2;
        bench.in_window(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                let mut place = editor.text().offset_to_position(middle);
                place.character = 0;
                editor.set_cursor_position(place, window, cx);
            });
        });
        bench.frame();
        bench.measure("a letter", 20, |window, cx, ix| {
            let letter = ["a", "b", "space"][ix % 3];
            window.dispatch_keystroke(key(letter), cx);
        });
        bench.measure("undo", 5, |window, cx, ix| match ix % 2 {
            0 => window.dispatch_action(Box::new(Undo), cx),
            _ => window.dispatch_action(Box::new(Redo), cx),
        });
        let scrolled = editor.clone();
        bench.measure("scroll", 50, move |_, cx, ix| {
            scrolled.update(cx, |editor, cx| {
                let mut offset = editor.scroll_offset();
                let step = px(if ix % 10 == 9 { 5_000. } else { 40. });
                offset.y += step;
                editor.set_scroll_offset(offset, cx);
            });
        });
        let searched = editor.clone();
        bench.measure("search", 3, move |_, cx, ix| {
            let query = ["value", "from", "text"][ix % 3];
            searched
                .update(cx, |editor, cx| editor.set_search_query(query, true, cx));
        });
        bench.measure("a letter, searched", 10, |window, cx, _| {
            window.dispatch_keystroke(key("a"), cx);
        });
        bench.in_window(|_, cx| {
            state.update(cx, |state, cx| {
                state.save_file(cx);
            });
        });
        let started = Instant::now();
        bench.cx.run_until_parked();
        println!("  save, all of it: {:.1} ms", ms(started.elapsed()));
        bench.in_window(|_, cx| {
            state.update(cx, |state, cx| state.close_tab(0, cx));
        });
        bench.cx.run_until_parked();
    }
}

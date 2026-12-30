//! Measures the terminal in the window: how fast its output is taken, how long a frame of the whole
//! window takes while it comes, and how long it is from a key through a real shell to the frame that
//! shows its letter. It draws with real fonts and without showing the window, so the wait for the
//! display and the time of the graphics card are not in the numbers.
//!
//! `cargo run --profile fastdev -p workbench --example terminal [-- --limits .config/speed.toml]`

#[path = "../../window/examples/support/limits.rs"]
mod limits;

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use db::Database;
use document::Saved;
use fake_world::FakeWorld;
use gpui_kit::{
    Action, AnyWindowHandle, App, AppContext, Bounds, Context, Entity,
    HeadlessAppContext, IntoElement, Keystroke, Point, Render, TaskExt, Window,
    WindowBounds, WindowOptions, init, open_window, platform, px, size,
};
use process::Environment;
use terminal::{Program, Programs, Terminal};
use terminal_view::SplitTerminalRight;
use window::{Layout, LocalParts, Parts, WindowState};
use workbench::Workbench;
use workbench::actions::ToggleBottom;
use workspace::Store as _;

use limits::Limits;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Nothing here takes longer unless it never comes.
const LIMIT: Duration = Duration::from_secs(20);

const KEYS: usize = 300;

/// The largest file that is opened is 16 MB.
const LARGE: usize = 15 * 1024 * 1024;

/// What is printed again and again, with the name of its limit.
fn samples() -> [(&'static str, &'static str, String); 4] {
    let plain =
        "   Compiling workbench v0.4.6 (/Users/me/code/aigent/crates/workbench)\r\n";
    let colored = "\x1b[1;32m   Compiling\x1b[0m workbench \x1b[90mv0.4.6\x1b[0m \
                   (\x1b[34m/Users/me/code\x1b[0m) \x1b[33mwarning\x1b[0m\r\n";
    let unicode = "│ příliš žluťoučký kůň │ 漢字 │ ✓ úpěl ďábelské ódy │ → │\r\n";
    // Each cell has another look, the worst a program can do.
    let cells = (0..200).map(|index| {
        let (text, back) = (index % 256, (index * 7) % 256);
        format!("\x1b[38;5;{text};48;5;{back}m#")
    });
    let cells: String = cells.collect();
    [
        ("plain text", "frame_plain", plain.repeat(800)),
        ("coloured text", "frame_coloured", colored.repeat(500)),
        ("not in ASCII", "frame_unicode", unicode.repeat(700)),
        ("each cell another", "frame_cells", cells.repeat(20)),
    ]
}

fn main() -> Result<ExitCode> {
    let (mut limits, _) = Limits::from_arguments("drawing")?;
    let folder = tempfile::tempdir()?;
    paths::Directory::set_home(&folder.path().join("home"))?;
    draw_output(&mut limits);
    type_keys(&folder.path().canonicalize()?, &mut limits)?;
    Ok(limits.end())
}

/// The output of a shell that only pretends: what the emulator and the drawing take.
fn draw_output(limits: &mut Limits) {
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    let mut shown = Shown::open(world.parts());
    shown.update(|state, cx| {
        // Most of the window.
        let mut sizes = state.panel_sizes;
        sizes.bottom_height = Some(900.);
        state.set_panel_sizes(sizes, cx);
        state.toggle_sidebar(cx);
        state.toggle_bottom(cx);
    });
    for _ in 0..2 {
        shown.draw();
        shown.settle();
    }
    let shell = world.terminals()[0].clone();
    println!("the emulator on its thread, without drawing");
    for (name, _, sample) in samples() {
        let started = Instant::now();
        let mut bytes = 0;
        while started.elapsed() < Duration::from_millis(500) {
            shell.print(&sample);
            shown.wait_for_emulators();
            bytes += sample.len();
        }
        let speed = f64::from(u32::try_from(bytes).expect("some megabytes"))
            / 1e6
            / started.elapsed().as_secs_f64();
        println!("  {name:<20} {speed:6.0} MB/s");
    }

    shown.settle();
    println!(
        "a frame of the whole window, with a terminal of {:?}",
        shell.size()
    );
    for (name, limit, sample) in samples() {
        let times = (0..200).map(|index| {
            // Another text each time, so that no shaped line is taken from the last frame.
            shell.print(&format!("{index} "));
            shell.print(&sample);
            let started = Instant::now();
            shown.settle();
            started.elapsed()
        });
        let what = format!("  {name:<20} of {:3} kB", sample.len() / 1000);
        limits.say(limit, &what, times.collect());
    }
    // On a screen of plain text again: what the last sample has left is drawn slowly whatever comes.
    shell.print("\x1b[0m\x1b[2J\x1b[H");
    shell.print(&samples()[0].2);
    shown.settle();
    let times = (0..200).map(|_| {
        let started = Instant::now();
        shell.print("x");
        shown.settle();
        started.elapsed()
    });
    limits.say(
        "letter",
        "  one letter                    ",
        times.collect(),
    );
}

/// The keys through `/bin/sh`: alone, while a large file is saved again and again, and while the
/// terminal beside prints as fast as it can.
fn type_keys(folder: &Path, limits: &mut Limits) -> Result<()> {
    let cwd = folder.join("app");
    fs::create_dir(&cwd)?;
    fs::write(cwd.join("large.txt"), "a line of text\n".repeat(LARGE / 15))?;
    let home = cwd.display().to_string();
    // The shell reads no file of the user.
    let environment = [
        ("PS1", "$ "),
        ("ENV", ""),
        ("HISTFILE", ""),
        ("HOME", &home),
    ];
    let environment = environment.map(|(name, value)| (name.into(), value.into()));
    let programs = Programs {
        shell: Program {
            path: "/bin/sh".to_string(),
            arguments: Vec::new(),
        },
        task: "task".to_string(),
        ghostty: None,
    };
    let database = Database::open(&folder.join("aigent.db"))?;
    let world = LocalParts::in_environment(database, Environment::with(environment))
        .with_programs(programs);
    world.workspaces().add(&cwd)?;
    let parts = world.parts();
    let mut shown = Shown::open(world.parts());
    // The answers of the parts come from other threads and in real time.
    shown.cx.allow_parking();
    shown.act(ToggleBottom);
    shown.wait("the shell", |shown| shown.screen().contains('$'))?;
    println!("a key through /bin/sh to the frame with its letter");
    // The first key after the mouse draws the whole window anew.
    shown.keys(5)?;
    limits.say("key", "  alone                         ", shown.keys(KEYS)?);

    let documents = parts.documents.as_ref().ok_or("no documents")?;
    let opened = documents.open(&cwd, "large.txt")?;
    let is_over = AtomicBool::new(false);
    let (times, saves) = thread::scope(|scope| {
        let is_over = &is_over;
        let saving = scope.spawn(move || {
            let mut saves = Vec::new();
            while !is_over.load(Ordering::Relaxed) {
                let started = Instant::now();
                let answer = opened.copy.save(opened.revision);
                let answer = answer.map_err(|it| format!("{it:?}"))?;
                match answer().map_err(|it| format!("{it:?}"))? {
                    Saved::Written(_) => saves.push(started.elapsed()),
                    other => return Err(format!("the save has ended by {other:?}")),
                }
            }
            Ok(saves)
        });
        let times = shown.keys(KEYS);
        is_over.store(true, Ordering::Relaxed);
        (times, saving.join())
    });
    let saves = saves.map_err(|_| "the thread of the saves has panicked")??;
    limits.say(
        "key_during_saves",
        "  while 15 MB are saved         ",
        times?,
    );
    println!("    {} saves meanwhile", saves.len());

    // The one that prints stays on the left, the keys go to a new one beside it.
    // The line has the letters of the keys so far. The shell has no `PATH`.
    shown.press("ctrl-u");
    shown.write("/usr/bin/yes");
    shown.press("enter");
    shown.act(SplitTerminalRight);
    shown.wait("the shell", |shown| shown.screen().contains('$'))?;
    shown.keys(5)?;
    let times = shown.keys(KEYS)?;
    let beside = shown.screens().1;
    if !beside.iter().any(|it| it.contains("y\ny\ny")) {
        return Err("`yes` does not print in the terminal beside".into());
    }
    limits.say(
        "key_beside_output",
        "  while `yes` prints beside     ",
        times,
    );
    Ok(())
}

/// The window with a counter of its draws: the root of a window is made anew in each of them.
struct Counted {
    workbench: Entity<Workbench>,
    draws: Rc<Cell<usize>>,
}

impl Render for Counted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.draws.set(self.draws.get() + 1);
        self.workbench.clone()
    }
}

/// A window that is drawn and not shown.
struct Shown {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    state: Entity<WindowState>,
    draws: Rc<Cell<usize>>,
}

impl Shown {
    fn open(parts: Parts) -> Self {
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
        let capture = diagnostics::capture("terminal-speed");
        let opened = Rc::new(RefCell::new(None));
        let draws = Rc::new(Cell::new(0));
        cx.update(|cx| {
            let bounds = Bounds {
                origin: Point::default(),
                size: size(px(1720.), px(1100.)),
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: false,
                show: false,
                ..Default::default()
            };
            let (opened, draws) = (opened.clone(), draws.clone());
            let diagnostics = capture.diagnostics.clone();
            open_window(options, cx, move |window, cx| {
                let layout = Layout::default();
                let state =
                    cx.new(|cx| WindowState::new(parts, diagnostics, layout, cx));
                *opened.borrow_mut() = Some((window.window_handle(), state.clone()));
                let workbench = cx.new(|cx| Workbench::new(state, window, cx));
                cx.new(|_| Counted { workbench, draws })
            })
            .detach_and_log_err(cx);
        });
        cx.run_until_parked();
        let (window, state) =
            opened.borrow_mut().take().expect("the window is open");
        Self {
            cx,
            window,
            state,
            draws,
        }
    }

    fn update(
        &mut self,
        change: impl FnOnce(&mut WindowState, &mut Context<WindowState>),
    ) {
        let state = self.state.clone();
        self.cx.update(|cx| state.update(cx, change));
        self.cx.run_until_parked();
    }

    fn in_window<T>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let done = self
            .cx
            .update_window(self.window, |_, window, cx| act(window, cx));
        done.expect("the window is open")
    }

    fn draw(&mut self) {
        self.in_window(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    /// Runs an action of the window as if the user had pressed its key.
    fn act(&mut self, action: impl Action) {
        self.in_window(|window, cx| window.dispatch_action(Box::new(action), cx));
        self.draw();
    }

    fn press(&mut self, key: &'static str) {
        let key = Keystroke::parse(key).expect("it is a key");
        self.in_window(|window, cx| window.dispatch_keystroke(key, cx));
    }

    fn write(&mut self, text: &'static str) {
        for key in text.split_inclusive(|_| true) {
            self.press(key);
        }
    }

    fn with_terminals(&mut self, act: fn(&mut Terminal, &mut Context<Terminal>)) {
        let state = self.state.clone();
        self.cx.update(|cx| {
            let terminals = state.read(cx).terminals().expect("it has shells");
            let open = terminals.read(cx).all().iter();
            let open: Vec<_> = open.map(|it| it.terminal.clone()).collect();
            for terminal in open {
                terminal.update(cx, act);
            }
        });
    }

    /// Until the emulators have read what there is. A program that prints for ever holds it up.
    fn wait_for_emulators(&mut self) {
        self.with_terminals(Terminal::settle);
    }

    /// Takes the frames that the emulators have made so far, and draws what came of them.
    fn look(&mut self) {
        self.with_terminals(Terminal::take_news);
        self.cx.run_until_parked();
    }

    /// Until all that has come is drawn: a frame, and the one that waited for its drawing.
    fn settle(&mut self) {
        for _ in 0..2 {
            self.wait_for_emulators();
            self.cx.run_until_parked();
        }
    }

    /// The texts in the terminals: first of the one the user is in, then of the other ones.
    fn screens(&mut self) -> (String, Vec<String>) {
        let state = self.state.clone();
        self.cx.update(|cx| {
            let state = state.read(cx);
            let selected = state.selected_terminal(cx);
            let terminals = state.terminals().expect("it has shells").read(cx);
            let (mut own, mut others) = (String::new(), Vec::new());
            for open in terminals.all() {
                let frame = open.terminal.read(cx).frame();
                let text = frame.map_or_default(|it| it.text());
                if Some(open.id) == selected {
                    own = text;
                } else {
                    others.push(text);
                }
            }
            (own, others)
        })
    }

    /// The text in the terminal the user is in.
    fn screen(&mut self) -> String {
        self.screens().0
    }

    /// Looks often enough for times under a millisecond.
    fn wait(
        &mut self,
        what: &str,
        mut is_there: impl FnMut(&mut Self) -> bool,
    ) -> Result<()> {
        let started = Instant::now();
        while started.elapsed() < LIMIT {
            self.look();
            if is_there(self) {
                return Ok(());
            }
            thread::sleep(Duration::from_micros(20));
        }
        Err(format!("{what} has not come").into())
    }

    /// Presses a key that many times. Each time is from the key to the end of the draw of the window
    /// that has its letter.
    fn keys(&mut self, count: usize) -> Result<Vec<Duration>> {
        let letters = |shown: &mut Self| shown.screen().matches('x').count();
        let mut times = Vec::with_capacity(count);
        for _ in 0..count {
            let (before, drawn) = (letters(self), self.draws.get());
            let started = Instant::now();
            self.press("x");
            self.wait("the letter of a key", |shown| {
                letters(shown) > before && shown.draws.get() > drawn
            })?;
            times.push(started.elapsed());
            // The keys of a fast hand are that far from each other.
            thread::sleep(Duration::from_millis(3));
            self.look();
        }
        Ok(times)
    }
}

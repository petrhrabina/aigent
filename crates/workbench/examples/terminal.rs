//! Measures the drawing of a terminal: how fast its output is taken, and how long a frame of the whole
//! window takes while it comes. It draws with real fonts and without showing the window, so the time of
//! the graphics card is not in the numbers.
//!
//! `cargo run --profile fastdev -p workbench --example terminal`

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_state::{AppState, Layout, Parts};
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, HeadlessAppContext, Point, TaskExt,
    WindowBounds, WindowOptions, init, open_window, platform, px, size,
};
use mock_backend::MockBackend;
use terminal::{RawTerminal, Size};
use workbench::Workbench;

/// What is printed again and again.
fn samples() -> [(&'static str, String); 4] {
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
        ("plain text", plain.repeat(800)),
        ("coloured text", colored.repeat(500)),
        ("not in ASCII", unicode.repeat(700)),
        ("each cell another", cells.repeat(20)),
    ]
}

fn main() {
    println!("the emulator alone");
    for (name, sample) in samples() {
        let mut raw = RawTerminal::new(Size {
            columns: 200,
            lines: 50,
        });
        let started = Instant::now();
        let mut bytes = 0;
        while started.elapsed() < Duration::from_millis(500) {
            raw.advance(sample.as_bytes());
            bytes += sample.len();
        }
        let speed = f64::from(u32::try_from(bytes).expect("some megabytes"))
            / 1e6
            / started.elapsed().as_secs_f64();
        println!("  {name:<20} {speed:6.0} MB/s");
    }

    let (mut cx, window, backend) = open();
    let draw = |cx: &mut HeadlessAppContext| {
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .expect("the window is open");
        cx.run_until_parked();
    };
    draw(&mut cx);
    draw(&mut cx);
    let shell = backend.terminals()[0].clone();
    println!(
        "a frame of the whole window, with a terminal of {:?}",
        shell.size()
    );
    for (name, sample) in samples() {
        let mut times: Vec<_> = (0..200)
            .map(|index| {
                // Another text each time, so that no shaped line is taken from the last frame.
                shell.print(&format!("{index} "));
                shell.print(&sample);
                let started = Instant::now();
                cx.run_until_parked();
                started.elapsed()
            })
            .collect();
        times.sort();
        let ms = |time: Duration| time.as_secs_f64() * 1000.;
        println!(
            "  {name:<20} median {:5.2} ms   95 % {:5.2} ms   with {} kB of output",
            ms(times[100]),
            ms(times[190]),
            sample.len() / 1000,
        );
    }
    let mut times: Vec<_> = (0..200)
        .map(|_| {
            let started = Instant::now();
            shell.print("x");
            cx.run_until_parked();
            started.elapsed()
        })
        .collect();
    times.sort();
    println!("  one letter           median {:?}", times[100]);
}

fn open() -> (HeadlessAppContext, AnyWindowHandle, Arc<MockBackend>) {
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
    let backend = Arc::new(MockBackend::new(Duration::ZERO));
    let opened = Rc::new(RefCell::new(None));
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
        let (backend, opened) = (backend.clone(), opened.clone());
        let diagnostics = capture.diagnostics.clone();
        open_window(options, cx, move |window, cx| {
            let layout = Layout::default();
            let parts = Parts {
                shells: Some(backend.clone()),
                backend,
            };
            let state = cx.new(|cx| AppState::new(parts, diagnostics, layout, cx));
            *opened.borrow_mut() = Some((window.window_handle(), state.clone()));
            cx.new(|cx| Workbench::new(state, window, cx))
        })
        .detach_and_log_err(cx);
    });
    cx.run_until_parked();
    let (window, state) = opened.borrow_mut().take().expect("the window is open");
    cx.update(|cx| {
        state.update(cx, |state, cx| {
            // Most of the window.
            let mut sizes = state.panel_sizes;
            sizes.bottom_height = Some(900.);
            state.set_panel_sizes(sizes, cx);
            state.toggle_sidebar(cx);
            state.toggle_bottom(cx);
        });
    });
    cx.run_until_parked();
    (cx, window, backend)
}

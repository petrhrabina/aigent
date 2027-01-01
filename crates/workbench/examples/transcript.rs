//! Measures how fast the window is with a long conversation: opening it, one frame, scrolling and one
//! step of a streamed answer. It draws the whole window with real fonts and without showing it, so the
//! time of the graphics card is not in the numbers.
//!
//! All runs on one thread here. In the application the parsing of a text and the call of the world are
//! in the background, so the numbers are what a step takes at most.
//!
//! `cargo run --profile fastdev -p workbench --example transcript [-- number of items]`

use std::cell::{Cell, RefCell};
use std::env;
use std::rc::Rc;
use std::sync::Arc;
use std::thread::sleep as thread_sleep;
use std::time::{Duration, Instant};

use fake_world::{FakeWorld, long_answer, long_conversation};
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, Context, Entity, HeadlessAppContext,
    IntoElement, Pixels, PlatformInput, Point, Render, ScrollDelta, ScrollEvent,
    TaskExt, Window, WindowBounds, WindowOptions, init, open_window, platform,
    point, px, size,
};
use thread::{ThreadId, ThreadStatus};
use transcript::{Item, ItemContent, ItemId};
use window::{Layout, WindowState};
use workbench::Workbench;

/// How fast an answer comes in `measure_answer`.
const LETTERS: usize = 12;
const STEP: Duration = Duration::from_millis(50);
const STEPS: usize = 100;
/// How many times the display could draw the window in a step.
const FRAMES: u32 = 3;

/// The window with a counter of its draws.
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

struct Bench {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    world: Arc<FakeWorld>,
    thread: ThreadId,
    draws: Rc<Cell<usize>>,
}

impl Bench {
    /// Does what waits, and draws the window when it has to be drawn.
    fn settle(&mut self) {
        self.cx.run_until_parked();
    }

    fn give(&mut self, items: Vec<Arc<Item>>, status: ThreadStatus) {
        self.world
            .give_items(&self.thread, items, status)
            .expect("the thread exists");
    }

    /// Draws the whole window, nothing is taken from the last frame.
    fn frame(&mut self) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("the window is open");
    }

    fn scroll(&mut self, distance: Pixels) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                let size = window.viewport_size();
                let event = ScrollEvent {
                    // In the panel of the thread, which is on the right.
                    position: point(size.width - px(200.), size.height / 2.),
                    delta: ScrollDelta::Pixels(point(px(0.), distance)),
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::Scroll(event), cx);
            })
            .expect("the window is open");
        self.settle();
    }

    /// Calls `step` again and again, and prints how long it took and how many times it drew.
    fn measure(
        &mut self,
        name: &str,
        count: usize,
        step: impl Fn(&mut Self, usize),
    ) {
        let before = self.draws.get();
        let mut times: Vec<_> = (0..count)
            .map(|ix| {
                let started = Instant::now();
                step(self, ix);
                started.elapsed()
            })
            .collect();
        times.sort();
        let number =
            |it: usize| f64::from(u32::try_from(it).expect("some thousands"));
        let draws = number(self.draws.get() - before) / number(count);
        let ms = |time: Duration| time.as_secs_f64() * 1000.;
        println!(
            "{name:<34} best {:6.2} ms   median {:6.2} ms   95 % {:6.2} ms   {draws:.1} draws",
            ms(times[0]),
            ms(times[count / 2]),
            ms(times[count * 95 / 100]),
        );
    }

    /// An answer that grows by `LETTERS` each `STEP`, as it does in the application: Claude works, motion
    /// is on, and the window is drawn as often as it asks for. It goes at the real speed, because the kit
    /// fades words by the clock of the computer. Draws with new letters are apart from those between them.
    fn measure_answer(&mut self, name: &str, base: &[Arc<Item>], answer: &str) {
        self.cx.update(|cx| cx.set_reduce_motion(false));
        self.give(Vec::new(), ThreadStatus::Waiting);
        self.settle();
        self.give(growing(base, answer, LETTERS), ThreadStatus::Working);
        self.settle();
        let (mut with_letters, mut between, mut draws) = (Vec::new(), Vec::new(), 0);
        for step in 0..STEPS {
            let items = growing(base, answer, (step + 2) * LETTERS);
            self.give(items, ThreadStatus::Working);
            for frame in 0..FRAMES {
                let (started, before) = (Instant::now(), self.draws.get());
                self.cx.advance_clock(STEP / FRAMES);
                let window = self.window;
                let asked = self.cx.update_window(window, |_, window, cx| {
                    window.simulate_next_frame(cx);
                });
                asked.expect("the window is open");
                self.settle();
                let busy = started.elapsed();
                let count = self.draws.get() - before;
                draws += count;
                if let Ok(count @ 1..) = u32::try_from(count) {
                    // The world waits for 30 ms before it tells of them.
                    let times = if frame == 1 {
                        &mut with_letters
                    } else {
                        &mut between
                    };
                    times.push(busy / count);
                }
                thread_sleep((STEP / FRAMES).saturating_sub(busy));
            }
        }
        self.cx.update(|cx| cx.set_reduce_motion(true));
        let ms = |time: Duration| time.as_secs_f64() * 1000.;
        for (what, mut times) in
            [("new letters", with_letters), ("between", between)]
        {
            times.sort();
            println!(
                "{:<34} best {:6.2} ms   median {:6.2} ms   95 % {:6.2} ms",
                format!("{name}, {what}"),
                ms(times[0]),
                ms(times[times.len() / 2]),
                ms(times[times.len() * 95 / 100]),
            );
        }
        let frames = STEPS * usize::try_from(FRAMES).expect("a few");
        println!("{draws} draws in {frames} frames of the display");
    }
}

fn open() -> Bench {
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
    let capture = diagnostics::capture("transcript-speed");
    let world = Arc::new(FakeWorld::new(Duration::ZERO));
    let draws = Rc::new(Cell::new(0));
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
        let (world, draws, opened) = (world.clone(), draws.clone(), opened.clone());
        let diagnostics = capture.diagnostics.clone();
        open_window(options, cx, move |window, cx| {
            let layout = Layout::default();
            let parts = world.parts();
            let state =
                cx.new(|cx| WindowState::new(parts, diagnostics, layout, cx));
            *opened.borrow_mut() = Some((window.window_handle(), state.clone()));
            let workbench = cx.new(|cx| Workbench::new(state, window, cx));
            cx.new(|_| Counted { workbench, draws })
        })
        .detach_and_log_err(cx);
    });
    cx.run_until_parked();
    let (window, state) = opened.borrow().clone().expect("the window is open");
    let thread = cx.update(|cx| {
        state.update(cx, |state, cx| {
            let mut threads = state.all_threads(cx).iter();
            let idle = threads.find(|it| it.status == ThreadStatus::Idle);
            let thread = idle.expect("the mock world has an idle thread").id.clone();
            state.open_thread(thread.clone(), cx);
            thread
        })
    });
    cx.run_until_parked();
    Bench {
        cx,
        window,
        world,
        thread,
        draws,
    }
}

/// The conversation with a new answer of which `length` letters have come.
fn growing(items: &[Arc<Item>], answer: &str, length: usize) -> Vec<Arc<Item>> {
    let last = Item {
        id: ItemId::new("growing"),
        time: None,
        content: ItemContent::Assistant(answer.chars().take(length).collect()),
    };
    let mut items = items.to_vec();
    items.push(Arc::new(last));
    items
}

fn main() {
    let count = env::args().nth(1).map_or(500, |count| {
        count.parse().expect("the argument is a number of items")
    });
    let mut bench = open();
    let items = long_conversation(count);
    let letters: usize = items
        .iter()
        .map(|item| match &item.content {
            ItemContent::Assistant(text) => text.len(),
            _ => 0,
        })
        .sum();
    println!("{count} items, {} kB of answers", letters / 1000);

    bench.measure("the window with a short thread", 50, |bench, _| {
        bench.frame();
    });

    let whole = items.clone();
    bench.measure("opening", 10, move |bench, _| {
        bench.give(Vec::new(), ThreadStatus::Waiting);
        bench.cx.advance_clock(Duration::from_millis(30));
        bench.settle();
        // Waiting lets the last turn stay unfolded.
        bench.give(whole.clone(), ThreadStatus::Waiting);
        bench.cx.advance_clock(Duration::from_millis(30));
        bench.settle();
    });
    bench.measure("a frame at the end", 50, |bench, _| bench.frame());

    let (base, answer) = (items, long_answer(7).repeat(2));
    let streamed = answer.clone();
    bench.measure("a step of a stream, following", 300, |bench, ix| {
        let items = growing(&base, &streamed, (ix + 1) * 40);
        bench.give(items, ThreadStatus::Waiting);
        bench.cx.advance_clock(Duration::from_millis(30));
        bench.settle();
    });
    bench.measure("a frame with the long answer", 50, |bench, _| bench.frame());
    bench.measure("scrolling up by 200 px", 300, |bench, _| {
        bench.scroll(px(200.));
    });
    bench.measure("a step of a stream, out of sight", 100, |bench, ix| {
        let items = growing(&base, &answer, 12_000 + (ix + 1) * 40);
        bench.give(items, ThreadStatus::Waiting);
        bench.cx.advance_clock(Duration::from_millis(30));
        bench.settle();
    });
    bench.measure("scrolling down by 200 px", 300, |bench, _| {
        bench.scroll(px(-200.));
    });

    let (short, long) = (long_conversation(12), long_conversation(count));
    bench.measure_answer("short", &short, &answer);
    bench.measure_answer("long", &long, &answer);
}

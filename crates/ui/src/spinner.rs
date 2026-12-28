//! A sign that something works.

use std::{cell::Cell, f64::consts::TAU, rc::Rc, time::Duration};

use floem::{
    Renderer, Timer, View,
    kurbo::{Arc, Stroke},
    peniko::Color,
    reactive::{Effect, RwSignal, SignalGet, SignalUpdate},
    views::{Canvas, Decorators},
};

/// How long it stands between two steps. A few steps are enough to see that it moves, and each
/// paints the window.
const STEP: Duration = Duration::from_millis(120);
/// The steps of one turn.
const STEPS: u32 = 8;

/// A circle with a gap that goes round while `turns` says so.
pub fn spinner(
    turns: impl Fn() -> bool + 'static,
    color: impl Fn() -> Color + 'static,
) -> impl View {
    let step = RwSignal::new(0);
    let timer: Rc<Cell<Option<Timer>>> = Rc::default();
    let stop = {
        let timer = timer.clone();
        move || {
            if let Some(timer) = timer.take() {
                timer.cancel();
            }
        }
    };
    Effect::new({
        let stop = stop.clone();
        move |_| {
            stop();
            if turns() {
                go_on(step, timer.clone());
            }
        }
    });
    Canvas::new(move |cx, size| {
        const WIDTH: f64 = 1.5;
        let radius = (size.width.min(size.height) - WIDTH) / 2.0;
        let start = f64::from(step.get()) / f64::from(STEPS) * TAU;
        let arc = Arc::new(
            (size.width / 2.0, size.height / 2.0),
            (radius, radius),
            start,
            TAU * 0.75,
            0.0,
        );
        cx.stroke(&arc, color(), &Stroke::new(WIDTH));
    })
    .on_cleanup(stop)
}

fn go_on(step: RwSignal<u32>, timer: Rc<Cell<Option<Timer>>>) {
    let next = timer.clone();
    timer.set(Some(Timer::after(STEP, move || {
        step.update(|step| *step = (*step + 1) % STEPS);
        go_on(step, next);
    })));
}

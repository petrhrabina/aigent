//! Tooltips that add no view to the layout.
//!
//! [`floem::views::Tooltip`] is a view around another one, so the layout and the styles of what is
//! in it change. [`Tip::tip`] only notes what to show: a button keeps its type and its place. The
//! pointer is followed in one place, the root of the window, see [`with_tips`]. So a disabled
//! button, which gets no events, has its tip too.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use floem::{
    AnyView, HasViewId, IntoView, ViewId, Window,
    event::{EventCallbackConfig, EventCx, EventPropagation, Phases, listener},
    kurbo::Point,
    prelude::Timer,
    views::{Decorators, TooltipClass},
};

/// How long the pointer rests before the tip shows, as with floem's own.
const DELAY: Duration = Duration::from_millis(600);
/// How far from the pointer the tip is, to the right and down.
const CLEAR: f64 = 10.0;

/// Builds what shows.
type Make = Rc<dyn Fn() -> AnyView>;

/// There is one pointer, so there is at most one tip.
#[derive(Default)]
struct State {
    /// The views that have a tip.
    makes: HashMap<ViewId, Make>,
    /// The view the pointer is on, if it has a tip.
    on: Option<ViewId>,
    timer: Option<Timer>,
    /// The window and the view of the tip that shows.
    shown: Option<(Window, ViewId)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Shows something beside the pointer when it rests on a view.
pub trait Tip: Decorators + Sized {
    /// `make` builds what shows, each time anew. It is not reactive. The window needs
    /// [`with_tips`].
    fn tip<V: IntoView + 'static>(
        self,
        make: impl Fn() -> V + 'static,
    ) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        let make: Make = Rc::new(move || make().into_any());
        STATE.with_borrow_mut(|state| state.makes.insert(id, make));
        view.on_cleanup(move || {
            let is_on = STATE.with_borrow_mut(|state| {
                state.makes.remove(&id);
                state.on == Some(id)
            });
            if is_on {
                end();
            }
        })
    }
}

impl<T: Decorators + Sized> Tip for T {}

/// Shows the tips of the views in `root`, which is all there is in a window.
pub fn with_tips<T: Decorators>(root: T) -> T::Intermediate {
    // On the way down: a view may keep the event from the views around it.
    let early = || EventCallbackConfig {
        phases: Phases::CAPTURE | Phases::TARGET,
    };
    root.on_event_with_config(listener::PointerMove, early(), |cx, moved| {
        follow(tipped(cx), moved.current.logical_point());
        EventPropagation::Continue
    })
    .on_event_with_config(listener::PointerDown, early(), |_, _| {
        end();
        EventPropagation::Continue
    })
    .on_event_with_config(listener::PointerWheel, early(), |_, _| {
        end();
        EventPropagation::Continue
    })
    .on_event_with_config(listener::KeyDown, early(), |_, _| {
        end();
        EventPropagation::Continue
    })
    .on_event_with_config(listener::PointerLeave, early(), |_, _| {
        end();
        EventPropagation::Continue
    })
}

/// The innermost view under the pointer that has a tip.
fn tipped(cx: &EventCx) -> Option<ViewId> {
    let deepest = cx.hit_path.as_ref()?.last()?.owning_id();
    STATE.with_borrow(|state| {
        std::iter::successors(Some(deepest), ViewId::parent)
            .find(|id| state.makes.contains_key(id))
    })
}

/// The pointer has moved to `at` in the window, which is on the view `on`.
fn follow(on: Option<ViewId>, at: Point) {
    let stays = STATE.with_borrow(|state| state.shown.is_some() && state.on == on);
    if stays {
        return;
    }
    end();
    let Some(on) = on else {
        return;
    };
    let timer = Timer::after(DELAY, move || show(on, at));
    STATE.with_borrow_mut(|state| {
        state.on = Some(on);
        state.timer = Some(timer);
    });
}

fn show(on: ViewId, at: Point) {
    let make = STATE.with_borrow_mut(|state| {
        state.timer = None;
        state.makes.get(&on).cloned()
    });
    let Some(make) = make.filter(|_| on.is_valid() && !on.is_hidden()) else {
        return;
    };
    let window = on.window();
    let tip = window.add_overlay(|| {
        make().class(TooltipClass).style(move |s| {
            s.inset_left(at.x + CLEAR)
                .inset_top(at.y + CLEAR)
                // It is never what the pointer is on.
                .pointer_events_none()
        })
    });
    if let Some(tip) = tip {
        tip.set_style_parent(on);
        STATE.with_borrow_mut(|state| state.shown = Some((window, tip)));
    }
}

/// Takes the tip away, or does not show the one that was to come.
fn end() {
    let (timer, shown) = STATE.with_borrow_mut(|state| {
        state.on = None;
        (state.timer.take(), state.shown.take())
    });
    if let Some(timer) = timer {
        timer.cancel();
    }
    if let Some((window, tip)) = shown {
        window.remove_overlay(tip);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use floem::{
        ParentView,
        headless::{HeadlessHarness, TestRoot},
        views::{Button, Empty, Stack},
    };

    use super::*;

    type Last = Rc<Cell<Option<ViewId>>>;
    type End = (&'static str, fn(&mut HeadlessHarness));

    /// A button of 50 × 50 at the top left, and what tells how many tips were made and the last.
    fn window(is_disabled: bool) -> (HeadlessHarness, Rc<Cell<usize>>, Last) {
        let (count, last) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
        let (made, latest) = (count.clone(), last.clone());
        let root = TestRoot::new();
        let button = Button::new()
            .on_click(|_| {})
            .tip(move || {
                let tip = Empty::new().style(|s| s.size(5.0, 5.0));
                made.set(made.get() + 1);
                latest.set(Some(tip.view_id()));
                tip
            })
            .style(move |s| s.size(50.0, 50.0).set_disabled(is_disabled));
        let view = with_tips(
            Stack::new()
                .children(button)
                .style(|s| s.size_full().items_start()),
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.settle().unwrap();
        (harness, count, last)
    }

    fn pass(harness: &mut HeadlessHarness, time: Duration) {
        harness.settle().unwrap();
        harness.advance_clock(time);
        harness.settle().unwrap();
    }

    #[test]
    fn a_tip_shows_when_the_pointer_rests() {
        let (mut harness, count, _) = window(false);
        harness.pointer_move(10.0, 10.0);
        pass(&mut harness, DELAY / 2);
        harness.pointer_move(20.0, 10.0);
        pass(&mut harness, DELAY / 2);
        assert_eq!(count.get(), 0, "it has moved since");
        pass(&mut harness, DELAY / 2);
        assert_eq!(count.get(), 1);
        harness.pointer_move(25.0, 10.0);
        pass(&mut harness, DELAY);
        assert_eq!(count.get(), 1, "it still shows");
    }

    #[test]
    fn a_disabled_button_has_its_tip() {
        let (mut harness, count, _) = window(true);
        harness.pointer_move(10.0, 10.0);
        pass(&mut harness, DELAY);
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn a_tip_goes_when_the_pointer_leaves_or_presses() {
        let ends: [End; 2] = [
            ("another view", |harness| {
                harness.pointer_move(150.0, 150.0);
            }),
            ("a press", |harness| {
                harness.pointer_down(10.0, 10.0);
            }),
        ];
        for (name, end) in ends {
            let (mut harness, count, last) = window(false);
            harness.pointer_move(10.0, 10.0);
            pass(&mut harness, DELAY);
            assert!(last.get().unwrap().is_valid(), "{name}");
            end(&mut harness);
            pass(&mut harness, DELAY);
            assert!(!last.get().unwrap().is_valid(), "{name}");
            assert_eq!(count.get(), 1, "{name}");
        }
    }

    #[test]
    fn a_pointer_that_only_passes_shows_nothing() {
        let (mut harness, count, _) = window(false);
        harness.pointer_move(10.0, 10.0);
        pass(&mut harness, DELAY / 2);
        harness.pointer_move(150.0, 150.0);
        pass(&mut harness, DELAY);
        assert_eq!(count.get(), 0);
    }
}

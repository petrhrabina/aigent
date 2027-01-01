//! A conversation that glides to its new end. The list puts its rows where they belong at once. Here they
//! are only drawn lower, by as much as the conversation has grown, and a spring takes the difference away.
//!
//! The list draws nothing above its top, so the first row in sight draws those before it that the glide
//! has not taken out of sight yet. Everything is moved before it is laid out on the screen, so a click, a
//! selection and a link hit what is seen.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId,
    Entity, GlobalElementId, InspectorElementId, LayoutId, ListOffset, Pixels, Size,
    SpringConfig, SpringState, Window, point, px, size,
};

/// It never goes over its end, and a line of text settles in 0.3 s. The stiffness is the square of the
/// frequency, the damping twice the frequency.
const SPRING: SpringConfig = SpringConfig::new(361., 38., 1.);

/// Nobody sees a smaller distance.
const NOTHING: f32 = 0.5;

/// The first change after a conversation is opened can be what has come while it was out of sight. Its text
/// is laid out some frames later, so only what comes after it glides.
const CAUGHT_UP: u8 = 2;

/// What one frame begins with.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub now: Instant,
    /// The panel of the conversation.
    pub size: Size<Pixels>,
    /// An answer is being written and the panel follows its end.
    pub follows: bool,
}

/// How much lower the rows are drawn than they belong. The places of rows are from the top of the panel.
#[derive(Default)]
pub(crate) struct Glide {
    distance: SpringState,
    /// The last frame, when its rows can be compared with those of the next one.
    last: Option<Frame>,
    /// Where the rows were in the last frame and where they are in this one, by their names.
    before: HashMap<String, Pixels>,
    places: HashMap<String, Pixels>,
    /// It is known how much the conversation has grown since the last frame.
    is_measured: bool,
    /// How high the row is that stands still at the end.
    standing: Pixels,
    /// How many times something has come since the conversation was opened, counted up to `CAUGHT_UP`.
    changes: u8,
    /// What is drawn at the top of the panel while the list has another place there.
    top: Option<ListOffset>,
}

impl Glide {
    /// What is drawn next has nothing to do with what was drawn before: another conversation, or the same
    /// one that was not in sight.
    pub fn rest(&mut self) {
        *self = Self::default();
    }

    /// Something has come since the conversation was opened. What was there before does not glide.
    pub fn wake(&mut self) {
        self.changes = (self.changes + 1).min(CAUGHT_UP);
    }

    /// The place of the list that would show the same as what is drawn now. `None` is the one it has.
    pub fn top(&self) -> Option<ListOffset> {
        self.top
    }

    pub fn is_live(&self) -> bool {
        self.changes == CAUGHT_UP
    }

    fn begin(&mut self, frame: Frame) {
        let last = self.last.filter(|it| it.size.width == frame.size.width);
        let Some(last) = last.filter(|_| frame.follows) else {
            *self = Self {
                last: Some(frame).filter(|it| it.follows),
                // There is nothing to compare this one with.
                is_measured: true,
                changes: self.changes,
                standing: self.standing,
                ..Self::default()
            };
            return;
        };
        let passed = frame.now.saturating_duration_since(last.now);
        self.distance = SPRING.step(self.distance, 0., passed.as_secs_f32());
        if SPRING.is_settled(self.distance, 0., NOTHING) {
            self.distance = SpringState::default();
        }
        self.before = std::mem::take(&mut self.places);
        self.top = None;
        // The places are from the top, and in another height they have moved without any growth.
        self.is_measured = last.size.height != frame.size.height;
        self.last = Some(frame);
    }

    /// The first row that was there in the last frame too says by how much the conversation has grown.
    fn place(&mut self, row: &str, top: Pixels) {
        self.places.insert(row.to_string(), top);
        let Some(frame) = self.last else { return };
        if std::mem::replace(&mut self.is_measured, true) {
            return;
        }
        let before = self.before.get(row).filter(|_| self.is_live());
        let grown = before.map(|before| *before - top);
        let height = frame.size.height;
        // Such as a long text that is laid out only now: nobody could follow that with their eyes.
        let Some(grown) = grown.filter(|it| it.abs() < height) else {
            self.distance = SpringState::default();
            return;
        };
        let distance = self.distance.position + grown.as_f32();
        self.distance.position = distance.clamp(0., height.as_f32() / 2.);
    }

    fn distance(&self) -> Pixels {
        px(self.distance.position.max(0.))
    }

    fn is_moving(&self) -> bool {
        self.distance != SpringState::default()
    }
}

/// Around the list: says what the frame is, and asks for another one until the glide ends.
pub(crate) struct Gliding {
    pub glide: Rc<RefCell<Glide>>,
    pub scroller: Entity<MessageScrollerState>,
    pub is_written: bool,
    pub list: AnyElement,
}

impl Element for Gliding {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.list.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let follows = self.is_written
            && !cx.reduce_motion()
            && self.scroller.read(cx).is_following_tail();
        self.glide.borrow_mut().begin(Frame {
            now: cx.background_executor().now(),
            size: bounds.size,
            follows,
        });
        self.list.prepaint(window, cx);
        if self.glide.borrow().is_moving() {
            window.request_animation_frame();
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.list.paint(window, cx);
    }
}

/// Draws a row of the list by its index.
pub(crate) type DrawRow = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

/// Around a row of the list.
pub(crate) struct GlidingRow {
    pub glide: Rc<RefCell<Glide>>,
    pub ix: usize,
    /// The same in each frame. `None` is the row that stands still at the end.
    pub name: Option<String>,
    pub row: AnyElement,
    pub draw: DrawRow,
}

/// What of a row is in sight, and the rows before it that the list does not draw.
pub(crate) struct Placed {
    mask: Option<ContentMask<Pixels>>,
    above: Vec<AnyElement>,
}

impl GlidingRow {
    /// The rows before this one up to the top of the panel, the nearest first, and the height of each.
    fn rows_above(
        &self,
        gap: Pixels,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<(AnyElement, Pixels)> {
        let mut rows = Vec::new();
        let (mut left, mut ix) = (gap, self.ix);
        let space =
            size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        while left > px(0.) && ix > 0 {
            ix -= 1;
            let mut row = (self.draw)(ix, window, cx);
            let height = row.layout_as_root(space, window, cx).height;
            left -= height;
            rows.push((row, height));
        }
        rows
    }
}

impl Element for GlidingRow {
    type RequestLayoutState = ();
    type PrepaintState = Placed;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.row.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Placed {
        let seen = window.content_mask().bounds;
        let (distance, standing, is_first) = {
            let mut glide = self.glide.borrow_mut();
            let Some(name) = &self.name else {
                glide.standing = bounds.size.height;
                drop(glide);
                self.row.prepaint(window, cx);
                return Placed {
                    mask: None,
                    above: Vec::new(),
                };
            };
            let is_first = glide.places.is_empty();
            glide.place(name, bounds.top() - seen.top());
            (glide.distance(), glide.standing, is_first)
        };
        if distance == px(0.) {
            self.row.prepaint(window, cx);
            return Placed {
                mask: None,
                above: Vec::new(),
            };
        }

        // Whole pixels of the display, or the letters would tremble.
        let scale = window.scale_factor();
        let distance = px((distance.as_f32() * scale).round() / scale);
        // What is new comes out above the row that stands still.
        let end = point(seen.right(), seen.bottom() - standing);
        let mask = ContentMask {
            bounds: Bounds::from_corners(seen.origin, end),
        };
        let top = bounds.top() + distance;
        let gap = if is_first { top - seen.top() } else { px(0.) };
        let above = self.rows_above(gap, bounds.size.width, window, cx);
        let above = window.with_content_mask(Some(mask), |window| {
            window.with_element_offset(point(px(0.), distance), |window| {
                self.row.prepaint(window, cx);
            });
            let (mut top, mut ix) = (top, self.ix);
            let mut drawn = Vec::new();
            for (mut row, height) in above {
                top -= height;
                ix -= 1;
                row.prepaint_at(point(bounds.left(), top), window, cx);
                drawn.push(row);
            }
            if is_first {
                self.glide.borrow_mut().top = Some(ListOffset {
                    item_ix: ix,
                    offset_in_item: (seen.top() - top).max(px(0.)),
                });
            }
            drawn
        });
        Placed {
            mask: Some(mask),
            above,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        placed: &mut Placed,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(placed.mask, |window| {
            for row in &mut placed.above {
                row.paint(window, cx);
            }
            self.row.paint(window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// The height of one line.
    const LINE: f32 = 20.;

    /// A conversation in a panel, drawn sixty times a second.
    struct Panel {
        glide: Glide,
        frame: Frame,
        /// Where the row in sight is.
        top: f32,
    }

    impl Panel {
        fn new() -> Self {
            let frame = Frame {
                now: Instant::now(),
                size: size(px(300.), px(400.)),
                follows: true,
            };
            let mut panel = Self {
                glide: Glide::default(),
                frame,
                top: 100.,
            };
            panel.glide.wake();
            panel.glide.wake();
            panel.draw(0.);
            panel
        }

        /// The next frame, in which the conversation has grown. Returns by how much lower it is drawn.
        fn draw(&mut self, grown: f32) -> f32 {
            self.frame.now += Duration::from_millis(16);
            self.top -= grown;
            self.glide.begin(self.frame);
            self.glide.place("a", px(self.top));
            self.glide.place("b", px(self.top + 50.));
            self.glide.distance().as_f32()
        }
    }

    #[test]
    fn a_new_line_comes_from_below_and_settles() {
        let mut panel = Panel::new();
        assert_eq!(panel.draw(0.), 0.);
        assert_eq!(panel.draw(LINE), LINE, "nothing has moved yet");
        let mut distances = vec![LINE];
        while panel.glide.is_moving() {
            distances.push(panel.draw(0.));
        }
        assert!(distances.is_sorted_by(|a, b| a > b), "{distances:?}");
        let took = distances.len() * 16;
        assert!((250..=350).contains(&took), "{took} ms");
        assert!(!panel.glide.is_moving());
    }

    #[test]
    fn a_steady_answer_moves_all_the_time_and_evenly() {
        let mut panel = Panel::new();
        // A line each tenth of a second.
        let seen: Vec<_> = (0..120)
            .map(|ix| {
                let grown = if ix % 6 == 0 { LINE } else { 0. };
                let distance = panel.draw(grown);
                panel.top + distance
            })
            .collect();
        let steps: Vec<_> = seen.windows(2).map(|it| it[0] - it[1]).collect();
        assert!(steps.iter().all(|it| *it >= 0.), "{steps:?}");
        // Without the glide each sixth step would be the whole line.
        let steady = &steps[30..];
        let most = steady.iter().copied().fold(0., f32::max);
        assert!(most < LINE / 2., "{most}");
        assert!(steady.iter().all(|it| *it > 0.), "{steady:?}");
    }

    #[test]
    fn it_is_never_late_by_more_than_half_of_the_panel() {
        let mut panel = Panel::new();
        for _ in 0..10 {
            assert!(panel.draw(150.) <= 200.);
        }
        assert_eq!(panel.draw(150.), 200.);
        // More than a panel at once is no step of an answer.
        assert_eq!(panel.draw(500.), 0.);
        assert!(!panel.glide.is_moving());
    }

    #[test]
    fn what_ends_it_shows_the_rest_at_once() {
        // A scroll of the user, the end of the turn and reduced motion.
        let mut panel = Panel::new();
        panel.draw(LINE);
        panel.frame.follows = false;
        assert_eq!(panel.draw(LINE), 0.);
        assert!(!panel.glide.is_moving());
        // Back at the end, only what comes from then on glides.
        panel.frame.follows = true;
        assert_eq!(panel.draw(LINE), 0.);
        assert_eq!(panel.draw(LINE), LINE);

        // All lines break elsewhere.
        panel.frame.size.width = px(200.);
        assert_eq!(panel.draw(LINE), 0.);
        assert_eq!(panel.draw(LINE), LINE);

        // Opened again: what has come meanwhile is there at once.
        panel.glide.rest();
        assert_eq!(panel.draw(LINE), 0.);
        panel.glide.wake();
        assert_eq!(panel.draw(LINE), 0.);
        panel.glide.wake();
        assert_eq!(panel.draw(LINE), LINE);
    }

    #[test]
    fn another_height_of_the_panel_is_no_growth() {
        let mut panel = Panel::new();
        let before = panel.draw(LINE);
        panel.frame.size.height = px(300.);
        let after = panel.draw(100.);
        assert!(after > 0. && after < before, "{after}");
        assert!(panel.draw(0.) < after);
    }

    #[test]
    fn what_gets_shorter_does_not_go_over_its_end() {
        let mut panel = Panel::new();
        panel.draw(LINE);
        assert_eq!(panel.draw(-3. * LINE), 0.);
        while panel.glide.is_moving() {
            assert!(panel.draw(0.) >= 0.);
        }
        // Another row is the first one in sight, so nobody knows how far it has moved.
        panel.draw(LINE);
        panel.glide.places.clear();
        assert_eq!(panel.draw(LINE), 0.);
    }
}

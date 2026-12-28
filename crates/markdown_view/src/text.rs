//! The text view Markdown is shown with.
//!
//! floem's `RichText` can show styled text but has no selection, cannot tell
//! which part of the text was clicked and cannot draw backgrounds or lines,
//! while `Label` has selection but only one style. [`MdText`] is built from
//! the same public pieces as those two ([`TextLayoutState`] measured by a
//! layout node of its own) and adds what Markdown needs:
//!
//! - backgrounds behind byte ranges (inline code) and lines through byte
//!   ranges (strikethrough) or under them, drawn over the laid-out glyph runs,
//! - formulas drawn over the blanks that keep their place, and backgrounds
//!   behind whole lines,
//! - links that are hit-tested per byte range, so each link of a wrapped
//!   paragraph is clickable on its own,
//! - selection by dragging and copying the selection.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use floem::{
    View, ViewId, accesskit,
    context::{EventCx, PaintCx, UpdateCx},
    event::{
        Event, EventPropagation, FocusEvent, KeyEvent, Phase,
        listener::{self, EventListenerTrait},
    },
    kurbo::{Line, Point, Rect, Size, Stroke},
    peniko::{Brush, Color},
    prelude::Renderer,
    reactive::{RwSignal, SignalUpdate, UpdaterEffect},
    style::{CursorStyle, NoWrapOverflow, TextOverflow},
    taffy,
    text::{
        Affinity, Alignment, AttrsList, OverflowWrap, TextLayoutState,
        TextSelection, WordBreak,
    },
    ui_events::{
        keyboard::{Code, KeyState, KeyboardEvent, Modifiers},
        pointer::{PointerButton, PointerButtonEvent, PointerEvent},
    },
    view::LayoutNodeCx,
};

use crate::drawing::Drawing;

/// A line drawn along a byte range of the text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Strike {
    pub range: Range<usize>,
    pub color: Color,
    /// Thickness of the line in pixels.
    pub width: f64,
    /// How far down the line box the line is, from 0 to 1.
    pub height: f64,
}

impl Strike {
    /// The height of a line through the text: the middle of the x-height sits
    /// a little below the middle of the line box.
    pub(crate) const THROUGH: f64 = 0.56;
    /// The height of a line under the text.
    pub(crate) const UNDER: f64 = 0.86;
}

/// A formula in the text.
#[derive(Debug)]
pub(crate) struct Formula {
    /// Byte range of the blanks that keep its place.
    pub range: Range<usize>,
    /// What stands for it in copied text and for a screen reader.
    pub source: String,
    pub drawing: Drawing,
}

/// Everything [`MdText`] shows. It is rebuilt whenever the theme changes.
pub(crate) struct TextSpec {
    pub text: String,
    /// The formulas in the text, in order.
    pub formulas: Vec<Formula>,
    pub attrs: AttrsList,
    /// Rounded backgrounds behind byte ranges.
    pub backgrounds: Vec<(Range<usize>, Color)>,
    /// Backgrounds of the lines that byte ranges are on, as wide as the view.
    pub lines: Vec<(Range<usize>, Color)>,
    /// Lines through and under byte ranges.
    pub strikes: Vec<Strike>,
    /// Byte ranges that are clickable; a click reports the index.
    pub links: Vec<Range<usize>>,
    /// Background of the selection.
    pub selection: Color,
    /// How lines wrap at the width of the view.
    pub wrap: Wrap,
    /// Horizontal alignment of the lines.
    pub align: Option<Alignment>,
}

impl TextSpec {
    /// The text in `range` with the source of the formulas in place of their
    /// blanks. A formula the range has only a part of is there as a whole.
    fn source_of(&self, range: Range<usize>) -> String {
        let mut out = String::with_capacity(range.len());
        let mut at = range.start;
        for formula in &self.formulas {
            if formula.range.end <= at || formula.range.start >= range.end {
                continue;
            }
            out.push_str(self.text.get(at..formula.range.start).unwrap_or_default());
            out.push_str(&formula.source);
            at = formula.range.end;
        }
        out.push_str(self.text.get(at..range.end).unwrap_or_default());
        out
    }
}

/// How the lines of a text wrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wrap {
    /// One line per line of the text.
    None,
    /// Between words only. The narrowest the text gets is its longest word,
    /// which is what a table column should shrink to.
    Words,
    /// Between words, and inside a word that is wider than the view.
    Anywhere,
}

/// How the text is announced in the accessibility tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextRole {
    /// A label whose value is the text, like floem's own text views.
    Text,
    /// A heading of the given level whose label is the text.
    Heading(u8),
    /// Preformatted code whose value is the text.
    Code,
}

#[derive(Debug, Clone, PartialEq)]
enum Press {
    None,
    /// The button is down and the pointer has not moved yet: a release is a
    /// click, a move starts a selection.
    Ready {
        origin: Point,
        selection: TextSelection,
    },
    Selecting(TextSelection),
    Selected(TextSelection),
}

thread_local! {
    /// The view whose text is pressed or selected.
    static SELECTED: Cell<Option<ViewId>> = const { Cell::new(None) };
}

/// Whether `view` is a text that is pressed or has a selection. It needs the focus then, for the
/// shortcut that copies the selection, and loses the selection with it.
pub fn keeps_focus(view: ViewId) -> bool {
    SELECTED.get() == Some(view)
}

/// Where the first line of each link is, in the coordinates of the view.
/// `None` for a link that has no geometry (yet).
pub(crate) type LinkRects = Vec<Option<Rect>>;

/// Styled, selectable text with clickable ranges.
pub(crate) struct MdText {
    id: ViewId,
    spec: TextSpec,
    layout_data: Rc<RefCell<TextLayoutState>>,
    text_node: Option<taffy::NodeId>,
    press: Press,
    role: TextRole,
    on_link: Option<Rc<dyn Fn(usize, bool)>>,
    copy: Option<Rc<dyn Fn(String)>>,
    link_rects: Option<RwSignal<LinkRects>>,
    known_link_rects: LinkRects,
    over_link: bool,
}

impl MdText {
    /// Shows what `spec` returns and follows it.
    pub(crate) fn new(spec: impl Fn() -> TextSpec + 'static) -> Self {
        let id = ViewId::new();
        let spec = UpdaterEffect::new(spec, move |spec| id.update_state(spec));
        let layout_data = Rc::new(RefCell::new(TextLayoutState::new(Some(id))));
        let mut view = Self {
            id,
            spec,
            layout_data,
            text_node: None,
            press: Press::None,
            role: TextRole::Text,
            on_link: None,
            copy: None,
            link_rects: None,
            known_link_rects: Vec::new(),
            over_link: false,
        };
        view.shape();
        view.set_taffy_layout();
        id.set_cursor(Some(CursorStyle::Text));
        view
    }

    /// Sets how the text is announced in the accessibility tree.
    pub(crate) fn role(mut self, role: TextRole) -> Self {
        self.role = role;
        self
    }

    /// Runs `on_link` with the index of the clicked link range, and whether the shortcut key
    /// was held.
    pub(crate) fn on_link(mut self, on_link: Rc<dyn Fn(usize, bool)>) -> Self {
        self.on_link = Some(on_link);
        self
    }

    /// Hands the selected text to `copy` when the user copies it.
    pub(crate) fn on_copy(mut self, copy: Rc<dyn Fn(String)>) -> Self {
        self.copy = Some(copy);
        self
    }

    /// Keeps `rects` up to date with where the links are painted.
    pub(crate) fn link_rects(mut self, rects: RwSignal<LinkRects>) -> Self {
        self.link_rects = Some(rects);
        // The links move when the text is laid out again, also while the
        // view is scrolled out of sight and not painted.
        self.id
            .register_listener(listener::LayoutChanged::listener_key());
        self
    }

    fn shape(&mut self) {
        let overflow = match self.spec.wrap {
            Wrap::None => TextOverflow::NoWrap(NoWrapOverflow::Clip),
            Wrap::Words => TextOverflow::Wrap {
                overflow_wrap: OverflowWrap::Normal,
                word_break: WordBreak::Normal,
            },
            Wrap::Anywhere => TextOverflow::Wrap {
                overflow_wrap: OverflowWrap::BreakWord,
                word_break: WordBreak::Normal,
            },
        };
        let mut data = self.layout_data.borrow_mut();
        data.clear_overflow_state();
        data.set_text_overflow(overflow);
        data.set_text(&self.spec.text, self.spec.attrs.clone(), self.spec.align);
    }

    fn set_taffy_layout(&mut self) {
        let taffy_node = self.id.taffy_node();
        let taffy = self.id.taffy();
        let mut taffy = taffy.borrow_mut();
        let text_node = match taffy.new_leaf(text_node_style(self.spec.align)) {
            Ok(node) => node,
            Err(error) => {
                tracing::error!("markdown text view has no layout node: {error}");
                return;
            }
        };
        let measure =
            TextLayoutState::create_taffy_layout_fn(self.layout_data.clone());
        let finalize = TextLayoutState::create_finalize_fn(self.layout_data.clone());
        if let Err(error) = taffy.set_node_context(
            text_node,
            Some(LayoutNodeCx::Custom {
                measure,
                finalize: Some(finalize),
                baseline: None,
            }),
        ) {
            tracing::error!("markdown text view cannot be measured: {error}");
        }
        if let Err(error) = taffy.set_children(taffy_node, &[text_node]) {
            tracing::error!("markdown text view cannot be laid out: {error}");
            return;
        }
        self.text_node = Some(text_node);
    }

    fn mark_text_dirty(&self) {
        if let Some(text_node) = self.text_node
            && let Err(error) = self.id.taffy().borrow_mut().mark_dirty(text_node)
        {
            tracing::warn!(
                "markdown text view could not be marked for layout: {error}"
            );
        }
        if let Err(error) = self.id.mark_view_layout_dirty() {
            tracing::warn!(
                "markdown text view could not be marked for layout: {error}"
            );
        }
        self.id.request_layout();
        self.id.request_paint();
    }

    /// Where the text is drawn from, relative to the view.
    fn text_origin(&self) -> Point {
        self.text_node
            .and_then(|text_node| {
                self.id
                    .content_rect_relative(text_node, self.id.taffy_node())
            })
            .unwrap_or_default()
            .origin()
    }

    /// The byte index in the text nearest to `point`.
    fn hit(&self, point: Point) -> Option<floem::text::Cursor> {
        let origin = self.text_origin();
        self.layout_data
            .borrow()
            .with_effective_text_layout(|layout| {
                layout.hit_test(point - origin.to_vec2())
            })
    }

    /// The rectangles covering the byte range, in view coordinates.
    fn range_rects(&self, range: &Range<usize>, origin: Point) -> Vec<Rect> {
        let mut rects = Vec::new();
        if range.start < range.end && range.end <= self.spec.text.len() {
            self.layout_data.borrow().selection_rects_for_byte_range(
                range.start,
                range.end,
                origin,
                |rect| rects.push(rect),
            );
        }
        rects
    }

    /// The top and bottom of the lines the byte range is on, relative to the
    /// text. An empty line has them too.
    fn line_extent(&self, range: &Range<usize>) -> Option<(f64, f64)> {
        let data = self.layout_data.borrow();
        let layout = data.get_effective_text_layout()?;
        let first = layout.line_metrics_at(range.start, Affinity::Downstream)?;
        let last = layout.line_metrics_at(range.end, Affinity::Upstream)?;
        let bottom = last.bottom.max(first.bottom);
        Some((f64::from(first.top), f64::from(bottom)))
    }

    fn draw_formula(&self, cx: &mut PaintCx, formula: &Formula, origin: Point) {
        let Some(place) = self.range_rects(&formula.range, origin).first().copied()
        else {
            return;
        };
        let baseline = {
            let data = self.layout_data.borrow();
            data.get_effective_text_layout().and_then(|layout| {
                layout.line_metrics_at(formula.range.start, Affinity::Downstream)
            })
        };
        let Some(baseline) = baseline.map(|line| f64::from(line.baseline)) else {
            return;
        };
        let drawing = &formula.drawing;
        let top = origin.y + baseline - f64::from(drawing.height);
        let size = Size::new(
            f64::from(drawing.width),
            f64::from(drawing.height + drawing.depth),
        );
        cx.draw_svg(
            floem::RendererSvg {
                tree: &drawing.tree,
                hash: &drawing.hash,
            },
            Rect::from_origin_size((place.x0, top), size),
            None::<&Brush>,
        );
    }

    /// Index of the link drawn at `point`, if any.
    fn link_at(&self, point: Point) -> Option<usize> {
        if self.spec.links.is_empty() {
            return None;
        }
        let origin = self.text_origin();
        self.spec.links.iter().position(|range| {
            self.range_rects(range, origin)
                .iter()
                .any(|rect| rect.contains(point))
        })
    }

    fn selection(&self) -> Option<TextSelection> {
        match self.press {
            Press::Selecting(selection) | Press::Selected(selection)
                if !selection.is_collapsed() =>
            {
                Some(selection)
            }
            Press::None
            | Press::Ready { .. }
            | Press::Selecting(_)
            | Press::Selected(_) => None,
        }
    }

    /// The selected text, if any.
    fn selected_text(&self) -> Option<String> {
        let selection = self.selection()?;
        let data = self.layout_data.borrow();
        let layout = data.get_effective_text_layout()?;
        let range = layout.selection_text_range(&selection);
        Some(self.spec.source_of(range))
    }

    /// Tells [`keeps_focus`] what is so.
    fn tell_selection(&self) {
        if !matches!(self.press, Press::None) {
            SELECTED.set(Some(self.id));
        } else if keeps_focus(self.id) {
            SELECTED.set(None);
        }
    }

    fn drag_to(&mut self, point: Point) {
        let Some(focus) = self.hit(point) else {
            return;
        };
        let data = self.layout_data.borrow();
        let Some(layout) = data.get_effective_text_layout() else {
            return;
        };
        self.press = match self.press {
            Press::Ready { selection, .. } => {
                Press::Selecting(layout.begin_selection(selection.anchor(), focus))
            }
            Press::Selecting(selection) | Press::Selected(selection) => {
                Press::Selecting(layout.selection(selection.anchor(), focus))
            }
            Press::None => Press::None,
        };
    }

    fn end_press(&mut self) {
        self.press = match self.press {
            Press::Selecting(selection) if !selection.is_collapsed() => {
                Press::Selected(selection)
            }
            Press::Selected(selection) => Press::Selected(selection),
            Press::None | Press::Ready { .. } | Press::Selecting(_) => Press::None,
        };
        self.id.request_paint();
    }

    fn select_all(&mut self) {
        let data = self.layout_data.borrow();
        if let Some(layout) = data.get_effective_text_layout() {
            self.press = Press::Selected(
                layout.selection_from_byte_range(0, self.spec.text.len()),
            );
        }
        drop(data);
        self.id.request_paint();
    }

    /// Does what the event asks for.
    fn handle(&mut self, cx: &mut EventCx) -> EventPropagation {
        if listener::LayoutChanged::extract(&cx.event).is_some() {
            let origin = self.text_origin();
            self.publish_link_rects(origin);
            return EventPropagation::Continue;
        }
        match &cx.event {
            Event::Focus(FocusEvent::Lost) => {
                self.press = Press::None;
                self.id.request_paint();
            }
            Event::Pointer(PointerEvent::Down(PointerButtonEvent {
                state,
                pointer,
                button,
            })) if *button == Some(PointerButton::Primary) => {
                let point = state.logical_point();
                let selection = self.hit(point).and_then(|cursor| {
                    self.layout_data
                        .borrow()
                        .get_effective_text_layout()
                        .map(|layout| layout.collapsed_selection(cursor))
                });
                self.press = match selection {
                    Some(selection) => Press::Ready {
                        origin: point,
                        selection,
                    },
                    None => Press::None,
                };
                if let Some(pointer_id) = pointer.pointer_id {
                    self.id.set_pointer_capture(pointer_id);
                }
                self.id.request_paint();
            }
            Event::Pointer(PointerEvent::Move(update)) => {
                let point = update.current.logical_point();
                match self.press {
                    Press::Ready { origin, .. } => {
                        // Small moves while clicking do not start a selection.
                        if origin.distance(point) > 2.0 {
                            self.drag_to(point);
                            self.id.request_focus();
                            self.id.request_paint();
                        }
                    }
                    Press::Selecting(_) => {
                        self.drag_to(point);
                        self.id.request_paint();
                    }
                    Press::None | Press::Selected(_) => self.update_cursor(point),
                }
            }
            Event::Pointer(PointerEvent::Up(PointerButtonEvent {
                state,
                pointer,
                ..
            })) => {
                // The capture is taken after the events of now: that of a fast click after its
                // end, and then the next click anywhere would come here.
                if let Some(pointer_id) = pointer.pointer_id {
                    self.id.release_pointer_capture(pointer_id);
                }
                let clicked = match self.press {
                    Press::Ready { .. } => self.link_at(state.logical_point()),
                    Press::None | Press::Selecting(_) | Press::Selected(_) => None,
                };
                self.end_press();
                if let (Some(link), Some(on_link)) = (clicked, self.on_link.clone())
                {
                    on_link(link, has_shortcut_key(state.modifiers));
                    return EventPropagation::Stop;
                }
            }
            Event::PointerCapture(floem::event::PointerCaptureEvent::Lost(_))
                if !matches!(self.press, Press::Selected(_)) =>
            {
                self.end_press();
            }
            Event::Key(KeyEvent {
                event:
                    key @ KeyboardEvent {
                        state: KeyState::Down,
                        ..
                    },
                ..
            }) if cx.phase == Phase::Target => {
                if is_shortcut(key, Code::KeyC) && self.copy_selection() {
                    return EventPropagation::Stop;
                }
                if is_shortcut(key, Code::KeyA) {
                    self.select_all();
                    return EventPropagation::Stop;
                }
            }
            _ => {}
        }
        EventPropagation::Continue
    }

    fn copy_selection(&self) -> bool {
        let Some(text) = self.selected_text() else {
            return false;
        };
        match &self.copy {
            Some(copy) => copy(text),
            None => crate::callbacks::copy_to_clipboard(text),
        }
        true
    }

    fn update_cursor(&mut self, point: Point) {
        let over_link = self.link_at(point).is_some();
        if over_link != self.over_link {
            self.over_link = over_link;
            self.id.set_cursor(Some(if over_link {
                CursorStyle::Pointer
            } else {
                CursorStyle::Text
            }));
        }
    }

    /// Tells the link overlays where the links are, when that changed.
    fn publish_link_rects(&mut self, origin: Point) {
        let Some(signal) = self.link_rects else {
            return;
        };
        let rects: LinkRects = self
            .spec
            .links
            .iter()
            .map(|range| self.range_rects(range, origin).first().copied())
            .collect();
        if rects != self.known_link_rects {
            self.known_link_rects = rects.clone();
            // Handled in `update`, outside of painting.
            self.id
                .update_state_deferred(PublishLinkRects(signal, rects));
        }
    }
}

/// The style of the layout node that measures the text. Aligned text needs
/// the width of the view to align in; other text is as wide as its lines.
fn text_node_style(align: Option<Alignment>) -> taffy::Style {
    let mut style = taffy::Style::DEFAULT;
    if align.is_some() {
        style.size.width = taffy::Dimension::percent(1.0);
    }
    style
}

/// Deferred message of [`MdText`] to itself: write the link rectangles.
struct PublishLinkRects(RwSignal<LinkRects>, LinkRects);

/// Whether the key event is the platform's shortcut with the given key.
/// Whether the platform's key for shortcuts is held, Cmd or Ctrl.
fn has_shortcut_key(modifiers: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.meta()
    } else {
        modifiers.ctrl()
    }
}

fn is_shortcut(event: &KeyboardEvent, code: Code) -> bool {
    let modifier = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    event.modifiers == modifier && event.code == code
}

impl View for MdText {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        format!("MdText: {:?}", self.spec.source_of(0..self.spec.text.len())).into()
    }

    fn view_style(&self) -> Option<floem::style::Style> {
        // Focus by pointer, so that the copy shortcut reaches the view that
        // has the selection; not a tab stop.
        Some(floem::style::Style::new().focusable())
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        let text = self.spec.source_of(0..self.spec.text.len());
        match self.role {
            TextRole::Text => {
                node.set_role(accesskit::Role::Label);
                node.set_value(text);
            }
            TextRole::Heading(level) => {
                node.set_role(accesskit::Role::Heading);
                node.set_level(usize::from(level));
                node.set_label(text);
            }
            TextRole::Code => {
                node.set_role(accesskit::Role::Code);
                node.set_value(text);
            }
        }
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        let state = match state.downcast::<TextSpec>() {
            Ok(spec) => {
                let realigned = spec.align.is_some() != self.spec.align.is_some();
                self.spec = *spec;
                self.press = Press::None;
                if realigned
                    && let Some(text_node) = self.text_node
                    && let Err(error) = self
                        .id
                        .taffy()
                        .borrow_mut()
                        .set_style(text_node, text_node_style(self.spec.align))
                {
                    tracing::warn!(
                        "markdown text view could not be realigned: {error}"
                    );
                }
                self.shape();
                self.mark_text_dirty();
                self.id.request_semantics();
                return;
            }
            Err(state) => state,
        };
        // Only the states this view sends itself come here.
        if let Ok(publish) = state.downcast::<PublishLinkRects>() {
            let PublishLinkRects(signal, rects) = *publish;
            signal.set(rects);
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        let propagation = self.handle(cx);
        self.tell_selection();
        propagation
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        if self.spec.text.is_empty() {
            return;
        }
        let origin = self.text_origin();

        let width = self.id.layout_rect_in_parent().width();
        for (range, color) in &self.spec.lines {
            if let Some((top, bottom)) = self.line_extent(range) {
                let rect = Rect::new(0.0, origin.y + top, width, origin.y + bottom);
                cx.fill(&rect, *color, 0.0);
            }
        }

        for (range, color) in &self.spec.backgrounds {
            for rect in self.range_rects(range, origin) {
                // The rectangle is the full line box; a code span is lower.
                let shrink = rect.height() * 0.1;
                let rect = Rect::new(
                    rect.x0 - 2.0,
                    rect.y0 + shrink,
                    rect.x1 + 2.0,
                    rect.y1 - shrink,
                );
                cx.fill(&rect.to_rounded_rect(3.0), *color, 0.0);
            }
        }

        if let Some(selection) = self.selection() {
            let color = self.spec.selection;
            self.layout_data.borrow().selection_rects_for_selection(
                &selection,
                origin,
                |rect| {
                    cx.fill(&rect, color, 0.0);
                },
            );
        }

        self.layout_data
            .borrow()
            .with_effective_text_layout(|layout| layout.draw(cx, origin));

        for formula in &self.spec.formulas {
            self.draw_formula(cx, formula, origin);
        }

        for strike in &self.spec.strikes {
            for rect in self.range_rects(&strike.range, origin) {
                let y = rect.y0 + rect.height() * strike.height;
                cx.stroke(
                    &Line::new((rect.x0, y), (rect.x1, y)),
                    strike.color,
                    &Stroke::new(strike.width),
                );
            }
        }

        self.publish_link_rects(origin);
    }
}

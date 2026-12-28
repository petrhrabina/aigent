//! Scroll synchronisation between the Markdown source and its preview.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use floem::{
    ViewId,
    kurbo::{Point, Rect},
    reactive::{RwSignal, SignalGet, SignalUpdate},
};
use markdown::Document;

use crate::{
    key::BlockKey,
    layout::{BlockExtent, line_at_offset, offset_of_line},
};

/// How long after a scroll request scroll events are attributed to it.
const PROGRAMMATIC_WINDOW: Duration = Duration::from_millis(150);

/// A place in a document, see [`MarkdownScroll::hold`].
#[derive(Debug, Clone, PartialEq)]
pub enum ScrollPlace {
    /// The source line, 0-based.
    Line(usize),
    /// The heading a link `#fragment` points at, without the `#`.
    Anchor(String),
    /// The distance from the top in pixels, see [`MarkdownScroll::offset`].
    Offset(f64),
}

/// Height of the area brought into view when the host owns the scrolling.
const REVEAL_HEIGHT: f64 = 48.0;

#[derive(Default)]
struct Registry {
    document: Option<Rc<Document>>,
    /// Keys of the top-level blocks of `document`, in order.
    keys: Vec<BlockKey>,
    /// The views of the top-level blocks that are currently built.
    views: HashMap<BlockKey, ViewId>,
    /// The view offsets are measured in: the content of the scroll view.
    content: Option<ViewId>,
    /// Whether the Markdown view has its own scroll view.
    owns_scroll: bool,
    /// Scroll events up to this instant come from a scroll request.
    programmatic_until: Option<Instant>,
    /// Vertical offset of the viewport at the last scroll event.
    last_offset: f64,
    /// Where to stay until the user scrolls.
    held: Option<ScrollPlace>,
    /// The block at the top of the view when the document was replaced, and how much of it was
    /// above the view: it stays there until the user scrolls.
    kept: Option<(BlockKey, f64)>,
}

struct Inner {
    registry: RefCell<Registry>,
    target: RwSignal<Option<Point>>,
    first_visible_line: RwSignal<usize>,
    user_scrolled_line: RwSignal<Option<usize>>,
}

/// Handle for scrolling a Markdown view and for following its scrolling.
///
/// Create one with [`MarkdownScroll::new`] in the scope that owns the
/// preview, pass it to [`crate::markdown_view_with_scroll`] and keep a clone.
/// The handle is cheap to clone; all clones refer to the same view.
///
/// Source lines are 0-based, as in [`markdown::SourceSpan`]. Positions are
/// resolved per top-level block and interpolated inside a block by its line
/// count, so a long list or code block still scrolls smoothly with the
/// source.
///
/// A handle belongs to one Markdown view at a time.
#[derive(Clone)]
pub struct MarkdownScroll {
    inner: Rc<Inner>,
}

impl Default for MarkdownScroll {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for MarkdownScroll {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let registry = self.inner.registry.borrow();
        formatter
            .debug_struct("MarkdownScroll")
            .field("blocks", &registry.keys.len())
            .field("views", &registry.views.len())
            .field("owns_scroll", &registry.owns_scroll)
            .finish()
    }
}

impl MarkdownScroll {
    /// Creates a handle. Its signals live in the current reactive scope.
    pub fn new() -> Self {
        Self {
            inner: Rc::new(Inner {
                registry: RefCell::new(Registry::default()),
                target: RwSignal::new(None),
                first_visible_line: RwSignal::new(0),
                user_scrolled_line: RwSignal::new(None),
            }),
        }
    }

    /// Scrolls so that the block showing source line `line` is at the top of
    /// the view. Returns `false` when the line cannot be located (the
    /// document is empty or not laid out yet).
    pub fn scroll_to_line(&self, line: usize) -> bool {
        self.inner.registry.borrow_mut().let_go();
        let Some(offset) = self.offset_of_line(line) else {
            tracing::debug!(line, "markdown scroll: line has no position yet");
            return false;
        };
        let (owns_scroll, block) = {
            let registry = self.inner.registry.borrow();
            (
                registry.owns_scroll,
                self.block_view_at_line(&registry, line),
            )
        };
        if owns_scroll {
            self.inner.registry.borrow_mut().programmatic_until =
                Some(Instant::now() + PROGRAMMATIC_WINDOW);
            self.inner.target.set(Some(Point::new(0.0, offset)));
            return true;
        }
        // Without a scroll view of its own the view asks the scroll views
        // around it to reveal the place.
        let Some((view, top)) = block else {
            return false;
        };
        let width = view.layout_rect_in_parent().width();
        let local = offset - top;
        view.scroll_to(Some(Rect::new(0.0, local, width, local + REVEAL_HEIGHT)));
        true
    }

    /// Goes to `place` and stays there until the user scrolls: also when the document comes or
    /// is laid out only later, and when what is above the place changes its height.
    pub fn hold(&self, place: ScrollPlace) {
        self.inner.registry.borrow_mut().held = Some(place);
        self.keep_place();
    }

    /// The distance of the top of the view from the top of the document, in pixels.
    pub fn offset(&self) -> f64 {
        self.inner.registry.borrow().last_offset
    }

    /// Scrolls to the place that is held, as after the content was laid out.
    pub(crate) fn keep_place(&self) {
        let held = self.inner.registry.borrow().held.clone();
        let offset = match held {
            None => self.inner.registry.borrow().offset_of_kept(),
            Some(ScrollPlace::Offset(offset)) => Some(offset),
            Some(ScrollPlace::Line(line)) => self.offset_of_line(line),
            Some(ScrollPlace::Anchor(fragment)) => self
                .line_of_anchor(&fragment)
                .and_then(|line| self.offset_of_line(line)),
        };
        // The document has not come yet, or has no such place.
        let Some(offset) = offset else { return };
        let mut registry = self.inner.registry.borrow_mut();
        if registry.owns_scroll && (registry.last_offset - offset).abs() > 0.5 {
            registry.programmatic_until = Some(Instant::now() + PROGRAMMATIC_WINDOW);
            drop(registry);
            self.inner.target.set(Some(Point::new(0.0, offset)));
        }
    }

    /// The source line of the block an in-document link `#fragment` points at.
    fn line_of_anchor(&self, fragment: &str) -> Option<usize> {
        let registry = self.inner.registry.borrow();
        let document = registry.document.as_ref()?;
        let path = document.resolve_anchor(fragment)?;
        Some(document.block(&path)?.span.start_line)
    }

    /// Scrolls to the block at `path` (see [`markdown::BlockPath`]).
    pub(crate) fn scroll_to_block(&self, path: &[usize]) -> bool {
        let line = {
            let registry = self.inner.registry.borrow();
            registry
                .document
                .as_ref()
                .and_then(|document| document.block(path))
                .map(|block| block.span.start_line)
        };
        match line {
            Some(line) => self.scroll_to_line(line),
            None => false,
        }
    }

    /// Scrolls to the heading an in-document link `#fragment` points at.
    /// `fragment` is given without `#`, percent-decoded. Returns `false`
    /// when no heading has that anchor.
    pub(crate) fn scroll_to_anchor(&self, fragment: &str) -> bool {
        let path = {
            let registry = self.inner.registry.borrow();
            registry
                .document
                .as_ref()
                .and_then(|document| document.resolve_anchor(fragment))
        };
        match path {
            Some(path) => self.scroll_to_block(&path),
            None => {
                tracing::debug!(
                    fragment,
                    "markdown scroll: no heading with this anchor"
                );
                false
            }
        }
    }

    /// Scrolls to the definition of the footnote with the given label.
    pub(crate) fn scroll_to_footnote(&self, label: &str) -> bool {
        let path = {
            let registry = self.inner.registry.borrow();
            registry
                .document
                .as_ref()
                .and_then(|document| document.footnote_definition(label))
        };
        match path {
            Some(path) => self.scroll_to_block(&path),
            None => false,
        }
    }

    /// The source line shown at the top of the view. Reactive: an effect
    /// that calls this reruns whenever the line changes, whatever caused the
    /// scrolling.
    pub fn first_visible_line(&self) -> usize {
        self.inner.first_visible_line.get()
    }

    /// The source line shown at the top of the view after the user last
    /// scrolled the preview; `None` until that happens. Reactive.
    ///
    /// Unlike [`Self::first_visible_line`] it does not change in response to
    /// [`Self::scroll_to_line`] and the other scroll requests, so an editor
    /// can follow it without echoing its own scrolling back.
    pub fn user_scrolled_line(&self) -> Option<usize> {
        self.inner.user_scrolled_line.get()
    }

    /// The vertical offset in the content at which source line `line` is
    /// shown, if the document is laid out.
    pub fn offset_of_line(&self, line: usize) -> Option<f64> {
        offset_of_line(&self.extents(), line)
    }

    /// The source line shown at vertical offset `offset` of the content.
    pub(crate) fn line_at_offset(&self, offset: f64) -> Option<usize> {
        line_at_offset(&self.extents(), offset)
    }

    /// The vertical extents of the top-level blocks that are laid out.
    fn extents(&self) -> Vec<BlockExtent> {
        let registry = self.inner.registry.borrow();
        let Some(document) = registry.document.as_ref() else {
            return Vec::new();
        };
        document
            .blocks
            .iter()
            .zip(&registry.keys)
            .filter_map(|(block, key)| {
                let view = *registry.views.get(key)?;
                let rect = rect_in(view, registry.content)?;
                Some(BlockExtent {
                    start_line: block.span.start_line,
                    end_line: block.span.end_line,
                    top: rect.y0,
                    bottom: rect.y1,
                })
            })
            .collect()
    }

    /// The view of the top-level block showing `line` and its top offset.
    fn block_view_at_line(
        &self,
        registry: &Registry,
        line: usize,
    ) -> Option<(ViewId, f64)> {
        let document = registry.document.as_ref()?;
        let index = *document.nearest_block_at_line(line)?.first()?;
        let view = *registry.views.get(registry.keys.get(index)?)?;
        let rect = rect_in(view, registry.content)?;
        Some((view, rect.y0))
    }

    /// The signal the scroll view follows.
    pub(crate) fn target(&self) -> RwSignal<Option<Point>> {
        self.inner.target
    }

    /// Binds the handle to a Markdown view.
    pub(crate) fn attach(&self, content: Option<ViewId>, owns_scroll: bool) {
        let mut registry = self.inner.registry.borrow_mut();
        registry.content = content;
        registry.owns_scroll = owns_scroll;
    }

    /// Records the document that is shown and the keys of its blocks.
    pub(crate) fn set_document(&self, document: Rc<Document>, keys: Vec<BlockKey>) {
        let mut registry = self.inner.registry.borrow_mut();
        let kept = registry.at_top(&keys);
        if kept.is_some() {
            registry.kept = kept;
        }
        registry.document = Some(document);
        registry.keys = keys;
    }

    /// Records the view built for the top-level block with `key`.
    pub(crate) fn register(&self, key: BlockKey, view: ViewId) {
        self.inner.registry.borrow_mut().views.insert(key, view);
    }

    /// Forgets the view of a block, unless the key was given to a newer view.
    pub(crate) fn unregister(&self, key: BlockKey, view: ViewId) {
        let mut registry = self.inner.registry.borrow_mut();
        if registry.views.get(&key) == Some(&view) {
            registry.views.remove(&key);
        }
    }

    /// The view of the top-level block with `key`, if it is built.
    #[cfg(test)]
    pub(crate) fn view_of(&self, key: BlockKey) -> Option<ViewId> {
        self.inner.registry.borrow().views.get(&key).copied()
    }

    /// The keys of the top-level blocks of the shown document.
    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<BlockKey> {
        self.inner.registry.borrow().keys.clone()
    }

    /// Called by the scroll view with the part of the content that shows.
    pub(crate) fn viewport_changed(&self, viewport: Rect) {
        let Some(line) = self.line_at_offset(viewport.y0) else {
            return;
        };
        let programmatic = {
            let mut registry = self.inner.registry.borrow_mut();
            // A change of size alone (the window, or the document while it
            // is edited) is not the user scrolling.
            let moved = (registry.last_offset - viewport.y0).abs() > 0.5;
            registry.last_offset = viewport.y0;
            if !moved {
                true
            } else {
                registry.take_programmatic()
            }
        };
        if self.inner.first_visible_line.get_untracked() != line {
            self.inner.first_visible_line.set(line);
        }
        if !programmatic {
            self.inner.registry.borrow_mut().let_go();
        }
        if !programmatic
            && self.inner.user_scrolled_line.get_untracked() != Some(line)
        {
            self.inner.user_scrolled_line.set(Some(line));
        }
    }
}

impl Registry {
    /// The first block that shows and is among `keys` too, with how much of it is above the
    /// view. None at the start of the document, where what is new is to be seen.
    fn at_top(&self, keys: &[BlockKey]) -> Option<(BlockKey, f64)> {
        if !self.owns_scroll || self.last_offset <= 0.5 {
            return None;
        }
        self.keys.iter().find_map(|key| {
            let rect = rect_in(*self.views.get(key)?, self.content)?;
            let shows = rect.y1 > self.last_offset && keys.contains(key);
            shows.then_some((*key, self.last_offset - rect.y0))
        })
    }

    /// Where the view has to be scrolled to for the block that is kept in its place.
    fn offset_of_kept(&self) -> Option<f64> {
        let (key, above) = self.kept?;
        let rect = rect_in(*self.views.get(&key)?, self.content)?;
        Some((rect.y0 + above).max(0.0))
    }

    /// No place is held any more.
    fn let_go(&mut self) {
        self.held = None;
        self.kept = None;
    }

    /// Whether a scroll event now is the result of a scroll request.
    fn take_programmatic(&mut self) -> bool {
        {
            match self.programmatic_until {
                Some(until) if Instant::now() <= until => true,
                Some(_) => {
                    self.programmatic_until = None;
                    false
                }
                None => false,
            }
        }
    }
}

/// The rectangle of `view` in the coordinates of its ancestor `ancestor`, or
/// in those of its parent when there is no ancestor to measure in.
fn rect_in(view: ViewId, ancestor: Option<ViewId>) -> Option<Rect> {
    let mut rect = view.layout_rect_in_parent();
    let Some(ancestor) = ancestor else {
        return Some(rect);
    };
    let mut current = view;
    // The content is a few levels above a block at most.
    for _ in 0..64 {
        let parent = current.parent()?;
        if parent == ancestor {
            return Some(rect);
        }
        rect = rect + parent.layout_rect_in_parent().origin().to_vec2();
        current = parent;
    }
    None
}

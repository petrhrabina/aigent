//! The column of a transcript's entries, of which only those near the viewport have views.
//!
//! floem's own virtual stack needs to know the height of each item. Here it is known only once
//! an entry was laid out, see [`Rows`]. A view that leaves the neighbourhood of the viewport is
//! kept for a while, hidden, and with it what is selected in it.

use std::{
    any::Any,
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use floem::{
    AnyView, IntoView, ParentView, View, ViewId,
    context::UpdateCx,
    event::listener,
    kurbo::{Point, Rect},
    prelude::Timer,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    style::Style,
    views::{Decorators, Empty, Scroll, Stack},
};

use super::rows::{Plan, Rows};
use crate::{
    thread::Resize,
    turns::{Item, Row, RowId, ScrollPlace},
};

/// How many views that left the neighbourhood of the viewport are kept.
const KEPT: usize = 20;

/// How near the end counts as the end.
const NEAR_END: f64 = 4.0;

type ItemOf = Rc<dyn Fn(&Row) -> Option<Item>>;

/// What a column shows.
pub(crate) struct Source {
    pub(crate) rows: RwSignal<Rc<Vec<Row>>>,
    /// Where it is scrolled to, which the column tells too.
    pub(crate) place: RwSignal<ScrollPlace>,
    /// Whether the end shows, which the column tells.
    pub(crate) at_end: RwSignal<bool>,
    /// What the next change of the heights is for.
    pub(crate) resize: Rc<Cell<Option<Resize>>>,
    /// What a row shows, when it is still there.
    pub(crate) item: ItemOf,
}

/// The rows of `source` in a scroll view, which shows its place and tells it. `build` makes the
/// view of a row, `gap` is the space around each.
pub(crate) fn row_scroll(
    source: Source,
    gap: f64,
    build: impl Fn(RwSignal<Item>) -> AnyView + 'static,
) -> Scroll {
    let Source {
        rows: shown,
        place,
        at_end,
        resize,
        item,
    } = source;
    let rows: Rc<RefCell<Rows>> = Rc::default();
    let viewport = RwSignal::new(Rect::ZERO);
    let heights = RwSignal::new(());
    let scroll_to = RwSignal::new(None);
    // The scroll that is on its way is to a row that was revealed.
    let reveals = Rc::new(Cell::new(false));

    let id = ViewId::new();
    let spaces = (RwSignal::new(0.0), RwSignal::new(0.0));
    {
        let rows = rows.clone();
        let reveals = reveals.clone();
        Effect::new(move |before: Option<(Plan, Vec<Row>)>| {
            heights.get();
            let viewport = viewport.get();
            let mut to = place.get();
            let resize = resize.take();
            if resize == Some(Resize::Open) && to == ScrollPlace::End {
                to = rows.borrow_mut().scrolled(viewport.y0, false);
                place.set(to);
            }
            let (plan, near) = shown.with(|shown| {
                let mut rows = rows.borrow_mut();
                rows.set(shown.iter().map(|row| row.id));
                let plan = rows.plan(to, viewport.y0, viewport.height());
                let near = shown[plan.range.clone()].to_vec();
                (plan, near)
            });
            if resize == Some(Resize::Close) && plan.is_end && to != ScrollPlace::End
            {
                place.set(ScrollPlace::End);
            }
            if at_end.get_untracked() != plan.is_end {
                at_end.set(plan.is_end);
            }
            if before.as_ref().is_none_or(|(_, before)| *before != near) {
                let items = near.iter().filter_map(|row| Some((row.id, item(row)?)));
                id.update_state(Near(items.collect()));
            }
            for (space, height) in [(spaces.0, plan.before), (spaces.1, plan.after)]
            {
                if space.get_untracked() != height {
                    space.set(height);
                }
            }
            if let Some(y) = plan.scroll {
                reveals.set(resize == Some(Resize::Reveal) && plan.is_end);
                scroll_to.set(Some(Point::new(0.0, y.min(1.0e9))));
            }
            (plan, near)
        });
    }

    let column = {
        let rows = rows.clone();
        let build =
            move |row: RowId, item: RwSignal<Item>, shown: RwSignal<bool>| {
                let rows = rows.clone();
                Stack::new()
                    .children(build(item))
                    .on_event_cont(listener::LayoutChanged, move |_, change| {
                        let height = change.new_box.height();
                        // A hidden one keeps the height it had.
                        let changed = shown.get_untracked()
                            && rows.borrow_mut().measured(row, height);
                        if changed {
                            heights.set(());
                        }
                    })
                    .style(move |s| {
                        s.flex_col()
                            .width_full()
                            .min_width(0.0)
                            .flex_shrink(0.0)
                            .padding_top(gap)
                            .padding_horiz(gap)
                            .apply_if(!shown.get(), |s| s.hide())
                    })
                    .into_any()
            };
        Column::new(id, spaces, gap, build)
    };

    let last_y = std::cell::Cell::new(0.0);
    Scroll::new(column)
        .on_scroll(move |shown| {
            let moved = (shown.y0 - last_y.replace(shown.y0)).abs() > 0.5;
            if moved {
                let end = id.layout_rect_in_parent().height();
                let is_end = shown.y1 >= end - NEAR_END;
                if reveals.take() && is_end {
                    // The row shows, but there is less after it than a viewport.
                    viewport.set(shown);
                    return;
                }
                let now = rows.borrow_mut().scrolled(shown.y0, is_end);
                if place.get_untracked() != now {
                    place.set(now);
                }
            }
            viewport.set(shown);
        })
        .scroll_to(move || scroll_to.get())
}

/// Message of the column to itself: the rows that need a view now.
struct Near(Vec<(RowId, Item)>);

struct Child {
    row: RowId,
    item: RwSignal<Item>,
    view: ViewId,
    scope: Scope,
    shown: RwSignal<bool>,
}

type BuildRow = dyn Fn(RowId, RwSignal<Item>, RwSignal<bool>) -> AnyView;

struct Column {
    id: ViewId,
    scope: Scope,
    /// The spaces for the rows before and after.
    spaces: (ViewId, ViewId),
    /// The space under the last row.
    gap: f64,
    /// In their order.
    children: Vec<Child>,
    /// The hidden ones, the one that was hidden last at the end.
    kept: Vec<Child>,
    build: Box<BuildRow>,
}

impl Column {
    fn new(
        id: ViewId,
        spaces: (RwSignal<f64>, RwSignal<f64>),
        gap: f64,
        build: impl Fn(RowId, RwSignal<Item>, RwSignal<bool>) -> AnyView + 'static,
    ) -> Self {
        let space = |height: RwSignal<f64>| {
            let view = Empty::new()
                .style(move |s| s.width_full().flex_shrink(0.0).height(height.get()))
                .into_any();
            let space = view.id();
            id.add_child(view);
            space
        };
        Self {
            id,
            scope: Scope::current(),
            spaces: (space(spaces.0), space(spaces.1)),
            gap,
            children: Vec::new(),
            kept: Vec::new(),
            build: Box::new(build),
        }
    }

    fn child(&self, row: RowId, item: Item) -> Child {
        let scope = self.scope.create_child();
        let shown = scope.create_rw_signal(true);
        let item = scope.create_rw_signal(item);
        let view =
            scope.enter(|| Effect::untrack(|| (self.build)(row, item, shown)));
        let view_id = view.id();
        view_id.set_parent(self.id);
        view_id.set_view(view);
        Child {
            row,
            item,
            view: view_id,
            scope,
            shown,
        }
    }

    fn apply(&mut self, near: Vec<(RowId, Item)>) {
        let mut old = std::mem::take(&mut self.children);
        let take = |list: &mut Vec<Child>, id: RowId| {
            let at = list.iter().position(|child| child.row == id)?;
            Some(list.remove(at))
        };
        for (row, item) in near {
            let child = take(&mut old, row).or_else(|| {
                let child = take(&mut self.kept, row)?;
                child.shown.set(true);
                Some(child)
            });
            let child = match child {
                Some(child) => {
                    if !child.item.with_untracked(|now| now.is_same(&item)) {
                        child.item.set(item);
                    }
                    child
                }
                None => self.child(row, item),
            };
            self.children.push(child);
        }
        for child in &old {
            child.shown.set(false);
        }
        self.kept.append(&mut old);
        let too_many = self.kept.len().saturating_sub(KEPT);
        let removed: Vec<Child> = self.kept.drain(..too_many).collect();
        let (removed, scopes): (Vec<_>, Vec<_>) = removed
            .into_iter()
            .map(|child| (child.view, child.scope))
            .unzip();
        if !scopes.is_empty() {
            // A view that was built in this update has yet to set up its children, which read
            // signals of its scope.
            Timer::after(Duration::ZERO, move || {
                scopes.into_iter().for_each(|scope| scope.dispose());
            });
        }

        let of = |children: &[Child]| {
            children.iter().map(|child| child.view).collect::<Vec<_>>()
        };
        let mut views = vec![self.spaces.0];
        views.extend(of(&self.children));
        views.push(self.spaces.1);
        views.extend(of(&self.kept));
        self.id.set_children_ids(views);
        self.id.request_remove_views(removed);
        self.id.request_layout();
        self.id.request_box_tree_commit();
        self.id.request_paint();
    }
}

impl View for Column {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Transcript Entries".into()
    }

    fn view_style(&self) -> Option<Style> {
        let style = Style::new().flex_col().width_full().min_width(0.0);
        Some(style.padding_bottom(self.gap))
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        // Only the state this view sends itself comes here.
        if let Ok(near) = state.downcast::<Near>() {
            self.apply(near.0);
        }
    }
}

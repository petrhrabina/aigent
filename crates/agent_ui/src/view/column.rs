//! The column of a transcript's entries, of which only those near the viewport have views.
//!
//! floem's own virtual stack needs to know the height of each item. Here it is known only once
//! an entry was laid out, see [`Rows`]. A view that leaves the neighbourhood of the viewport is
//! kept for a while, hidden, and with it what is selected in it.

use std::{any::Any, cell::RefCell, rc::Rc};

use floem::{
    AnyView, IntoView, ParentView, View, ViewId,
    context::UpdateCx,
    event::listener,
    kurbo::{Point, Rect},
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    style::Style,
    views::{Decorators, Empty, Scroll, Stack},
};

use super::rows::{Plan, Rows};
use crate::{
    thread::ScrollPlace,
    transcript::{Entry, EntryId},
};

/// How many views that left the neighbourhood of the viewport are kept.
const KEPT: usize = 20;

/// How near the end counts as the end.
const NEAR_END: f64 = 4.0;

/// The entries of `entries` in a scroll view, which shows `place` and tells it. `build` makes
/// the view of an entry, `gap` is the space around each.
pub(crate) fn entry_scroll(
    entries: RwSignal<Vec<Entry>>,
    place: RwSignal<ScrollPlace>,
    gap: f64,
    build: impl Fn(Entry) -> AnyView + 'static,
) -> Scroll {
    let rows: Rc<RefCell<Rows>> = Rc::default();
    let viewport = RwSignal::new(Rect::ZERO);
    let heights = RwSignal::new(());
    let scroll_to = RwSignal::new(None);

    let id = ViewId::new();
    let spaces = (RwSignal::new(0.0), RwSignal::new(0.0));
    {
        let rows = rows.clone();
        Effect::new(move |before: Option<(Plan, Vec<EntryId>)>| {
            heights.get();
            let viewport = viewport.get();
            let place = place.get();
            let (plan, near) = entries.with(|entries| {
                let mut rows = rows.borrow_mut();
                rows.set(entries.iter().map(|entry| entry.id));
                let plan = rows.plan(place, viewport.y0, viewport.height());
                let near = entries[plan.range.clone()].to_vec();
                (plan, near)
            });
            let ids: Vec<_> = near.iter().map(|entry| entry.id).collect();
            if before.as_ref().is_none_or(|(_, before)| *before != ids) {
                id.update_state(Near(near));
            }
            for (space, height) in [(spaces.0, plan.before), (spaces.1, plan.after)]
            {
                if space.get_untracked() != height {
                    space.set(height);
                }
            }
            if let Some(y) = plan.scroll {
                scroll_to.set(Some(Point::new(0.0, y.min(1.0e9))));
            }
            (plan, ids)
        });
    }

    let column = {
        let rows = rows.clone();
        let build = move |entry: Entry, shown: RwSignal<bool>| {
            let rows = rows.clone();
            let entry_id = entry.id;
            Stack::new()
                .children(build(entry))
                .on_event_cont(listener::LayoutChanged, move |_, change| {
                    let height = change.new_box.height();
                    // A hidden one keeps the height it had.
                    let changed = shown.get_untracked()
                        && rows.borrow_mut().measured(entry_id, height);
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
                let now = rows.borrow_mut().scrolled(shown.y0, is_end);
                if place.get_untracked() != now {
                    place.set(now);
                }
            }
            viewport.set(shown);
        })
        .scroll_to(move || scroll_to.get())
}

/// Message of the column to itself: the entries that need a view now.
struct Near(Vec<Entry>);

struct Child {
    entry: EntryId,
    view: ViewId,
    scope: Scope,
    shown: RwSignal<bool>,
}

struct Column {
    id: ViewId,
    scope: Scope,
    /// The spaces for the entries before and after.
    spaces: (ViewId, ViewId),
    /// The space under the last entry.
    gap: f64,
    /// In their order.
    children: Vec<Child>,
    /// The hidden ones, the one that was hidden last at the end.
    kept: Vec<Child>,
    build: Box<dyn Fn(Entry, RwSignal<bool>) -> AnyView>,
}

impl Column {
    fn new(
        id: ViewId,
        spaces: (RwSignal<f64>, RwSignal<f64>),
        gap: f64,
        build: impl Fn(Entry, RwSignal<bool>) -> AnyView + 'static,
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

    fn child(&self, entry: Entry) -> Child {
        let scope = self.scope.create_child();
        let shown = scope.create_rw_signal(true);
        let id = entry.id;
        let view = scope.enter(|| Effect::untrack(|| (self.build)(entry, shown)));
        let view_id = view.id();
        view_id.set_parent(self.id);
        view_id.set_view(view);
        Child {
            entry: id,
            view: view_id,
            scope,
            shown,
        }
    }

    fn apply(&mut self, near: Vec<Entry>) {
        let mut old = std::mem::take(&mut self.children);
        let take = |list: &mut Vec<Child>, id: EntryId| {
            let at = list.iter().position(|child| child.entry == id)?;
            Some(list.remove(at))
        };
        for entry in near {
            let child = take(&mut old, entry.id).or_else(|| {
                let child = take(&mut self.kept, entry.id)?;
                child.shown.set(true);
                Some(child)
            });
            let child = child.unwrap_or_else(|| self.child(entry));
            self.children.push(child);
        }
        for child in &old {
            child.shown.set(false);
        }
        self.kept.append(&mut old);
        let too_many = self.kept.len().saturating_sub(KEPT);
        let removed: Vec<ViewId> = self
            .kept
            .drain(..too_many)
            .map(|child| {
                child.scope.dispose();
                child.view
            })
            .collect();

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

//! The keyed column of top-level block views.
//!
//! floem's `keyed_children` keeps the views of unchanged items, but asks for
//! a full style recalculation of the parent and everything under it whenever
//! the list is evaluated. For a long document that makes every keystroke in
//! the source cost a restyle of every view of the preview. [`BlockColumn`]
//! does the same keyed bookkeeping and only asks for layout, so the cost of
//! an edit is that of the blocks that changed.

use std::{any::Any, collections::HashMap, rc::Rc};

use floem::{
    AnyView, View, ViewId,
    context::UpdateCx,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate},
    style::Style,
};
use markdown::{BlockKind, Document};

use crate::key::{BlockKey, FootnoteNumbers};

/// A top-level block as an item of the column.
pub(crate) struct BlockItem {
    pub key: BlockKey,
    pub document: Rc<Document>,
    /// Index of the block in `document.blocks`.
    pub index: usize,
    pub footnotes: Rc<FootnoteNumbers>,
}

struct Child {
    key: BlockKey,
    view: ViewId,
    scope: Scope,
}

/// Message of the column to itself: the items of a new document version.
struct NewItems(Vec<BlockItem>);

/// Called with the key and view of a block.
pub(crate) type BlockHook = Box<dyn Fn(BlockKey, ViewId)>;

/// A vertical stack of block views keyed by [`BlockKey`].
pub(crate) struct BlockColumn {
    id: ViewId,
    scope: Scope,
    children: Vec<Child>,
    build: Box<dyn Fn(&BlockItem) -> AnyView>,
    on_built: BlockHook,
    on_removed: BlockHook,
    first_heading: RwSignal<Option<u8>>,
}

impl BlockColumn {
    /// A column showing what `items` returns, following it.
    ///
    /// `build` makes the view of a block whose key is new; `on_built` and
    /// `on_removed` are told which view shows which key.
    pub(crate) fn new(
        items: impl Fn() -> Vec<BlockItem> + 'static,
        build: impl Fn(&BlockItem) -> AnyView + 'static,
        on_built: BlockHook,
        on_removed: BlockHook,
    ) -> Self {
        let id = ViewId::new();
        // The views are built in `update`, as for floem's own dynamic lists.
        Effect::new(move |_| id.update_state(NewItems(items())));
        Self {
            id,
            scope: Scope::current(),
            children: Vec::new(),
            build: Box::new(build),
            on_built,
            on_removed,
            first_heading: RwSignal::new(None),
        }
    }

    /// The level of the heading the column starts with, if it starts with
    /// one. Lets the host of the column cancel the space above it.
    pub(crate) fn first_heading(&self) -> RwSignal<Option<u8>> {
        self.first_heading
    }

    fn apply(&mut self, items: Vec<BlockItem>) {
        let first_heading = items.first().and_then(|item| {
            match &item.document.blocks.get(item.index)?.kind {
                BlockKind::Heading(heading) => Some(heading.level),
                _ => None,
            }
        });
        if self.first_heading.get_untracked() != first_heading {
            self.first_heading.set(first_heading);
        }

        let mut old: HashMap<BlockKey, Child> = self
            .children
            .drain(..)
            .map(|child| (child.key, child))
            .collect();
        let mut next = Vec::with_capacity(items.len());
        for item in &items {
            let child = match old.remove(&item.key) {
                Some(child) => child,
                None => {
                    let scope = self.scope.create_child();
                    let view =
                        scope.enter(|| Effect::untrack(|| (self.build)(item)));
                    let view_id = view.id();
                    view_id.set_parent(self.id);
                    view_id.set_view(view);
                    (self.on_built)(item.key, view_id);
                    Child {
                        key: item.key,
                        view: view_id,
                        scope,
                    }
                }
            };
            next.push(child);
        }
        let removed: Vec<ViewId> = old
            .into_values()
            .map(|child| {
                (self.on_removed)(child.key, child.view);
                child.scope.dispose();
                child.view
            })
            .collect();
        self.id
            .set_children_ids(next.iter().map(|child| child.view).collect());
        self.id.request_remove_views(removed);
        self.children = next;
        self.id.request_layout();
        self.id.request_box_tree_commit();
        self.id.request_paint();
    }
}

impl View for BlockColumn {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "MarkdownBlocks".into()
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().flex_col())
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        // Only the states this view sends itself come here.
        if let Ok(items) = state.downcast::<NewItems>() {
            self.apply(items.0);
        }
    }
}

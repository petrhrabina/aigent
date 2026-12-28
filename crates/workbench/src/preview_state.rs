//! What the main split remembers about the preview tabs: what each shows, and the ones it shows
//! on its own, see [`crate::preview_toggle`].

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use app_types::{
    editor_tab::EditorTabChild, id::MarkdownPreviewId,
    markdown_preview::MarkdownPreviewSource,
};
use bridge::docs::{Audience, Page};
use floem::reactive::{Effect, RwSignal, Scope, SignalUpdate, SignalWith};
use markdown_view::{MarkdownScroll, ScrollPlace};
use ui::dispose::dispose_after_update;

use crate::preview_history::{History, Visit};

/// The pages a tab has shown, as they last came without a problem.
type Seen = Rc<RefCell<HashMap<(String, Audience), Rc<Page>>>>;

/// What a preview tab shows and where it has been.
#[derive(Clone)]
pub(crate) struct PreviewTab {
    scope: Scope,
    pub history: RwSignal<History>,
    /// For whom its pages are.
    pub audience: RwSignal<Audience>,
    /// Asks for the page again when it changes.
    pub reloads: RwSignal<u64>,
    pub seen: Seen,
    /// The scrolling of the document that shows.
    pub scroll: Rc<RefCell<Option<MarkdownScroll>>>,
}

impl PreviewTab {
    fn new(cx: Scope, visit: Visit) -> Self {
        let scope = cx.create_child();
        Self {
            scope,
            history: scope.create_rw_signal(History::new(visit)),
            audience: scope.create_rw_signal(Audience::Humans),
            reloads: scope.create_rw_signal(0),
            seen: Rc::default(),
            scroll: Rc::default(),
        }
    }

    /// What it shows. Tracked.
    pub(crate) fn source(&self) -> MarkdownPreviewSource {
        self.history.with(|history| history.now().source.clone())
    }

    pub(crate) fn go(&self, visit: Visit) {
        let offset = self.offset();
        self.history.update(|history| history.go(visit, offset));
    }

    /// Goes back or forward. False when there is nowhere to go.
    pub(crate) fn step(&self, forward: bool) -> bool {
        let can = self
            .history
            .with_untracked(|history| history.can_step(forward));
        if can {
            let offset = self.offset();
            self.history.update(|history| {
                history.step(forward, offset);
            });
        }
        can
    }

    fn offset(&self) -> f64 {
        let scroll = self.scroll.borrow();
        scroll.as_ref().map_or(0.0, MarkdownScroll::offset)
    }
}

/// Scrolls the document `source` to where the history of `tab` says, now and whenever a link or a
/// step in the history leads to another place of it. `before` is called first each time.
pub(crate) fn follow_history(
    tab: &PreviewTab,
    source: MarkdownPreviewSource,
    scroll: &MarkdownScroll,
    before: impl Fn() + 'static,
) {
    *tab.scroll.borrow_mut() = Some(scroll.clone());
    let history = tab.history;
    let scroll = scroll.clone();
    Effect::new(move |previous: Option<()>| {
        let visit = history.with(|history| history.now().clone());
        // The view of what the tab showed before is about to go.
        if visit.source != source {
            return;
        }
        let place = match (visit.place, previous) {
            (Some(place), _) => place,
            // Built for it: it starts where it likes.
            (None, None) => return,
            (None, Some(())) => ScrollPlace::Offset(0.0),
        };
        before();
        scroll.hold(place);
    });
}

/// The preview tabs of a main split.
#[derive(Clone, Copy)]
pub(crate) struct PreviewState {
    scope: Scope,
    tabs: RwSignal<im::HashMap<MarkdownPreviewId, PreviewTab>>,
    /// The preview that follows the active Markdown document.
    pub automatic: RwSignal<Option<MarkdownPreviewId>>,
    /// The open documents whose preview the user has closed: it does not come back on its own.
    pub closed: RwSignal<HashSet<MarkdownPreviewSource>>,
}

impl PreviewState {
    pub(crate) fn new(cx: Scope) -> Self {
        Self {
            scope: cx,
            tabs: cx.create_rw_signal(im::HashMap::new()),
            automatic: cx.create_rw_signal(None),
            closed: cx.create_rw_signal(HashSet::new()),
        }
    }

    /// A new preview of `source`, to be put in a tab.
    pub(crate) fn create(&self, source: MarkdownPreviewSource) -> EditorTabChild {
        self.create_at(Visit {
            source,
            place: None,
        })
    }

    /// [`Self::create`], scrolled to the place of `visit`.
    pub(crate) fn create_at(&self, visit: Visit) -> EditorTabChild {
        let id = MarkdownPreviewId::next();
        let tab = PreviewTab::new(self.scope, visit);
        self.tabs.update(|tabs| {
            tabs.insert(id, tab);
        });
        EditorTabChild::MarkdownPreview(id)
    }

    /// The preview with `id`, while its tab is open. Tracked.
    pub(crate) fn tab(&self, id: MarkdownPreviewId) -> Option<PreviewTab> {
        self.tabs.with(|tabs| tabs.get(&id).cloned())
    }

    /// What the preview with `id` shows. Tracked.
    pub(crate) fn source(
        &self,
        id: MarkdownPreviewId,
    ) -> Option<MarkdownPreviewSource> {
        Some(self.tab(id)?.source())
    }

    /// Forgets a preview whose tab was closed.
    pub(crate) fn remove(&self, id: MarkdownPreviewId) {
        let tab = self.tabs.try_update(|tabs| tabs.remove(&id)).flatten();
        if let Some(tab) = tab {
            dispose_after_update(tab.scope);
        }
    }

    /// Lets the preview of `source` be shown on its own again.
    pub(crate) fn wanted(&self, source: &MarkdownPreviewSource) {
        if self.closed.with_untracked(|closed| closed.contains(source)) {
            self.closed.update(|closed| {
                closed.remove(source);
            });
        }
    }
}

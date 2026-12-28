//! What the views of one Markdown view share, and what a block inherits from
//! the blocks around it.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, OnceLock},
};

use floem::{
    reactive::{Memo, RwSignal, Scope, SignalGet},
    text::{Alignment, FamilyOwned},
};
use markdown::{Action, LinkTarget, classify_link};
use mermaid::{DiagramCache, RenderOptions};

use crate::{
    action_state::ActionState, callbacks::MarkdownCallbacks, inline::LinkAction,
    key::FootnoteNumbers, scroll::MarkdownScroll, theme::MarkdownTheme,
};

/// Number of diagrams kept by the cache shared by all Markdown views.
const SHARED_CACHE_CAPACITY: usize = 128;

/// The diagram cache used when the host does not supply one.
fn shared_cache() -> Arc<DiagramCache> {
    static CACHE: OnceLock<Arc<DiagramCache>> = OnceLock::new();
    CACHE
        .get_or_init(|| Arc::new(DiagramCache::new(SHARED_CACHE_CAPACITY)))
        .clone()
}

/// A theme with its font family lists parsed.
#[derive(Debug, PartialEq)]
pub(crate) struct Resolved {
    pub theme: MarkdownTheme,
    pub prose: Vec<FamilyOwned>,
    pub mono: Vec<FamilyOwned>,
}

impl Resolved {
    pub(crate) fn new(theme: MarkdownTheme) -> Self {
        let prose = FamilyOwned::parse_list(&theme.prose_font_family).collect();
        let mono = FamilyOwned::parse_list(&theme.monospace_font_family).collect();
        Self { theme, prose, mono }
    }
}

/// What every view of one Markdown view shares.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub theme: Memo<Rc<Resolved>>,
    pub callbacks: Rc<MarkdownCallbacks>,
    pub scroll: MarkdownScroll,
    pub mermaid_options: Memo<RenderOptions>,
    pub cache: Arc<DiagramCache>,
    /// Which `<details>` the user folded or unfolded, by their summary: an
    /// edit of the content builds the view anew.
    pub unfolded: Rc<RefCell<HashMap<u64, bool>>>,
    /// How far each action is: an edit around it builds its button anew.
    actions: Rc<RefCell<HashMap<Action, RwSignal<ActionState>>>>,
    scope: Scope,
}

impl Ctx {
    pub(crate) fn new(
        theme: impl Fn() -> MarkdownTheme + 'static,
        callbacks: MarkdownCallbacks,
        scroll: MarkdownScroll,
    ) -> Self {
        let theme = Memo::new(move |_| Rc::new(Resolved::new(theme())));
        // A memo of its own: diagrams are only rendered again when a colour
        // they use changes, not on every change of the theme.
        let mermaid_options =
            Memo::new(move |_| theme.get().theme.mermaid_options());
        let cache = callbacks.diagram_cache.clone().unwrap_or_else(shared_cache);
        Self {
            theme,
            callbacks: Rc::new(callbacks),
            scroll,
            mermaid_options,
            cache,
            unfolded: Rc::default(),
            actions: Rc::default(),
            scope: Scope::current(),
        }
    }

    /// The state of an action, which buttons that do the same share.
    pub(crate) fn action_state(&self, action: &Action) -> RwSignal<ActionState> {
        let mut actions = self.actions.borrow_mut();
        *actions
            .entry(action.clone())
            .or_insert_with(|| self.scope.create_rw_signal(ActionState::Idle))
    }

    /// Does what a click on a link does, `apart` one with the shortcut key held.
    pub(crate) fn activate(&self, action: &LinkAction, apart: bool) {
        if apart
            && let LinkAction::Link(link) = action
            && let Some(on_link_apart) = &self.callbacks.on_link_apart
        {
            return on_link_apart(classify_link(&link.destination), link);
        }
        match action {
            LinkAction::Link(link) => {
                let target = classify_link(&link.destination);
                if let LinkTarget::Anchor { fragment } = &target
                    && !self.scroll.scroll_to_anchor(fragment)
                {
                    tracing::debug!(
                        fragment,
                        "link to an anchor that does not exist"
                    );
                }
                match &self.callbacks.on_link {
                    Some(on_link) => on_link(target, link),
                    None => tracing::debug!(
                        destination = link.destination,
                        "link clicked but no link handler is set"
                    ),
                }
            }
            LinkAction::Footnote(label) => {
                if !self.scroll.scroll_to_footnote(label) {
                    tracing::debug!(label, "footnote definition is not shown");
                }
            }
        }
    }
}

/// Whether text is shown in the colour of body text or of a block quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Body,
    Quote,
}

/// Where in the document a block is rendered.
#[derive(Clone)]
pub(crate) struct Env {
    pub footnotes: Rc<FootnoteNumbers>,
    /// Number of lists around the block.
    pub list_depth: usize,
    pub tone: Tone,
    /// Whether the block is the first of a nested column, where a heading
    /// gets no extra space above it. The top-level column handles its first
    /// heading itself, because its blocks move while their views are kept.
    pub at_top: bool,
    /// The alignment given by an HTML element around the block.
    pub align: Option<Alignment>,
}

impl Env {
    pub(crate) fn new(footnotes: Rc<FootnoteNumbers>) -> Self {
        Self {
            footnotes,
            list_depth: 0,
            tone: Tone::Body,
            at_top: false,
            align: None,
        }
    }
}

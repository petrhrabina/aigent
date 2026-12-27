//! What the main split remembers about the Markdown previews it shows on its own, see
//! [`crate::preview_toggle`].

use std::collections::HashSet;

use app_types::{id::MarkdownPreviewId, markdown_preview::MarkdownPreviewSource};
use floem::reactive::{RwSignal, Scope, SignalUpdate, SignalWith};

/// The signals [`crate::preview_toggle`] works with.
#[derive(Clone, Copy)]
pub(crate) struct PreviewState {
    /// The preview that follows the active Markdown document.
    pub automatic: RwSignal<Option<MarkdownPreviewId>>,
    /// The open documents whose preview the user has closed: it does not come back on its own.
    pub closed: RwSignal<HashSet<MarkdownPreviewSource>>,
}

impl PreviewState {
    pub(crate) fn new(cx: Scope) -> Self {
        Self {
            automatic: cx.create_rw_signal(None),
            closed: cx.create_rw_signal(HashSet::new()),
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

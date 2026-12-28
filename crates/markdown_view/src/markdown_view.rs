//! floem views for Markdown documents.
//!
//! The crate turns a [`markdown::Document`] into floem views: headings,
//! paragraphs with inline formatting and clickable links, lists, tables,
//! block quotes and alerts, code blocks, Mermaid diagrams, formulas, images,
//! footnotes.
//! It knows nothing about the application it is embedded in: colours and
//! fonts come in through [`MarkdownTheme`], behaviour through
//! [`MarkdownCallbacks`].
//!
//! # Entry points
//!
//! - [`markdown_view`] / [`markdown_view_with_scroll`]: a whole document in
//!   a scroll view, for a preview. [`MarkdownScroll`] scrolls it to a source
//!   line or anchor and reports the source line at the top.
//! - [`markdown_blocks`]: the blocks of a document without a scroll view,
//!   for hover popups and chat messages.
//! - [`markdown_snippet`]: like [`markdown_blocks`], from Markdown source.
//!
//! All of them are reactive in the document and the theme. When the document
//! changes, blocks whose content did not change keep their views (see
//! [`BlockKey`]), so typing in the source rebuilds only the edited block and
//! does not render diagrams again.
//!
//! A document made of components ([`markdown::page`]) is shown by the same
//! views. Its actions are buttons that call [`MarkdownCallbacks::on_action`].
//!
//! # Selection and copying
//!
//! Text can be selected by dragging inside one text view, that is inside one
//! paragraph, heading, table cell, list item paragraph or code block, and
//! copied with the platform's copy shortcut; the select-all shortcut selects
//! the text view that has the selection. A selection cannot span several
//! blocks, because floem has no selection across views. Code blocks have a
//! copy button for their whole content. Copied text is the text as shown,
//! without Markdown syntax.

mod action;
mod action_state;
mod blocks;
mod callbacks;
mod chart;
mod chart_scale;
mod code;
mod column;
mod ctx;
mod diagram;
mod drawing;
mod formula;
mod front_matter;
mod inline;
mod key;
mod layout;
mod scroll;
mod styled;
mod table;
mod text;
mod theme;
mod tree;

#[cfg(test)]
mod tests;

use std::{cell::RefCell, rc::Rc};

use floem::{
    HasViewId, IntoView, ParentView,
    event::listener,
    reactive::{Memo, SignalGet},
    views::{Decorators, Empty, Scroll, Stack},
};
use markdown::Document;

use blocks::block_view;
use column::{BlockColumn, BlockItem};
use ctx::{Ctx, Env};

pub use action_state::ActionReply;
pub use callbacks::{
    ActionHandler, CodeHighlighter, CopyHandler, ImageLoader, ImageSource,
    LinkHandler, MarkdownCallbacks,
};
pub use inline::{
    InlineImage, InlineStyle, InlineText, LinkAction, LinkSpan, Segment, StyledRun,
    flatten, flatten_text,
};
pub(crate) use key::BlockKey;
pub use key::FootnoteNumbers;
pub(crate) use key::block_keys;
pub use layout::{BlockExtent, offset_of_line};
pub use scroll::{MarkdownScroll, ScrollPlace};
pub use text::keeps_focus;
pub use theme::{AlertColors, MarkdownTheme};

/// Renders a whole document in a vertical scroll view.
///
/// `document` and `theme` are reactive closures: the view follows the
/// signals they read. In-document links (`[x](#anchor)`) and footnote
/// references scroll the view themselves; every link click is also reported
/// through [`MarkdownCallbacks::on_link`].
///
/// Use [`markdown_view_with_scroll`] to scroll the view from outside or to
/// follow its scrolling.
pub fn markdown_view(
    document: impl Fn() -> Rc<Document> + 'static,
    theme: impl Fn() -> MarkdownTheme + 'static,
    callbacks: MarkdownCallbacks,
) -> impl IntoView {
    markdown_view_with_scroll(document, theme, callbacks, MarkdownScroll::new())
}

/// [`markdown_view`] controlled through the given scroll handle.
pub fn markdown_view_with_scroll(
    document: impl Fn() -> Rc<Document> + 'static,
    theme: impl Fn() -> MarkdownTheme + 'static,
    callbacks: MarkdownCallbacks,
    scroll: MarkdownScroll,
) -> impl IntoView {
    let ctx = Ctx::new(theme, callbacks, scroll.clone());
    let theme = ctx.theme;
    let column = document_column(&ctx, document).style(move |s| {
        let theme = theme.get();
        let theme = &theme.theme;
        let s = s.padding(theme.document_padding);
        match theme.max_content_width {
            Some(width) => s.max_width(width + 2.0 * theme.document_padding),
            None => s,
        }
    });
    let content = Stack::vertical()
        .children((column,))
        .style(|s| s.flex_col().width_full().min_width(0.0).items_center())
        .debug_name("MarkdownContent");
    let content = {
        let scroll = scroll.clone();
        content
            .on_event_cont(listener::LayoutChanged, move |_, _| scroll.keep_place())
    };
    scroll.attach(Some(content.view_id()), true);
    let target = scroll.target();
    Scroll::new(content)
        .scroll_to(move || target.get())
        .on_scroll(move |viewport| scroll.viewport_changed(viewport))
        .style(|s| s.size_full())
        .debug_name("MarkdownView")
}

/// Renders the blocks of a document one below the other, without a scroll
/// view and without padding: for hover popups, chat messages and other
/// places where the host lays the content out.
///
/// The view is as wide as its parent and as tall as its content. Links to
/// anchors of the document ask the scroll views around it to reveal the
/// heading.
pub(crate) fn markdown_blocks(
    document: impl Fn() -> Rc<Document> + 'static,
    theme: impl Fn() -> MarkdownTheme + 'static,
    callbacks: MarkdownCallbacks,
) -> impl IntoView {
    let scroll = MarkdownScroll::new();
    let ctx = Ctx::new(theme, callbacks, scroll.clone());
    let column = document_column(&ctx, document);
    scroll.attach(Some(column.view_id()), false);
    column
}

/// [`markdown_blocks`] for Markdown source: parses what `source` returns and
/// renders it, again whenever the source changes.
pub fn markdown_snippet(
    source: impl Fn() -> String + 'static,
    theme: impl Fn() -> MarkdownTheme + 'static,
    callbacks: MarkdownCallbacks,
) -> impl IntoView {
    let document = Memo::new(move |_| Rc::new(markdown::parse(&source())));
    markdown_blocks(move || document.get(), theme, callbacks)
}

/// What is derived from a document once per version.
struct Prepared {
    document: Rc<Document>,
    footnotes: Rc<FootnoteNumbers>,
    keys: Vec<BlockKey>,
}

impl Prepared {
    fn new(document: Rc<Document>) -> Self {
        let footnotes = Rc::new(FootnoteNumbers::collect(&document));
        let keys = block_keys(&document.blocks, &footnotes);
        Self {
            document,
            footnotes,
            keys,
        }
    }
}

/// The top-level blocks of the document as a keyed column of views.
fn document_column(
    ctx: &Ctx,
    document: impl Fn() -> Rc<Document> + 'static,
) -> BlockColumn {
    let theme = ctx.theme;
    let scroll = ctx.scroll.clone();
    // Derived once per document version.
    let prepared: RefCell<Option<Rc<Prepared>>> = RefCell::new(None);
    let items = {
        let scroll = scroll.clone();
        move || {
            let document = document();
            let current = prepared
                .borrow()
                .as_ref()
                .filter(|prepared| Rc::ptr_eq(&prepared.document, &document))
                .cloned();
            let current = match current {
                Some(current) => current,
                None => {
                    let started = std::time::Instant::now();
                    let current = Rc::new(Prepared::new(document));
                    scroll.set_document(
                        current.document.clone(),
                        current.keys.clone(),
                    );
                    tracing::trace!(
                        blocks = current.keys.len(),
                        elapsed = ?started.elapsed(),
                        "markdown document prepared"
                    );
                    *prepared.borrow_mut() = Some(current.clone());
                    current
                }
            };
            current
                .keys
                .iter()
                .enumerate()
                .map(|(index, key)| BlockItem {
                    key: *key,
                    document: current.document.clone(),
                    index,
                    footnotes: current.footnotes.clone(),
                })
                .collect::<Vec<_>>()
        }
    };
    let ctx = ctx.clone();
    let column = BlockColumn::new(
        items,
        move |item| {
            let Some(block) = item.document.blocks.get(item.index) else {
                tracing::error!(
                    index = item.index,
                    "markdown block is out of range"
                );
                return Empty::new().into_any();
            };
            block_view(&ctx, &Env::new(item.footnotes.clone()), block)
        },
        {
            let scroll = scroll.clone();
            Box::new(move |key, view| scroll.register(key, view))
        },
        Box::new(move |key, view| scroll.unregister(key, view)),
    );
    let first_heading = column.first_heading();
    column.style(move |s| {
        let theme = theme.get();
        let theme = &theme.theme;
        // A heading has extra space above it, which is not wanted at the
        // very top.
        let lift = first_heading
            .get()
            .map_or(0.0, |level| blocks::heading_margin(theme, level));
        s.flex_col()
            .width_full()
            .min_width(0.0)
            .gap(theme.block_spacing)
            .margin_top(-lift)
    })
}

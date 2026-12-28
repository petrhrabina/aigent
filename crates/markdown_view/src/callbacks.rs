//! What the host application supplies to the Markdown views.

use std::{ops::Range, path::PathBuf, rc::Rc, sync::Arc};

use floem::peniko::Color;
use markdown::{Action, Link, LinkTarget};
use mermaid::DiagramCache;

use crate::action_state::ActionReply;

/// Where the data of an image comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// The encoded image file in memory (PNG, JPEG, WebP, GIF or SVG).
    Bytes(Vec<u8>),
    /// A file on the local disk.
    Path(PathBuf),
}

/// Called when a link is clicked, with the classified destination and the
/// link itself.
pub type LinkHandler = Rc<dyn Fn(LinkTarget, &Link)>;

/// Returns the colours of a piece of code: byte ranges into the code with
/// the colour of each. Ranges that are not returned keep the default code
/// colour. `None` means the language is not supported.
pub type CodeHighlighter =
    Rc<dyn Fn(&str, &str) -> Option<Vec<(Range<usize>, Color)>>>;

/// Resolves the destination of an image to its data.
pub type ImageLoader = Rc<dyn Fn(&str) -> Option<ImageSource>>;

/// Tells whether the image of a destination waits for the user, and how to say that they want it.
pub type ImageOffer = Rc<dyn Fn(&str) -> Option<Rc<dyn Fn()>>>;

/// Does what an [`Action`] says and answers through the [`ActionReply`].
pub type ActionHandler = Rc<dyn Fn(&Action, ActionReply)>;

/// Receives text the user copied.
pub type CopyHandler = Rc<dyn Fn(String)>;

/// The hooks through which the host application takes part in rendering.
///
/// All of them are optional; without any the views are still complete, with
/// plain code, alt text in place of images and links that only work inside
/// the document.
///
/// The callbacks are called on the UI thread. `highlight_code` and
/// `load_image` are called inside reactive closures: a signal they read is
/// tracked, and the code block or image is rebuilt when it changes. That is
/// how an image that has to be fetched first appears later: return `None`,
/// start the fetch, and update a signal the callback reads when the data has
/// arrived.
#[derive(Clone, Default)]
pub struct MarkdownCallbacks {
    /// Called when a link is clicked. Links to anchors of the same document
    /// are also followed by the view itself.
    pub on_link: Option<LinkHandler>,
    /// Called instead of [`Self::on_link`] when the link is clicked with the platform's
    /// shortcut key held, which asks for a place of its own. The view does not follow a link
    /// to an anchor then. Without it such a click is as any other.
    pub on_link_apart: Option<LinkHandler>,
    /// Syntax highlighting of code blocks: `(language, code) -> colours`.
    /// The language is the tag of the fenced block (`rust`, `ts`, ...).
    pub highlight_code: Option<CodeHighlighter>,
    /// Loads the image for a destination exactly as written in the Markdown
    /// source. Resolving relative paths and fetching remote images is up to
    /// the host.
    pub load_image: Option<ImageLoader>,
    /// For an image [`Self::load_image`] has no data for: gives what a click on its place does,
    /// when it is the user who decides whether it is loaded. Tracked as `load_image` is.
    pub offer_image: Option<ImageOffer>,
    /// Receives copied text (a selection, or a code block through its copy
    /// button). Without it the text goes to the system clipboard.
    pub copy_text: Option<CopyHandler>,
    /// Called when the button of an action is clicked. The host asks the
    /// question of [`Action::confirm`]. Without it the buttons are disabled.
    pub on_action: Option<ActionHandler>,
    /// The cache of rendered diagrams. Without it a cache shared by all
    /// Markdown views of the process is used.
    pub diagram_cache: Option<Arc<DiagramCache>>,
}

impl MarkdownCallbacks {
    /// Callbacks that do nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the link click handler.
    pub fn on_link(mut self, on_link: impl Fn(LinkTarget, &Link) + 'static) -> Self {
        self.on_link = Some(Rc::new(on_link));
        self
    }

    /// Sets the handler of clicks on links with the shortcut key held.
    pub fn on_link_apart(
        mut self,
        on_link: impl Fn(LinkTarget, &Link) + 'static,
    ) -> Self {
        self.on_link_apart = Some(Rc::new(on_link));
        self
    }

    /// Sets the syntax highlighter of code blocks.
    pub fn highlight_code(
        mut self,
        highlight: impl Fn(&str, &str) -> Option<Vec<(Range<usize>, Color)>> + 'static,
    ) -> Self {
        self.highlight_code = Some(Rc::new(highlight));
        self
    }

    /// Sets the image loader.
    pub fn load_image(
        mut self,
        load: impl Fn(&str) -> Option<ImageSource> + 'static,
    ) -> Self {
        self.load_image = Some(Rc::new(load));
        self
    }

    /// Sets what offers an image that is not loaded by itself.
    pub fn offer_image(
        mut self,
        offer: impl Fn(&str) -> Option<Rc<dyn Fn()>> + 'static,
    ) -> Self {
        self.offer_image = Some(Rc::new(offer));
        self
    }

    /// Sets the receiver of copied text.
    pub fn copy_text(mut self, copy: impl Fn(String) + 'static) -> Self {
        self.copy_text = Some(Rc::new(copy));
        self
    }

    /// Sets the handler of actions.
    pub fn on_action(
        mut self,
        on_action: impl Fn(&Action, ActionReply) + 'static,
    ) -> Self {
        self.on_action = Some(Rc::new(on_action));
        self
    }

    /// Sets the diagram cache.
    pub fn diagram_cache(mut self, cache: Arc<DiagramCache>) -> Self {
        self.diagram_cache = Some(cache);
        self
    }

    /// Copies `text` through [`Self::copy_text`] or to the system clipboard.
    pub(crate) fn copy(&self, text: String) {
        match &self.copy_text {
            Some(copy) => copy(text),
            None => copy_to_clipboard(text),
        }
    }
}

impl std::fmt::Debug for MarkdownCallbacks {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MarkdownCallbacks")
            .field("on_link", &self.on_link.is_some())
            .field("on_link_apart", &self.on_link_apart.is_some())
            .field("highlight_code", &self.highlight_code.is_some())
            .field("load_image", &self.load_image.is_some())
            .field("offer_image", &self.offer_image.is_some())
            .field("copy_text", &self.copy_text.is_some())
            .field("on_action", &self.on_action.is_some())
            .field("diagram_cache", &self.diagram_cache)
            .finish()
    }
}

/// Puts `text` on the system clipboard, logging a failure.
pub(crate) fn copy_to_clipboard(text: String) {
    if let Err(error) = floem::Clipboard::set_contents(text) {
        tracing::warn!("copying to the clipboard failed: {error:?}");
    }
}

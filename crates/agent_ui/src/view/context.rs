//! What the host injects into the panel, and what the views share.

use std::{ops::Range, path::Path, rc::Rc};

use floem::{
    AnyView, Clipboard, IntoView,
    peniko::Color,
    reactive::{ReadSignal, RwSignal, SignalGet},
    views::{Decorators, Label},
};

use crate::{
    changes::FileEdit,
    input::InputHandle,
    panel::AgentPanelData,
    theme::{AgentTheme, ThemeFn},
    turns::Item,
};

/// Which message a Markdown renderer is asked to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// A message of the user.
    User,
    /// A message of the agent.
    Assistant,
    /// Reasoning of the agent.
    Thought,
    /// What a tool returned, or an example of an answer.
    Tool,
}

/// What a Markdown renderer gets.
#[derive(Clone)]
pub struct MarkdownArgs {
    /// The Markdown source. It grows while the message is streamed; the
    /// returned view has to follow it.
    pub text: ReadSignal<String>,
    /// Whose message it is.
    pub kind: MessageKind,
    /// The panel's theme.
    pub theme: ThemeFn,
}

/// Renders the text of a message. See [`plain_text_renderer`].
pub type MarkdownRenderer = Rc<dyn Fn(MarkdownArgs) -> AnyView>;

/// Called when a file location of a tool call is clicked: path and line.
pub type OpenPath = Rc<dyn Fn(&Path, Option<u32>)>;

/// Called to show what the agent has changed in a file, before and after.
pub type OpenDiff = Rc<dyn Fn(&FileEdit)>;

/// Tells the colours of code: parts of the text, by bytes, of the file at
/// the path. Called where signals are tracked.
pub type HighlightCode = Rc<dyn Fn(&Path, &str) -> Vec<(Range<usize>, Color)>>;

/// Called to put text on the clipboard.
pub type CopyText = Rc<dyn Fn(&str)>;

/// What the panel tells the user to do while there is no bridge, see
/// [`ThreadBackend::is_set_up`](crate::ThreadBackend::is_set_up).
#[derive(Clone)]
pub struct BridgeHelp {
    /// What to write into the settings file.
    pub settings: String,
    /// Opens that file.
    pub open_settings: Rc<dyn Fn()>,
}

/// What the host injects into the panel view.
#[derive(Clone)]
pub struct AgentPanelConfig {
    /// Colours and fonts.
    pub theme: ThemeFn,
    /// The message input; `None` builds [`default_input`].
    pub input: Option<InputHandle>,
    /// The input of a thread's new title; `None` builds a plain one.
    pub title_input: Option<InputHandle>,
    /// Renderer of message text.
    pub render_markdown: MarkdownRenderer,
    /// Opens a file at a line.
    pub open_path: OpenPath,
    /// Opens a diff view.
    pub open_diff: OpenDiff,
    /// The syntax highlighting of the changed lines.
    pub highlight: HighlightCode,
    /// Copies text to the clipboard.
    pub copy: CopyText,
    /// How the bridge is set up; `None` only says that it is not.
    pub bridge_help: Option<BridgeHelp>,
}

impl Default for AgentPanelConfig {
    /// The dark theme, the default input, plain text instead of Markdown,
    /// the system clipboard, and `open_*` callbacks that only log.
    fn default() -> Self {
        Self {
            theme: AgentTheme::dark().into_fn(),
            input: None,
            title_input: None,
            render_markdown: plain_text_renderer(),
            open_path: Rc::new(|path, line| {
                tracing::debug!(
                    "agent_ui: no open_path callback for {} line {line:?}",
                    path.display()
                );
            }),
            open_diff: Rc::new(|edit| {
                tracing::debug!(
                    "agent_ui: no open_diff callback for {}",
                    edit.path.display()
                );
            }),
            highlight: Rc::new(|_, _| Vec::new()),
            copy: Rc::new(|text| {
                if let Err(err) = Clipboard::set_contents(text.to_string()) {
                    tracing::warn!(
                        "agent_ui: could not copy to the clipboard: {err:?}"
                    );
                }
            }),
            bridge_help: None,
        }
    }
}

/// The default "Markdown" renderer: the source as plain, wrapped,
/// selectable text.
pub(crate) fn plain_text_renderer() -> MarkdownRenderer {
    Rc::new(|args: MarkdownArgs| {
        let MarkdownArgs { text, kind, theme } = args;
        Label::new(move || text.get())
            .style(move |s| {
                let theme = theme();
                let color = match kind {
                    MessageKind::User => theme.user_message_foreground,
                    MessageKind::Assistant => theme.message_foreground,
                    MessageKind::Thought => theme.dim_text,
                    MessageKind::Tool => theme.text,
                };
                s.color(color).text_wrap().min_width(0.0).max_width_full()
            })
            .into_any()
    })
}

/// Everything the entry views share.
#[derive(Clone)]
pub(crate) struct Cx {
    pub(crate) data: AgentPanelData,
    pub(crate) theme: ThemeFn,
    pub(crate) render_markdown: MarkdownRenderer,
    pub(crate) open_path: OpenPath,
    pub(crate) open_diff: OpenDiff,
    pub(crate) highlight: HighlightCode,
    pub(crate) copy: CopyText,
    /// Builds the view of a row. It is here because an entry can have rows of its own.
    pub(crate) item: fn(RwSignal<Item>, &Cx) -> AnyView,
    /// These are the entries of a subagent. What it asks is shown outside of them.
    pub(crate) is_nested: bool,
}

impl Cx {
    /// `text` as the host renders Markdown.
    pub(crate) fn markdown(
        &self,
        text: RwSignal<String>,
        kind: MessageKind,
    ) -> AnyView {
        (self.render_markdown)(MarkdownArgs {
            text: text.read_only(),
            kind,
            theme: self.theme.clone(),
        })
    }
}

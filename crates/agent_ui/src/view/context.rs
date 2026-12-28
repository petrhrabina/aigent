//! What the host injects into the panel, and what the views share.

use std::{path::Path, rc::Rc};

use floem::{
    AnyView, Clipboard, IntoView,
    reactive::{ReadSignal, RwSignal, SignalGet},
    views::{Decorators, Label},
};

use crate::{
    input::InputHandle,
    panel::AgentPanelData,
    theme::{AgentTheme, ThemeFn},
    transcript::Entry,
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

/// Called when a diff of a tool call is clicked: path, old text (`None`
/// for a new file) and new text.
pub type OpenDiff = Rc<dyn Fn(&Path, Option<&str>, &str)>;

/// Called to put text on the clipboard.
pub type CopyText = Rc<dyn Fn(&str)>;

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
    /// Copies text to the clipboard.
    pub copy: CopyText,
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
            open_diff: Rc::new(|path, _, _| {
                tracing::debug!(
                    "agent_ui: no open_diff callback for {}",
                    path.display()
                );
            }),
            copy: Rc::new(|text| {
                if let Err(err) = Clipboard::set_contents(text.to_string()) {
                    tracing::warn!(
                        "agent_ui: could not copy to the clipboard: {err:?}"
                    );
                }
            }),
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
    pub(crate) copy: CopyText,
    /// Builds the view of an entry. It is here because an entry can have entries of its own.
    pub(crate) entry: fn(Entry, &Cx) -> AnyView,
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

//! The message input of the panel, as an interface the host can fill with
//! its own editor widget, and a default built from floem's text editor.

use std::{cell::RefCell, rc::Rc};

use floem::{
    AnyView, IntoView,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    ui_events::keyboard::{Key, Modifiers, NamedKey},
    views::{
        Decorators, TextEditor,
        editor::{
            Editor,
            command::CommandExecuted,
            core::{cursor::CursorAffinity, editor::EditType, selection::Selection},
            keypress::{KeypressKey, KeypressMap},
            text::Document,
        },
    },
};

use crate::{model::AgentPanelData, theme::ThemeFn};

/// The message input as the panel sees it.
///
/// A host with its own editor widget builds one of these around it and
/// routes the keys itself: Enter to
/// [`AgentPanelData::on_enter`]`(shift)` and Escape to
/// [`AgentPanelData::on_escape`]; when they return `false` the key belongs
/// to the widget.
#[derive(Clone)]
pub struct InputHandle {
    /// Builds the input view. Called once, when the panel view is built.
    pub view: Rc<dyn Fn() -> AnyView>,
    /// The current text. Must be reactive: when called inside an effect or
    /// a style closure it has to subscribe to changes of the text (the Send
    /// button uses it to know whether the input is empty).
    pub text: Rc<dyn Fn() -> String>,
    /// Empties the input.
    pub clear: Rc<dyn Fn()>,
    /// Moves the keyboard focus into the input.
    pub focus: Rc<dyn Fn()>,
}

impl std::fmt::Debug for InputHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputHandle").finish_non_exhaustive()
    }
}

impl InputHandle {
    /// An input without a view whose text is `text`: for tests, and for
    /// hosts that show the input somewhere else.
    pub fn from_signal(text: RwSignal<String>) -> Self {
        Self {
            view: Rc::new(|| floem::views::Empty::new().into_any()),
            text: Rc::new(move || text.get()),
            clear: Rc::new(move || text.set(String::new())),
            focus: Rc::new(|| {}),
        }
    }
}

/// The document and the editor of the default input, once its view is built.
type EditorParts = Rc<RefCell<Option<(Rc<dyn Document>, Editor)>>>;

/// The default input: floem's multi-line text editor without a gutter.
/// Enter sends, Shift+Enter inserts a line break, Escape cancels the
/// running turn.
pub(crate) fn default_input(data: &AgentPanelData, theme: ThemeFn) -> InputHandle {
    let text = data.scope().create_rw_signal(String::new());
    let parts: EditorParts = Rc::new(RefCell::new(None));

    let view = {
        let data = data.clone();
        let parts = parts.clone();
        Rc::new(move || {
            let keymap = KeypressMap::default();
            let keys = data.clone();
            let editor = TextEditor::with_key_handler(
                "",
                move |editor: RwSignal<Editor>, keypress: &KeypressKey| {
                    let shift = keypress.modifiers == Modifiers::SHIFT;
                    match &keypress.key {
                        Key::Named(NamedKey::Enter)
                            if keypress.modifiers.is_empty() || shift =>
                        {
                            if keys.on_enter(shift) {
                                return CommandExecuted::Yes;
                            }
                            // Shift+Enter: what plain Enter does in an editor.
                            keymap.handle_keypress(
                                editor,
                                &KeypressKey {
                                    key: keypress.key.clone(),
                                    modifiers: Modifiers::empty(),
                                },
                            )
                        }
                        Key::Named(NamedKey::Escape) if keys.on_escape() => {
                            CommandExecuted::Yes
                        }
                        _ => keymap.handle_keypress(editor, keypress),
                    }
                },
            )
            .placeholder(
                "Message the agent (Enter to send, Shift+Enter for a new line)",
            );
            let doc = editor.doc();
            *parts.borrow_mut() = Some((doc.clone(), editor.editor().clone()));
            let theme = theme.clone();
            let style_theme = theme.clone();
            editor
                .on_update(move |_| text.set(doc.text().to_string()))
                .editor_style(move |s| {
                    let theme = theme();
                    s.hide_gutter(true)
                        .cursor_color(theme.accent)
                        .placeholder_color(theme.dim_text)
                })
                .style(move |s| {
                    let theme = style_theme();
                    s.width_full()
                        .height(84.0)
                        .color(theme.text)
                        .font_size(theme.font_size)
                })
                .into_any()
        })
    };

    let clear = {
        let parts = parts.clone();
        Rc::new(move || {
            let doc = parts.borrow().as_ref().map(|(doc, _)| doc.clone());
            if let Some(doc) = doc {
                let len = doc.text().len();
                if len > 0 {
                    doc.edit_single(
                        Selection::region(0, len, CursorAffinity::Backward),
                        "",
                        EditType::DeleteSelection,
                    );
                }
            }
            text.set(String::new());
        })
    };

    let focus = Rc::new(move || {
        let view = parts
            .borrow()
            .as_ref()
            .and_then(|(_, editor)| editor.editor_view_id.get_untracked());
        if let Some(view) = view {
            view.request_focus();
        }
    });

    InputHandle {
        view,
        text: Rc::new(move || text.get()),
        clear,
        focus,
    }
}

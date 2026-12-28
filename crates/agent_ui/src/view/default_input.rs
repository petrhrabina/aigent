//! The inputs a host that gives none gets, built from floem's.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use floem::{
    IntoView, View,
    event::{EventPropagation, listener},
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::{Key, Modifiers, NamedKey},
    views::{
        Decorators, TextEditor, TextInput,
        editor::{
            Editor,
            command::CommandExecuted,
            core::{cursor::CursorAffinity, editor::EditType, selection::Selection},
            keypress::{KeypressKey, KeypressMap},
            text::Document,
        },
    },
};

use crate::{input::InputHandle, panel::AgentPanelData, theme::ThemeFn};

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
                        Key::Named(NamedKey::ArrowUp) if keys.on_move(false) => {
                            CommandExecuted::Yes
                        }
                        Key::Named(NamedKey::ArrowDown) if keys.on_move(true) => {
                            CommandExecuted::Yes
                        }
                        Key::Named(NamedKey::Tab)
                            if keypress.modifiers.is_empty() && keys.on_tab() =>
                        {
                            CommandExecuted::Yes
                        }
                        Key::Named(NamedKey::Escape) if keys.on_escape() => {
                            CommandExecuted::Yes
                        }
                        Key::Character(typed) if keys.on_text(typed) => {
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

    let set = {
        let parts = parts.clone();
        Rc::new(move |new: &str| {
            let doc = parts.borrow().as_ref().map(|(doc, _)| doc.clone());
            if let Some(doc) = doc {
                let len = doc.text().len();
                doc.edit_single(
                    Selection::region(0, len, CursorAffinity::Backward),
                    new,
                    EditType::Other,
                );
            }
            text.set(new.to_string());
        })
    };

    let caret = {
        let parts = parts.clone();
        // The caret of a view that was not built yet is after the text that will be in it.
        Rc::new(move || {
            let editor = parts.borrow().as_ref().map(|(_, editor)| editor.clone());
            let len = text.with(String::len);
            editor.map_or(len, |editor| {
                editor.cursor.with(|cursor| cursor.offset()).min(len)
            })
        })
    };
    let replace = {
        let parts = parts.clone();
        Rc::new(move |range: Range<usize>, new: &str| {
            let editor = parts.borrow().as_ref().map(|(_, editor)| editor.clone());
            let Some(editor) = editor else {
                return text.update(|text| text.replace_range(range, new));
            };
            let end = range.start + new.len();
            editor.doc().edit_single(
                Selection::region(range.start, range.end, CursorAffinity::Backward),
                new,
                EditType::Other,
            );
            text.set(editor.doc().text().to_string());
            editor.cursor.update(|cursor| {
                cursor.set_insert(Selection::caret(end, CursorAffinity::Backward));
            });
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
        set,
        caret,
        replace,
        focus,
    }
}

/// The default input of a title: floem's text input. Enter takes the title, Escape does not.
pub(crate) fn default_title_input(
    data: &AgentPanelData,
    theme: ThemeFn,
) -> InputHandle {
    let text = data.scope().create_rw_signal(String::new());
    let view_id = Rc::new(Cell::new(None));
    let shown = view_id.clone();
    let keys = data.clone();
    InputHandle {
        view: Rc::new(move || {
            let keys = keys.clone();
            let theme = theme.clone();
            let input = TextInput::new(text)
                .on_event(listener::KeyDown, move |_, event| {
                    let used = match &event.event.key {
                        Key::Named(NamedKey::Enter) => keys.on_enter(false),
                        Key::Named(NamedKey::Escape) => keys.on_escape(),
                        _ => false,
                    };
                    if used {
                        EventPropagation::Stop
                    } else {
                        EventPropagation::Continue
                    }
                })
                .style(move |s| {
                    let theme = theme();
                    s.width_full().color(theme.text).font_size(theme.font_size)
                });
            shown.set(Some(input.id()));
            input.id().request_focus();
            input.into_any()
        }),
        text: Rc::new(move || text.get()),
        set: Rc::new(move |new| text.set(new.to_string())),
        caret: Rc::new(move || text.with(String::len)),
        replace: Rc::new(move |range, new| {
            text.update(|text| text.replace_range(range, new))
        }),
        focus: Rc::new(move || {
            if let Some(view) = view_id.get() {
                floem::ViewId::request_focus(&view);
            }
        }),
    }
}

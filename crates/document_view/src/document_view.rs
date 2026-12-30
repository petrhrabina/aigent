//! The editor of the file of the selected tab, and above it what is wrong between the text and the
//! disk, with what the user can do about it.

use document::{Document, DocumentState, LineEnding, Trouble};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, RopeExt, Sizable,
    button::Button,
    h_flex,
    input::{
        Editor, EditorState, InputEditsEvent, Position, TabSize, ToggleComments,
    },
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Styled, Subscription, TestSupportExt,
    Window, div, relative,
};
use language::Language;
use loadable::Loadable;
use settings::EditorSettings;
use ui::{failed, loading};
use window::{EditorTab, Reveal, TabKind, WindowState};

pub struct DocumentView {
    state: Entity<WindowState>,
    /// The tab the user has selected, and what had the focus then. The editor takes it over, unless
    /// the user has gone elsewhere before the file was loaded: what they write there is not for it.
    tab: Option<EditorTab>,
    focus: Option<FocusHandle>,
    /// Has the focus while a file is loaded that takes the place of one with the focus.
    waiting: FocusHandle,
    /// The document that is shown and its editor. `None` until the file is loaded.
    shown: Option<Shown>,
}

struct Shown {
    document: Entity<Document>,
    editor: Entity<EditorState>,
    /// What it was set by.
    settings: EditorSettings,
    /// The cursor, so that the status bar shows it as it is, and the edits.
    _watches: [Subscription; 2],
}

/// What the status bar shows about the open file. The line and the column are from one.
#[derive(Clone, Debug, PartialEq)]
pub struct FileStatus {
    pub line: usize,
    pub column: usize,
    /// What the key Tab writes.
    pub indent: String,
    pub ending: LineEnding,
    pub language: &'static Language,
    pub is_read_only: bool,
}

impl DocumentView {
    pub fn new(
        state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        Self {
            state,
            tab: None,
            focus: None,
            waiting: cx.focus_handle(),
            shown: None,
        }
    }

    /// Shows the document of the selected tab.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let tab = state.active_tab().filter(|it| it.kind == TabKind::File);
        let tab = tab.cloned();
        let document = state.active_file(cx).and_then(|it| it.document.ready());
        let document = document.cloned();
        if tab != self.tab {
            self.tab = tab;
            self.focus = window.focused(cx);
        }
        let Some(document) = document else {
            // An editor that is not drawn would keep the keys for itself.
            let shown = self.shown.take();
            let had_focus = shown.is_some_and(|it| it.is_focused(window, cx));
            match &self.tab {
                Some(_) if had_focus => {
                    self.waiting.focus(window, cx);
                    self.focus = Some(self.waiting.clone());
                }
                None if had_focus || self.waiting.is_focused(window) => {
                    window.blur(cx);
                }
                _ => {}
            }
            return;
        };
        self.show(&document, window, cx);
        self.reveal(window, cx);
    }

    fn show(
        &mut self,
        document: &Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.state.read(cx).settings(cx).editor.clone();
        if let Some(shown) = &mut self.shown
            && shown.document == *document
        {
            if shown.settings != settings {
                shown.settings = settings;
                shown.editor.update(cx, |editor, cx| {
                    set(editor, &shown.settings, window, cx);
                });
            }
            return;
        }
        let editor = document.update(cx, |document, cx| {
            document.editor(window, cx, |editor| {
                editor.folding(true).soft_wrap(settings.wrap)
            })
        });
        // It can have been made under other settings.
        editor.update(cx, |editor, cx| set(editor, &settings, window, cx));
        let had_focus = self
            .shown
            .as_ref()
            .is_some_and(|it| it.is_focused(window, cx));
        if had_focus || window.focused(cx) == self.focus {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        self.shown = Some(Shown {
            document: document.clone(),
            _watches: [
                cx.observe(&editor, |_, _, cx| cx.notify()),
                cx.subscribe_in(&editor, window, Self::edited),
            ],
            editor,
            settings,
        });
    }

    /// The kit goes through the whole text at each letter while its matches are shown. In a large
    /// file who writes would wait for it, so the first letter ends the search. The next one begins
    /// with the same words. A replacement is made in the panel, which has the focus then.
    fn edited(
        &mut self,
        editor: &Entity<EditorState>,
        _: &InputEditsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.shown.as_ref().filter(|it| it.editor == *editor)
        else {
            return;
        };
        let is_large = shown.document.read(cx).state().too_large.is_some();
        if is_large
            && shown.is_focused(window, cx)
            && editor.read(cx).search_session().is_active()
        {
            editor.update(cx, EditorState::close_search);
        }
    }

    /// Puts the caret to the next line that the last commit has not so, or to the one before it.
    pub fn go_to_change(
        &mut self,
        is_next: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Shown {
            document, editor, ..
        }) = &self.shown
        else {
            return;
        };
        let line = editor.read(cx).cursor_position().line as usize;
        let near = document.read(cx).change_near(line, is_next, cx);
        if let Some(line) = near {
            let position = Position::new(to_u32(line), 0);
            editor.update(cx, |editor, cx| {
                editor.unfold_at(position, cx);
                editor.set_cursor_position(position, window, cx);
            });
        }
    }

    /// Gives the keys to the editor, if there is one.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Shown { editor, .. }) = &self.shown {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
    }

    /// Whether the keys go to the editor now. The search panel in it does not count.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        let shown = self.shown.as_ref();
        shown.is_some_and(|it| it.is_focused(window, cx))
    }

    /// Folds the innermost block around the caret that is not folded. The caret goes to its first
    /// line, the others are hidden.
    pub fn fold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_editor(cx, |editor, cx| {
            let line = editor.cursor_position().line as usize;
            let around = editor.fold_candidates().iter().rev();
            let mut around = around
                .filter(|it| it.start_line <= line && line <= it.end_line)
                .map(|it| it.start_line);
            let is_open = |line: &usize| !editor.display_map().is_folded_at(*line);
            let Some(start) = around.find(is_open) else {
                return;
            };
            if start != line {
                let end = editor.text().slice_line(start).chars().count();
                let position = Position::new(to_u32(start), to_u32(end));
                editor.set_cursor_position(position, window, cx);
            }
            editor.set_folded(start, true, cx);
        });
    }

    /// Unfolds the block that is folded on the line of the caret.
    pub fn unfold(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.with_editor(cx, |editor, cx| {
            let line = editor.cursor_position().line as usize;
            editor.set_folded(line, false, cx);
        });
    }

    pub fn fold_all(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.with_editor(cx, EditorState::fold_all);
    }

    pub fn unfold_all(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.with_editor(cx, EditorState::unfold_all);
    }

    fn with_editor(
        &self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut EditorState, &mut Context<EditorState>),
    ) {
        if let Some(Shown { editor, .. }) = &self.shown {
            editor.update(cx, act);
        }
    }

    /// Jumps to the line that a search result or the list of errors asked for.
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.state.update(cx, |state, _| state.take_reveal());
        if let (
            Some(place),
            Some(Shown {
                document, editor, ..
            }),
        ) = (place, &self.shown)
        {
            let from_zero = |number: usize| to_u32(number.saturating_sub(1));
            let position = match place {
                Reveal::Place(line, column) => {
                    Position::new(from_zero(line), from_zero(column))
                }
                Reveal::Server(at) => {
                    let offset = document.read(cx).offset_of(at);
                    editor.read(cx).text().offset_to_position(offset)
                }
            };
            let length =
                self.state.update(cx, |state, _| state.take_reveal_length());
            editor.update(cx, |editor, cx| {
                editor.unfold_at(position, cx);
                editor.set_cursor_position(position, window, cx);
                if length > 0 {
                    let end = position.character.saturating_add(to_u32(length));
                    let end = Position::new(position.line, end);
                    let text = editor.text();
                    let range = text.position_to_offset(&position)
                        ..text.position_to_offset(&end);
                    editor.set_selected_range(range, cx);
                }
            });
        }
    }

    pub fn status(&self, cx: &App) -> Option<FileStatus> {
        let shown = self.shown.as_ref()?;
        let (editor, document) = (shown.editor.read(cx), shown.document.read(cx));
        let position = editor.cursor_position();
        let tab = editor.indent_tab_size();
        Some(FileStatus {
            line: position.line as usize + 1,
            column: position.character as usize + 1,
            indent: if tab.hard_tabs {
                "Tabs".to_string()
            } else {
                format!("Spaces: {}", tab.tab_size)
            },
            ending: document.line_ending(),
            language: document.language(),
            is_read_only: document.state().is_read_only,
        })
    }
}

impl DocumentView {
    /// What is drawn in place of the editor, with the focus that waits for it.
    fn waiting(&self, content: AnyElement) -> AnyElement {
        let content = div().size_full().track_focus(&self.waiting).child(content);
        content.into_any_element()
    }
}

impl Shown {
    fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.editor.focus_handle(cx).is_focused(window)
    }
}

/// Gives the editor what the user has set. The font and the height of the lines are of the element.
fn set(
    editor: &mut EditorState,
    settings: &EditorSettings,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    editor.set_line_number(settings.line_numbers, window, cx);
    // One that was not drawn yet has it from its beginning, and does not know its width.
    if editor.line_height().is_some() {
        editor.set_soft_wrap(settings.wrap, window, cx);
    }
    editor.set_show_whitespaces(settings.show_whitespace, window, cx);
    editor.set_indent_guides(settings.indent_guides, window, cx);
    editor.set_auto_close(settings.close_brackets, window, cx);
    // Without a number the kit lets the end of the text be in the middle.
    let rows = (!settings.scroll_beyond_last_line).then_some(0);
    editor.set_scroll_beyond_last_line(rows, window, cx);
    let hard_tabs = editor.indent_tab_size().hard_tabs;
    if hard_tabs {
        let tab_size = settings.tab_width;
        editor.set_tab_size(
            TabSize {
                tab_size,
                hard_tabs,
            },
            cx,
        );
    }
}

/// What is above the text: what is wrong, and the buttons for what can be done.
struct Bar {
    icon: IconName,
    text: String,
    actions: Vec<Act>,
}

/// The id of a button, its label, what it does, and the action of the state.
type Act = (
    &'static str,
    &'static str,
    &'static str,
    fn(&mut WindowState, &mut Context<WindowState>),
);

const OVERWRITE: Act = (
    "overwrite-file",
    "Overwrite",
    "Write this text to the disk over the other one",
    WindowState::overwrite_file,
);
const LOAD: Act = (
    "load-file",
    "Load from Disk",
    "Put the text of the disk in place of this one, an undo takes it back",
    WindowState::load_file_from_disk,
);
const KEEP: Act = (
    "keep-file",
    "Keep Mine",
    "Go on with this text, the next save writes it over the other one",
    WindowState::keep_file,
);
const SAVE_AGAIN: Act = (
    "save-file-again",
    "Save Again",
    "Write this text to the disk",
    WindowState::save_file,
);
const LOOK_AGAIN: Act = (
    "check-file",
    "Check Again",
    "Look whether the file can be written now",
    WindowState::check_file,
);

impl Bar {
    fn of(state: &DocumentState) -> Option<Self> {
        let (text, actions) = match &state.trouble {
            Some(Trouble::Changed) => (
                "Another program has changed the file, and this text is not saved."
                    .to_string(),
                vec![OVERWRITE, LOAD, KEEP],
            ),
            Some(Trouble::Unreadable(reason)) => (
                format!("Another program has changed the file, and {reason}."),
                vec![OVERWRITE, KEEP],
            ),
            Some(Trouble::Gone) => (
                "The file was deleted from the disk.".to_string(),
                vec![SAVE_AGAIN],
            ),
            Some(Trouble::Broken(message)) => (
                format!("The disk has only a part of this text: {message}"),
                vec![SAVE_AGAIN, LOAD],
            ),
            None if let Some(it) = &state.too_large => {
                let size = it.megabytes;
                let text = if it.is_read_only {
                    format!(
                        "The file has {size} MB. So large a one is read-only and without colours."
                    )
                } else {
                    format!(
                        "The file has {size} MB. So large a one is without colours."
                    )
                };
                return Some(Self {
                    icon: IconName::Info,
                    text,
                    actions: Vec::new(),
                });
            }
            None if state.is_read_only => {
                let text = "The file is read-only.".to_string();
                return Some(Self {
                    icon: IconName::Info,
                    text,
                    actions: vec![LOOK_AGAIN],
                });
            }
            None => return None,
        };
        Some(Self {
            icon: IconName::TriangleAlert,
            text,
            actions,
        })
    }

    fn render(
        self,
        state: &Entity<WindowState>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let buttons = self.actions.into_iter().map(|(id, label, does, act)| {
            let state = state.clone();
            Button::new(id)
                .xsmall()
                .label(label)
                .tooltip(does)
                .on_click(move |_, _, cx| state.update(cx, act))
        });
        h_flex()
            .id("file-trouble")
            .test_support()
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .py_1()
            .text_sm()
            .bg(theme.muted)
            .border_b_1()
            .border_color(theme.border)
            .child(Icon::new(self.icon).small())
            .child(div().flex_1().min_w_0().child(self.text))
            .children(buttons)
    }
}

/// The files of the mock have thousands of lines, not billions. A greater number is an error in the
/// data.
fn to_u32(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

impl Render for DocumentView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        ui::built("document");
        let file = self.state.read(cx).active_file(cx);
        if let Some(Loadable::Failed(error)) = file.map(|it| &it.document) {
            let state = self.state.clone();
            let failed = failed("retry-file", error, move |_, _, cx| {
                state.update(cx, WindowState::retry_tab);
            });
            return self.waiting(failed);
        }
        let (
            Some(Shown {
                document, editor, ..
            }),
            Some(file),
        ) = (&self.shown, file)
        else {
            return self.waiting(loading(cx));
        };
        let commented = document.clone();
        let editor = Editor::new(editor)
            .bordered(false)
            .readonly(file.state.is_read_only)
            .p_0()
            .h(relative(1.))
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(cx.theme().mono_font_size)
            .line_height(relative(self.state.read(cx).settings(cx).line_height()));
        let bar = Bar::of(&file.state).map(|bar| bar.render(&self.state, cx));
        v_flex()
            .size_full()
            // The kit leaves it to us in a language that it does not know the comments of.
            .on_action(move |_: &ToggleComments, window, cx| {
                commented.update(cx, |it, cx| it.toggle_comments(window, cx));
            })
            .children(bar)
            .child(div().w_full().flex_1().min_h_0().child(editor))
            .into_any_element()
    }
}

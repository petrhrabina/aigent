//! The editor of the file of the selected tab, and above it what is wrong between the text and the
//! disk, with what the user can do about it.

use std::path::Path;

use app_state::{AppState, EditorTab, Loadable, Slot, TabKind};
use document::{Document, DocumentState, Trouble};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::Button,
    h_flex,
    highlighter::Language,
    input::{Editor, EditorState, Position},
    v_flex,
};
use gpui_kit::*;
use ui::{failed, loading};

pub struct FileView {
    state: Entity<AppState>,
    /// The tab the user has selected, and what had the focus then. The editor takes it over, unless
    /// the user has gone elsewhere before the file was loaded: what they write there is not for it.
    tab: Option<EditorTab>,
    focus: Option<FocusHandle>,
    /// The document that is shown and its editor. `None` until the file is loaded.
    shown: Option<Shown>,
}

struct Shown {
    document: EntityId,
    editor: Entity<EditorState>,
    /// Watches the cursor, so that the status bar shows it as it is.
    _cursor_watch: Subscription,
}

/// What the status bar shows about the open file. The line and the column are from one.
#[derive(Clone, Debug, PartialEq)]
pub struct FileStatus {
    pub line: usize,
    pub column: usize,
    pub language: SharedString,
}

impl FileView {
    pub fn new(
        state: Entity<AppState>,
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
            shown: None,
        }
    }

    /// Shows the document of the selected tab.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let tab = state.active_tab().filter(|it| it.kind == TabKind::File);
        let tab = tab.cloned();
        let document = state.active_file().and_then(|it| it.document.ready());
        let document = document.cloned();
        if tab != self.tab {
            self.tab = tab;
            self.focus = window.focused(cx);
        }
        let Some(document) = document else {
            // An editor that is not drawn would keep the keys for itself.
            if self.shown.take().is_some_and(|it| it.has_focus(window, cx)) {
                window.blur(cx);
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
        let id = document.entity_id();
        if self.shown.as_ref().is_some_and(|it| it.document == id) {
            return;
        }
        let editor = document.update(cx, |document, cx| {
            let language = language_of(document.path());
            document.editor(window, cx, |editor| {
                editor
                    .language(language)
                    .line_number(true)
                    .folding(true)
                    .soft_wrap(false)
            })
        });
        let had_focus = self
            .shown
            .as_ref()
            .is_some_and(|it| it.has_focus(window, cx));
        if had_focus || window.focused(cx) == self.focus {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        self.shown = Some(Shown {
            document: id,
            _cursor_watch: cx.observe(&editor, |_, _, cx| cx.notify()),
            editor,
        });
    }

    /// Gives the keys to the editor, if there is one.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Shown { editor, .. }) = &self.shown {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
    }

    /// Jumps to the line that a search result or the list of errors asked for.
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.state.update(cx, |state, _| state.take_reveal());
        if let (Some(line), Some(Shown { editor, .. })) = (line, &self.shown) {
            let position = Position::new(to_u32(line.saturating_sub(1)), 0);
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(position, window, cx);
            });
        }
    }

    pub fn status(&self, cx: &App) -> Option<FileStatus> {
        let editor = self.shown.as_ref()?.editor.read(cx);
        let position = editor.cursor_position();
        Some(FileStatus {
            line: position.line as usize + 1,
            column: position.character as usize + 1,
            language: editor.language_name(),
        })
    }
}

impl Shown {
    fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.editor.focus_handle(cx).is_focused(window)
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
    fn(&mut AppState, &mut Context<AppState>),
);

const OVERWRITE: Act = (
    "overwrite-file",
    "Overwrite",
    "Write this text to the disk over the other one",
    AppState::overwrite_file,
);
const LOAD: Act = (
    "load-file",
    "Load from Disk",
    "Put the text of the disk in place of this one, an undo takes it back",
    AppState::load_file_from_disk,
);
const KEEP: Act = (
    "keep-file",
    "Keep Mine",
    "Go on with this text, the next save writes it over the other one",
    AppState::keep_file,
);
const SAVE_AGAIN: Act = (
    "save-file-again",
    "Save Again",
    "Write this text to the disk",
    AppState::save_file,
);
const LOOK_AGAIN: Act = (
    "check-file",
    "Check Again",
    "Look whether the file can be written now",
    AppState::check_file,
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

    fn render(self, state: &Entity<AppState>, cx: &App) -> impl IntoElement + use<> {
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

impl Render for FileView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let file = self.state.read(cx).active_file();
        if let Some(Loadable::Failed(error)) = file.map(|it| &it.document) {
            let state = self.state.clone();
            return failed("retry-file", error, move |_, _, cx| {
                state.update(cx, |state, cx| state.retry(Slot::File, cx));
            });
        }
        let (Some(Shown { editor, .. }), Some(file)) = (&self.shown, file) else {
            return loading(cx);
        };
        let editor = Editor::new(editor)
            .bordered(false)
            .readonly(file.state.is_read_only)
            .p_0()
            .h(relative(1.))
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(cx.theme().mono_font_size);
        let bar = Bar::of(&file.state).map(|bar| bar.render(&self.state, cx));
        v_flex()
            .size_full()
            .children(bar)
            .child(div().w_full().flex_1().min_h_0().child(editor))
            .into_any_element()
    }
}

/// The language for the highlighting by the extension, or by the name of a file without one. An
/// unknown file is shown as plain text.
pub(crate) fn language_of(path: &str) -> &'static str {
    let path = Path::new(path);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let extension = path.extension().unwrap_or_default().to_string_lossy();

    let key = match extension.to_lowercase().as_str() {
        "" => name.to_lowercase(),
        "mjs" | "cjs" => "javascript".to_string(),
        "mts" | "cts" => "typescript".to_string(),
        "jsx" => "tsx".to_string(),
        "zsh" => "bash".to_string(),
        "neon" => "yaml".to_string(),
        "lock" if name == "Cargo.lock" => "toml".to_string(),
        extension => extension.to_string(),
    };
    Language::from_str(&key).name()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the star would bring the macro `test` of GPUI in place of the usual one.
    use super::{Language, language_of};

    #[test]
    fn language_follows_the_extension_or_the_name() {
        for (path, language) in [
            ("src/main.rs", Language::Rust),
            ("web/App.TSX", Language::Tsx),
            ("web/old.jsx", Language::Tsx),
            ("eslint.config.mjs", Language::JavaScript),
            ("src/Order.php", Language::Php),
            ("Taskfile.yml", Language::Yaml),
            ("docs/intro.mdx", Language::Markdown),
            ("Cargo.lock", Language::Toml),
            ("Makefile", Language::Make),
            ("LICENSE", Language::Plain),
            ("data.unknown", Language::Plain),
        ] {
            assert_eq!(language_of(path), language.name(), "{path}");
        }
    }
}

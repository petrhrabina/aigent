//! The editor of the file of the selected tab: highlighting, folding, errors of the language
//! server. It is for reading only until phase 2 of `docs/plan.md`.

use std::path::Path;

use app_state::{AppState, EditorTab, Loadable, Slot, TabKind};
use domain::{Diagnostic as CodeProblem, Severity};
use gpui_kit::component::{
    ActiveTheme,
    highlighter::{Diagnostic, DiagnosticSeverity, Language},
    input::{Editor, EditorState, Position},
};
use gpui_kit::*;
use ui::{failed, loading};

pub struct FileView {
    state: Entity<AppState>,
    /// The editor of the open file. `None` until the file is loaded.
    editor: Option<Entity<EditorState>>,
    /// The tab the editor belongs to.
    shown: Option<EditorTab>,
    /// Watches the cursor, so that the status bar shows it as it is.
    cursor_watch: Option<Subscription>,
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
        cx.observe_in(&state, window, |this, state, window, cx| {
            let data = state.read(cx);
            let tab = data.active_tab().filter(|tab| tab.kind == TabKind::File);
            match (tab, &data.file) {
                (Some(tab), Loadable::Ready(text)) => {
                    if this.editor.is_none() || this.shown.as_ref() != Some(tab) {
                        let problems = match data.cwd() == Some(tab.cwd.clone()) {
                            true => data.code_problems.items().to_vec(),
                            false => Vec::new(),
                        };
                        let (tab, text) = (tab.clone(), text.clone());
                        this.open(tab, text, &problems, window, cx);
                    }
                    this.reveal(window, cx);
                }
                // Before another file is opened the state is always `Loading`.
                _ => {
                    this.editor = None;
                    this.shown = None;
                    this.cursor_watch = None;
                }
            }
            cx.notify();
        })
        .detach();
        Self {
            state,
            editor: None,
            shown: None,
            cursor_watch: None,
        }
    }

    /// A new editor for each load, so that the cursor and the scroll of the previous file do not
    /// stay.
    fn open(
        &mut self,
        tab: EditorTab,
        text: String,
        problems: &[CodeProblem],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let language = language_of(&tab.path);
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .folding(true)
                .soft_wrap(false)
                .default_value(text);
            if let Some(shown) = editor.diagnostics_mut() {
                let of_file = problems.iter().filter(|it| it.path == tab.path);
                shown.extend(of_file.map(squiggle));
            }
            editor
        });
        self.cursor_watch = Some(cx.observe(&editor, |_, _, cx| cx.notify()));
        self.editor = Some(editor);
        self.shown = Some(tab);
    }

    /// Jumps to the line that a search result or the list of errors asked for.
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.state.update(cx, |state, _| state.take_reveal());
        if let (Some(line), Some(editor)) = (line, &self.editor) {
            let position = Position::new(to_u32(line.saturating_sub(1)), 0);
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(position, window, cx);
            });
        }
    }

    pub fn status(&self, cx: &App) -> Option<FileStatus> {
        let editor = self.editor.as_ref()?.read(cx);
        let position = editor.cursor_position();
        Some(FileStatus {
            line: position.line as usize + 1,
            column: position.character as usize + 1,
            language: editor.language_name(),
        })
    }
}

/// The files of the mock have thousands of lines, not billions. A greater number is an error in the
/// data.
fn to_u32(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// An error of a language server as an underline in the editor.
fn squiggle(problem: &CodeProblem) -> Diagnostic {
    let line = to_u32(problem.line.saturating_sub(1));
    let start = to_u32(problem.column.saturating_sub(1));
    Diagnostic {
        range: Position::new(line, start)
            ..Position::new(line, start + to_u32(problem.length)),
        severity: match problem.severity {
            Severity::Error => DiagnosticSeverity::Error,
            Severity::Warning => DiagnosticSeverity::Warning,
        },
        source: Some(problem.source.clone().into()),
        message: problem.message.clone().into(),
        ..Diagnostic::default()
    }
}

impl Render for FileView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if let Loadable::Failed(error) = &self.state.read(cx).file {
            let state = self.state.clone();
            return failed("retry-file", error, move |_, _, cx| {
                state.update(cx, |state, cx| state.retry(Slot::File, cx));
            });
        }
        let Some(editor) = &self.editor else {
            return loading(cx);
        };
        Editor::new(editor)
            .bordered(false)
            .readonly(true)
            .p_0()
            .h(relative(1.))
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(cx.theme().mono_font_size)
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

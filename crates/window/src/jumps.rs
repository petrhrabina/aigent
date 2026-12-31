//! Jumps to a place of a file, after which the arrow back returns to where the user was.

use std::path::{Path, PathBuf};

use document::FileId;
use gpui_kit::Context;
use lsp::Utf16Position;

use crate::WindowState;
use crate::data::{EditorTab, FilePlace, Location, Reveal, TabKind};

impl WindowState {
    /// Shows a place that a file of the tab `from` leads to. The arrow back returns.
    pub(crate) fn show_place(
        &mut self,
        from: &FileId,
        path: &str,
        at: Utf16Position,
        cx: &mut Context<Self>,
    ) {
        self.note("go to definition", path);
        let tab = EditorTab {
            cwd: from.cwd.clone(),
            path: path.to_string(),
            kind: TabKind::File,
        };
        self.jump(tab, Reveal::Server(at), cx);
    }

    /// Shows a file by its whole path, such as one that a program has written. The arrow back returns.
    pub(crate) fn open_path(
        &mut self,
        path: &Path,
        line: Option<usize>,
        column: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_of_path(path, cx) else {
            self.nothing_selected(cx);
            return;
        };
        self.note("open path", format!("{}:{}", tab.path, line.unwrap_or(1)));
        let reveal = line.map(|line| Reveal::Place(line, column.unwrap_or(1)));
        let here = self.place_now(cx);
        self.keep_place(here);
        self.show_file(tab, reveal, cx);
    }

    /// The file belongs to the worktree or the main folder that it is in, a worktree can be inside the main
    /// folder. One from elsewhere is of the folder the tools work over, as a definition out of it is.
    fn tab_of_path(&self, path: &Path, cx: &Context<Self>) -> Option<EditorTab> {
        let main = self.data.workspace.as_ref().map(|it| it.cwd.clone());
        let worktrees = self.worktrees(cx).items().iter();
        let folders = main.into_iter().chain(worktrees.map(|it| it.cwd.clone()));
        let inside = folders.filter(|it| path.starts_with(it));
        let folder = inside.max_by_key(|it| it.components().count());
        let cwd = folder.or_else(|| self.data.cwd())?;
        let path: PathBuf = path.strip_prefix(&cwd).unwrap_or(path).into();
        Some(EditorTab {
            cwd,
            path: path.to_string_lossy().into_owned(),
            kind: TabKind::File,
        })
    }

    /// Shows a place of a file and keeps the one of now, so that the arrow back returns to it.
    pub(crate) fn jump(
        &mut self,
        tab: EditorTab,
        to: Reveal,
        cx: &mut Context<Self>,
    ) {
        let here = self.place_now(cx);
        self.keep_place(here);
        self.show_file(tab, Some(to), cx);
    }

    /// Where the user is, with the caret in the open file.
    pub(crate) fn place_now(&self, cx: &Context<Self>) -> Location {
        let file = self.active_document(cx).map(|(tab, document)| {
            let (line, column) = document.read(cx).caret(cx).unwrap_or((1, 1));
            FilePlace { tab, line, column }
        });
        Location {
            file,
            ..self.data.location.clone()
        }
    }
}

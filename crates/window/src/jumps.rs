//! Jumps to a place of a file, after which the arrow back returns to where the user was.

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

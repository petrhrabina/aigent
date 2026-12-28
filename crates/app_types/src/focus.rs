use std::path::PathBuf;

use crate::{editor_tab::EditorTabChild, panel::kind::PanelKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Focus {
    Workbench,
    Palette,
    CodeAction,
    Rename,
    AboutPopup,
    /// The message in the agent's column.
    Agent,
    Panel(PanelKind),
}

#[derive(Clone)]
pub enum DragContent {
    Panel(PanelKind),
    EditorTab(EditorTabChild),
    /// A file or a folder of the file explorer.
    Path(PathBuf),
}

impl DragContent {
    pub fn is_panel(&self) -> bool {
        matches!(self, DragContent::Panel(_))
    }
}

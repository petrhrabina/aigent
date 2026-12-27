//! What is stored of a window tab between sessions: its splits, its editor tabs and their
//! editors. The code that makes the live data from them is where that data is defined.

use std::{collections::HashMap, path::PathBuf};

use rpc::{disk::DiskStamp, plugin::VoltID};
use serde::{Deserialize, Serialize};

use crate::{
    debug::LapceBreakpoint, doc::DocContent,
    markdown_preview::MarkdownPreviewSource, panel::PanelInfo,
    split::SplitDirection,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct SplitInfo {
    pub children: Vec<SplitContentInfo>,
    pub direction: SplitDirection,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum SplitContentInfo {
    EditorTab(EditorTabInfo),
    Split(SplitInfo),
}

#[derive(Clone, Serialize, Deserialize)]
pub enum EditorTabChildInfo {
    Editor(EditorInfo),
    DiffEditor(DiffEditorInfo),
    Settings,
    ThemeColorSettings,
    Keymap,
    Volt(VoltID),
    /// The preview of a Markdown document. Sessions stored before it existed have none.
    MarkdownPreview(MarkdownPreviewSource),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EditorTabInfo {
    pub active: usize,
    pub is_focus: bool,
    pub children: Vec<EditorTabChildInfo>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EditorInfo {
    pub content: DocContent,
    pub unsaved: Option<String>,
    /// Whether the file had been on disk when the session was stored.
    #[serde(default)]
    pub was_on_disk: bool,
    /// What was on disk when the unsaved text was read from it or last saved.
    #[serde(default)]
    pub text_from: Option<DiskStamp>,
    pub offset: usize,
    pub scroll_offset: (f64, f64),
    pub confirmed: Option<bool>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DiffEditorInfo {
    pub left_content: DocContent,
    pub right_content: DocContent,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub split: SplitInfo,
    pub panel: PanelInfo,
    pub breakpoints: HashMap<PathBuf, Vec<LapceBreakpoint>>,
}

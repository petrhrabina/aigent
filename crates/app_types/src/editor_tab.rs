use floem::views::editor::id::EditorId;
use rpc::plugin::VoltID;

use crate::id::{
    DiffEditorId, KeymapId, MarkdownPreviewId, SettingsId, ThemeColorSettingsId,
    VoltViewId,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EditorTabChild {
    Editor(EditorId),
    DiffEditor(DiffEditorId),
    Settings(SettingsId),
    ThemeColorSettings(ThemeColorSettingsId),
    Keymap(KeymapId),
    Volt(VoltViewId, VoltID),
    /// A rendered Markdown document or page. What it shows changes as links are followed.
    MarkdownPreview(MarkdownPreviewId),
}

impl EditorTabChild {
    pub fn id(&self) -> u64 {
        match self {
            EditorTabChild::Editor(id) => id.to_raw(),
            EditorTabChild::DiffEditor(id) => id.to_raw(),
            EditorTabChild::Settings(id) => id.to_raw(),
            EditorTabChild::ThemeColorSettings(id) => id.to_raw(),
            EditorTabChild::Keymap(id) => id.to_raw(),
            EditorTabChild::Volt(id, _) => id.to_raw(),
            EditorTabChild::MarkdownPreview(id) => id.to_raw(),
        }
    }
}

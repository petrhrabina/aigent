use floem::views::editor::id::EditorId;
use rpc::plugin::VoltID;

use crate::{
    id::{
        DiffEditorId, KeymapId, MarkdownPreviewId, SettingsId, ThemeColorSettingsId,
        VoltViewId,
    },
    markdown_preview::MarkdownPreviewSource,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EditorTabChild {
    Editor(EditorId),
    DiffEditor(DiffEditorId),
    Settings(SettingsId),
    ThemeColorSettings(ThemeColorSettingsId),
    Keymap(KeymapId),
    Volt(VoltViewId, VoltID),
    /// The rendered preview of a Markdown document.
    MarkdownPreview(MarkdownPreviewId, MarkdownPreviewSource),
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
            EditorTabChild::MarkdownPreview(id, _) => id.to_raw(),
        }
    }

    pub fn is_settings(&self) -> bool {
        matches!(self, EditorTabChild::Settings(_))
    }
}

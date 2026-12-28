use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

pub use app_types::{
    editor_tab::EditorTabChild,
    session::{EditorTabChildInfo, EditorTabInfo},
};
use floem::{
    peniko::{
        Color,
        kurbo::{Point, Rect, Vec2},
    },
    reactive::{
        Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
    },
    views::editor::id::EditorId,
};
use floem_rope::Rope;
use rpc::{buffer::BufferId, plugin::VoltID};

use crate::editor_ext::EditorDataExt;
use crate::{
    main_split::MainSplitData, plugin::PluginData, window_tab::WindowTabData,
};
use app_types::id::{
    DiffEditorId, EditorTabId, KeymapId, SettingsId, SplitId, ThemeColorSettingsId,
    VoltViewId,
};
use editor::{
    EditorData, EditorInfo,
    diff::{DiffEditorData, DiffEditorInfo},
    doc::{Doc, DocContent},
    editors::{Editors, UnsavedText},
    location::{EditorLocation, EditorPosition},
};
use settings::{LapceConfig, color::LapceColor, icon::LapceIcons};

/// Makes the tab a stored [`EditorTabChildInfo`] describes.
pub trait EditorTabChildInfoExt {
    fn to_data(
        &self,
        data: MainSplitData,
        editor_tab_id: EditorTabId,
    ) -> EditorTabChild;
}

impl EditorTabChildInfoExt for EditorTabChildInfo {
    fn to_data(
        &self,
        data: MainSplitData,
        editor_tab_id: EditorTabId,
    ) -> EditorTabChild {
        match &self {
            EditorTabChildInfo::Editor(editor_info) => {
                let editor_id = editor_info.to_data(data, editor_tab_id);
                EditorTabChild::Editor(editor_id)
            }
            EditorTabChildInfo::DiffEditor(diff_editor_info) => {
                let diff_editor_data = diff_editor_info.to_data(data, editor_tab_id);
                EditorTabChild::DiffEditor(diff_editor_data.id)
            }
            EditorTabChildInfo::Settings => {
                EditorTabChild::Settings(SettingsId::next())
            }
            EditorTabChildInfo::ThemeColorSettings => {
                EditorTabChild::ThemeColorSettings(ThemeColorSettingsId::next())
            }
            EditorTabChildInfo::Keymap => EditorTabChild::Keymap(KeymapId::next()),
            EditorTabChildInfo::Volt(id) => {
                EditorTabChild::Volt(VoltViewId::next(), id.to_owned())
            }
            EditorTabChildInfo::MarkdownPreview(source) => {
                EditorTabChild::MarkdownPreview(
                    app_types::id::MarkdownPreviewId::next(),
                    source.to_owned(),
                )
            }
        }
    }
}

/// Makes the editor tab a stored [`EditorTabInfo`] describes.
pub trait EditorTabInfoExt {
    fn to_data(
        &self,
        data: MainSplitData,
        split: SplitId,
    ) -> RwSignal<EditorTabData>;
}

impl EditorTabInfoExt for EditorTabInfo {
    fn to_data(
        &self,
        data: MainSplitData,
        split: SplitId,
    ) -> RwSignal<EditorTabData> {
        let editor_tab_id = EditorTabId::next();
        let editor_tab_data = {
            let cx = data.scope.create_child();
            let editor_tab_data = EditorTabData {
                scope: cx,
                editor_tab_id,
                split,
                active: self.active,
                children: self
                    .children
                    .iter()
                    .map(|child| {
                        (
                            cx.create_rw_signal(0),
                            cx.create_rw_signal(Rect::ZERO),
                            child.to_data(data.clone(), editor_tab_id),
                        )
                    })
                    .collect(),
                layout_rect: Rect::ZERO,
                window_origin: Point::ZERO,
                locations: cx.create_rw_signal(im::Vector::new()),
                current_location: cx.create_rw_signal(0),
            };
            cx.create_rw_signal(editor_tab_data)
        };
        if self.is_focus {
            data.active_editor_tab.set(Some(editor_tab_id));
        }
        data.editor_tabs.update(|editor_tabs| {
            editor_tabs.insert(editor_tab_id, editor_tab_data);
        });
        editor_tab_data
    }
}

/// Makes the editor a stored [`EditorInfo`] describes.
pub trait EditorInfoExt {
    fn to_data(&self, data: MainSplitData, editor_tab_id: EditorTabId) -> EditorId;
}

impl EditorInfoExt for EditorInfo {
    fn to_data(&self, data: MainSplitData, editor_tab_id: EditorTabId) -> EditorId {
        let editors = &data.editors;
        let common = data.common.clone();
        match &self.content {
            DocContent::File { path, .. } => {
                let unsaved = self.unsaved.clone().map(|text| UnsavedText {
                    text,
                    was_on_disk: self.was_on_disk,
                    text_from: self.text_from.clone(),
                });
                let (doc, _) = data.get_doc(path.clone(), unsaved);
                let editor = editors.make_from_doc(
                    data.scope,
                    doc,
                    Some(editor_tab_id),
                    None,
                    None,
                    common,
                );
                if let Some(confirmed) = self.confirmed {
                    editor.confirmed.set(confirmed);
                }
                editor.go_to_location(
                    EditorLocation {
                        path: path.clone(),
                        position: Some(EditorPosition::Offset(self.offset)),
                        scroll_offset: Some(Vec2::new(
                            self.scroll_offset.0,
                            self.scroll_offset.1,
                        )),
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    },
                    None,
                );

                editor.id()
            }
            DocContent::Local => editors.new_local(data.scope, common),
            DocContent::History(_) => editors.new_local(data.scope, common),
            DocContent::Scratch { name, .. } => {
                let doc = data
                    .scratch_docs
                    .try_update(|scratch_docs| {
                        if let Some(doc) = scratch_docs.get(name) {
                            return doc.clone();
                        }
                        let content = DocContent::Scratch {
                            id: BufferId::next(),
                            name: name.to_string(),
                        };
                        let doc = Doc::new_content(
                            data.scope,
                            content,
                            data.editors,
                            data.common.clone(),
                        );
                        let doc = Rc::new(doc);
                        if let Some(unsaved) = &self.unsaved {
                            doc.reload(Rope::from(unsaved), false);
                        }
                        scratch_docs.insert(name.to_string(), doc.clone());
                        doc
                    })
                    .unwrap();

                editors.new_from_doc(
                    data.scope,
                    doc,
                    Some(editor_tab_id),
                    None,
                    None,
                    common,
                )
            }
        }
    }
}

/// Makes the diff editor a stored [`DiffEditorInfo`] describes.
pub trait DiffEditorInfoExt {
    fn to_data(
        &self,
        data: MainSplitData,
        editor_tab_id: EditorTabId,
    ) -> DiffEditorData;
}

impl DiffEditorInfoExt for DiffEditorInfo {
    fn to_data(
        &self,
        data: MainSplitData,
        editor_tab_id: EditorTabId,
    ) -> DiffEditorData {
        let cx = data.scope;

        let diff_editor_id = DiffEditorId::next();

        let new_doc = {
            let data = data.clone();
            let common = data.common.clone();
            move |content: &DocContent| match content {
                DocContent::File { path, .. } => {
                    let (doc, _) = data.get_doc(path.clone(), None);
                    doc
                }
                DocContent::Local => {
                    Rc::new(Doc::new_local(cx, data.editors, common.clone()))
                }
                // The texts of an agent's edit are not stored. The file is compared with the head.
                DocContent::History(history)
                    if history.version.starts_with("after") =>
                {
                    data.get_doc(history.path.clone(), None).0
                }
                DocContent::History(history) => Doc::of_the_head(
                    cx,
                    history.path.clone(),
                    data.editors,
                    common.clone(),
                ),
                DocContent::Scratch { name, .. } => {
                    let doc_content = DocContent::Scratch {
                        id: BufferId::next(),
                        name: name.to_string(),
                    };
                    let doc = Doc::new_content(
                        cx,
                        doc_content,
                        data.editors,
                        common.clone(),
                    );
                    let doc = Rc::new(doc);
                    data.scratch_docs.update(|scratch_docs| {
                        scratch_docs.insert(name.to_string(), doc.clone());
                    });
                    doc
                }
            }
        };

        let left_doc = new_doc(&self.left_content);
        let right_doc = new_doc(&self.right_content);

        let diff_editor_data = DiffEditorData::new(
            cx,
            diff_editor_id,
            editor_tab_id,
            left_doc,
            right_doc,
            data.editors,
            data.common.clone(),
        );

        data.diff_editors.update(|diff_editors| {
            diff_editors.insert(diff_editor_id, diff_editor_data.clone());
        });

        diff_editor_data
    }
}

pub(crate) enum EditorTabChildSource {
    Editor { path: PathBuf, doc: Rc<Doc> },
    DiffEditor { left: Rc<Doc>, right: Rc<Doc> },
    NewFileEditor,
    Settings,
    ThemeColorSettings,
    Keymap,
    Volt(VoltID),
}

#[derive(PartialEq)]
pub struct EditorTabChildViewInfo {
    pub icon: String,
    pub color: Option<Color>,
    pub name: String,
    pub path: Option<PathBuf>,
    pub confirmed: Option<RwSignal<bool>>,
    pub is_pristine: bool,
}

impl EditorTabChildViewInfo {
    /// The tab's states in words, "preview" and "modified", while they hold.
    pub fn description(&self) -> Option<String> {
        let preview = self.confirmed.is_some_and(|confirmed| !confirmed.get());
        let states: Vec<&str> =
            [(preview, "preview"), (!self.is_pristine, "modified")]
                .into_iter()
                .filter_map(|(on, state)| on.then_some(state))
                .collect();
        (!states.is_empty()).then(|| states.join(", "))
    }
}

/// The file's name, and what there is to say of the file on disk.
fn tab_name(path: &Path, disk_mark: &str) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    format!("{name}{disk_mark}")
}

/// What [`EditorTabChild`] does with the editors' and the window tab's data: the enum itself is
/// plain data in `app_types`.
pub trait EditorTabChildExt {
    fn child_info(&self, data: &WindowTabData) -> EditorTabChildInfo;

    fn view_info(
        &self,
        editors: Editors,
        diff_editors: RwSignal<im::HashMap<DiffEditorId, DiffEditorData>>,
        plugin: PluginData,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Memo<EditorTabChildViewInfo>;
}

impl EditorTabChildExt for EditorTabChild {
    fn child_info(&self, data: &WindowTabData) -> EditorTabChildInfo {
        match &self {
            EditorTabChild::Editor(editor_id) => {
                let editor_data = data
                    .main_split
                    .editors
                    .editor_untracked(*editor_id)
                    .unwrap();
                EditorTabChildInfo::Editor(editor_data.editor_info(data))
            }
            EditorTabChild::DiffEditor(diff_editor_id) => {
                let diff_editor_data = data
                    .main_split
                    .diff_editors
                    .get_untracked()
                    .get(diff_editor_id)
                    .cloned()
                    .unwrap();
                EditorTabChildInfo::DiffEditor(diff_editor_data.diff_editor_info())
            }
            EditorTabChild::Settings(_) => EditorTabChildInfo::Settings,
            EditorTabChild::ThemeColorSettings(_) => {
                EditorTabChildInfo::ThemeColorSettings
            }
            EditorTabChild::Keymap(_) => EditorTabChildInfo::Keymap,
            EditorTabChild::Volt(_, id) => EditorTabChildInfo::Volt(id.to_owned()),
            EditorTabChild::MarkdownPreview(_, source) => {
                EditorTabChildInfo::MarkdownPreview(source.to_owned())
            }
        }
    }

    fn view_info(
        &self,
        editors: Editors,
        diff_editors: RwSignal<im::HashMap<DiffEditorId, DiffEditorData>>,
        plugin: PluginData,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Memo<EditorTabChildViewInfo> {
        match self.clone() {
            EditorTabChild::Editor(editor_id) => Memo::new(move |_| {
                let config = config.get();
                let editor_data = editors.editor(editor_id);
                let path = if let Some(editor_data) = editor_data {
                    let doc = editor_data.doc_signal().get();
                    let (content, is_pristine, confirmed) = (
                        doc.content.get(),
                        doc.buffer.with(|b| b.is_pristine()),
                        editor_data.confirmed,
                    );
                    match content {
                        DocContent::File { path, .. } => {
                            Some((path, confirmed, is_pristine, doc.disk_mark()))
                        }
                        DocContent::Local => None,
                        DocContent::History(_) => None,
                        DocContent::Scratch { name, .. } => {
                            Some((PathBuf::from(name), confirmed, is_pristine, ""))
                        }
                    }
                } else {
                    None
                };
                let (icon, color, name, confirmed, is_pristine) = match path {
                    Some((ref path, confirmed, is_pritine, mark)) => {
                        let (svg, color) = config.file_svg(path);
                        (
                            svg,
                            color,
                            tab_name(path, mark),
                            Some(confirmed),
                            is_pritine,
                        )
                    }
                    None => (
                        config.ui_svg(LapceIcons::FILE),
                        Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
                        "local".to_string(),
                        None,
                        true,
                    ),
                };
                EditorTabChildViewInfo {
                    icon,
                    color,
                    name,
                    path: path.map(|opt| opt.0),
                    confirmed,
                    is_pristine,
                }
            }),
            EditorTabChild::DiffEditor(diff_editor_id) => Memo::new(move |_| {
                let config = config.get();
                let diff_editor_data = diff_editors
                    .with(|diff_editors| diff_editors.get(&diff_editor_id).cloned());
                let confirmed = diff_editor_data.as_ref().map(|d| d.confirmed);

                // When neither side is a file, both are of one that has changed since.
                let history =
                    diff_editor_data.as_ref().and_then(|diff| {
                        match diff.left.doc_signal().with(|doc| doc.content.get()) {
                            DocContent::History(history) => Some(history.path),
                            _ => None,
                        }
                    });
                let info = diff_editor_data
                    .map(|diff_editor_data| {
                        [diff_editor_data.left, diff_editor_data.right].map(|data| {
                            let (content, is_pristine, mark) =
                                data.doc_signal().with(|doc| {
                                    (
                                        doc.content.get(),
                                        doc.buffer.with(|b| b.is_pristine()),
                                        doc.disk_mark(),
                                    )
                                });
                            match content {
                                DocContent::File { path, .. } => {
                                    Some((path, is_pristine, mark))
                                }
                                DocContent::Local => None,
                                DocContent::History(_) => None,
                                DocContent::Scratch { name, .. } => {
                                    Some((PathBuf::from(name), is_pristine, ""))
                                }
                            }
                        })
                    })
                    .unwrap_or([None, None]);
                let info = match info {
                    [None, None] => [history.map(|path| (path, true, "")), None],
                    info => info,
                };

                let (icon, color, path, is_pristine) = match info {
                    [Some((path, is_pristine, mark)), None]
                    | [None, Some((path, is_pristine, mark))] => {
                        let (svg, color) = config.file_svg(&path);
                        (
                            svg,
                            color,
                            format!("{} (Diff)", tab_name(&path, mark)),
                            is_pristine,
                        )
                    }
                    [
                        Some((left_path, left_is_pristine, left_mark)),
                        Some((right_path, right_is_pristine, right_mark)),
                    ] => {
                        let (svg, color) =
                            config.files_svg(&[&left_path, &right_path]);
                        let left_file_name = tab_name(&left_path, left_mark);
                        let right_file_name = tab_name(&right_path, right_mark);
                        (
                            svg,
                            color,
                            format!("{left_file_name} - {right_file_name} (Diff)"),
                            left_is_pristine && right_is_pristine,
                        )
                    }
                    [None, None] => (
                        config.ui_svg(LapceIcons::FILE),
                        Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
                        "local".to_string(),
                        true,
                    ),
                };
                EditorTabChildViewInfo {
                    icon,
                    color,
                    name: path,
                    path: None,
                    confirmed,
                    is_pristine,
                }
            }),
            EditorTabChild::Settings(_) => Memo::new(move |_| {
                let config = config.get();
                EditorTabChildViewInfo {
                    icon: config.ui_svg(LapceIcons::SETTINGS),
                    color: Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
                    name: "Settings".to_string(),
                    path: None,
                    confirmed: None,
                    is_pristine: true,
                }
            }),
            EditorTabChild::ThemeColorSettings(_) => Memo::new(move |_| {
                let config = config.get();
                EditorTabChildViewInfo {
                    icon: config.ui_svg(LapceIcons::SYMBOL_COLOR),
                    color: Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
                    name: "Theme Colors".to_string(),
                    path: None,
                    confirmed: None,
                    is_pristine: true,
                }
            }),
            EditorTabChild::Keymap(_) => Memo::new(move |_| {
                let config = config.get();
                EditorTabChildViewInfo {
                    icon: config.ui_svg(LapceIcons::KEYBOARD),
                    color: Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
                    name: "Keyboard Shortcuts".to_string(),
                    path: None,
                    confirmed: None,
                    is_pristine: true,
                }
            }),
            EditorTabChild::Volt(_, id) => Memo::new(move |_| {
                let config = config.get();
                let display_name = plugin
                    .installed
                    .with(|volts| volts.get(&id).cloned())
                    .map(|volt| volt.meta.with(|m| m.display_name.clone()))
                    .or_else(|| {
                        plugin.available.volts.with(|volts| {
                            let volt = volts.get(&id);
                            volt.map(|volt| {
                                volt.info.with(|m| m.display_name.clone())
                            })
                        })
                    })
                    .unwrap_or_else(|| id.name.clone());
                EditorTabChildViewInfo {
                    icon: config.ui_svg(LapceIcons::EXTENSIONS),
                    color: Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
                    name: display_name,
                    path: None,
                    confirmed: None,
                    is_pristine: true,
                }
            }),
            EditorTabChild::MarkdownPreview(_, source) => {
                crate::markdown_preview::tab_view_info(source, config)
            }
        }
    }
}

#[derive(Clone)]
pub struct EditorTabData {
    pub scope: Scope,
    pub split: SplitId,
    pub editor_tab_id: EditorTabId,
    pub active: usize,
    pub children: Vec<(RwSignal<usize>, RwSignal<Rect>, EditorTabChild)>,
    pub window_origin: Point,
    pub layout_rect: Rect,
    pub locations: RwSignal<im::Vector<EditorLocation>>,
    pub current_location: RwSignal<usize>,
}

impl EditorTabData {
    pub(crate) fn child_index(&self, child: &EditorTabChild) -> Option<usize> {
        self.children.iter().position(|(_, _, c)| c == child)
    }

    pub(crate) fn get_editor(
        &self,
        editors: Editors,
        path: &Path,
    ) -> Option<(usize, EditorData)> {
        for (i, child) in self.children.iter().enumerate() {
            if let (_, _, EditorTabChild::Editor(editor_id)) = child
                && let Some(editor) = editors.editor_untracked(*editor_id)
            {
                let is_path = editor.doc().content.with_untracked(|content| {
                    if let DocContent::File { path: p, .. } = content {
                        p == path
                    } else {
                        false
                    }
                });
                if is_path {
                    return Some((i, editor));
                }
            }
        }
        None
    }

    pub(crate) fn get_unconfirmed_editor_tab_child(
        &self,
        editors: Editors,
        diff_editors: &im::HashMap<EditorId, DiffEditorData>,
    ) -> Option<(usize, EditorTabChild)> {
        for (i, (_, _, child)) in self.children.iter().enumerate() {
            match child {
                EditorTabChild::Editor(editor_id) => {
                    if let Some(editor) = editors.editor_untracked(*editor_id) {
                        let confirmed = editor.confirmed.get_untracked();
                        if !confirmed {
                            return Some((i, child.clone()));
                        }
                    }
                }
                EditorTabChild::DiffEditor(diff_editor_id) => {
                    if let Some(diff_editor) = diff_editors.get(diff_editor_id) {
                        let confirmed = diff_editor.confirmed.get_untracked();
                        if !confirmed {
                            return Some((i, child.clone()));
                        }
                    }
                }
                _ => (),
            }
        }
        None
    }

    pub fn tab_info(&self, data: &WindowTabData) -> EditorTabInfo {
        EditorTabInfo {
            active: self.active,
            is_focus: data.main_split.active_editor_tab.get_untracked()
                == Some(self.editor_tab_id),
            children: self
                .children
                .iter()
                .map(|(_, _, child)| child.child_info(data))
                .collect(),
        }
    }
}

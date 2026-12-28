//! Showing and hiding the Markdown preview: the button in the header of a tab group, the command
//! `toggle_markdown_preview`, and the preview that `editor.show-markdown-preview` shows on its own.

use std::{path::PathBuf, rc::Rc, time::Duration};

use app_types::{
    doc::DocContent,
    editor_location::EditorLocation,
    editor_tab::EditorTabChild,
    id::{EditorTabId, MarkdownPreviewId},
    markdown_preview::MarkdownPreviewSource,
};
use editor::{EditorData, doc::Doc};
use floem::{
    Timer,
    reactive::{Effect, RwSignal, SignalGet, SignalTrack, SignalUpdate, SignalWith},
};

use crate::{
    editor_tab::EditorTabData, main_split::MainSplitData,
    markdown_preview::preview_source,
};

/// Where a tab is.
pub(crate) struct Place {
    pub group: EditorTabId,
    editor_tab: RwSignal<EditorTabData>,
    index: usize,
    pub child: EditorTabChild,
}

impl Place {
    fn is_in_front(&self) -> bool {
        self.editor_tab.with(|tab| tab.active) == self.index
    }

    fn bring_to_front(&self) {
        if !Effect::untrack(|| self.is_in_front()) {
            self.editor_tab.update(|tab| tab.active = self.index);
        }
    }
}

impl MainSplitData {
    /// What the preview of the document `editor` shows is, `None` when it has none: a page for
    /// the source of one. Tracked.
    pub(crate) fn preview_source_of(
        &self,
        editor: &EditorData,
    ) -> Option<MarkdownPreviewSource> {
        let doc: Rc<Doc> = editor.doc_signal().get();
        let language = doc.language().get();
        let source = doc
            .content
            .with(|content| preview_source(content, language))?;
        Some(self.pages.preview_of(source))
    }

    /// The file `source` is made of. Untracked.
    pub(crate) fn path_of(&self, source: &MarkdownPreviewSource) -> Option<PathBuf> {
        match source {
            MarkdownPreviewSource::File(path) => Some(path.clone()),
            MarkdownPreviewSource::Page(route) => self.pages.source_of(route),
            MarkdownPreviewSource::Scratch(_) => None,
        }
    }

    /// The first tab for which `matches` holds. Tracked.
    fn find_tab(&self, matches: impl Fn(&EditorTabChild) -> bool) -> Option<Place> {
        let editor_tabs = self.editor_tabs.get();
        editor_tabs.iter().find_map(|(group, editor_tab)| {
            editor_tab.with(|tab| {
                let index = tab
                    .children
                    .iter()
                    .position(|(_, _, child)| matches(child))?;
                Some(Place {
                    group: *group,
                    editor_tab: *editor_tab,
                    index,
                    child: tab.children[index].2.clone(),
                })
            })
        })
    }

    pub(crate) fn preview_tab(
        &self,
        source: &MarkdownPreviewSource,
    ) -> Option<Place> {
        self.find_tab(|child| {
            matches!(child, EditorTabChild::MarkdownPreview(id)
                if self.previews.source(*id).as_ref() == Some(source))
        })
    }

    /// The tab with an editor of the document `source` names, or of the one a page is made of.
    pub(crate) fn source_tab(
        &self,
        source: &MarkdownPreviewSource,
    ) -> Option<Place> {
        let path = self.path_of(source);
        self.find_tab(|child| {
            let EditorTabChild::Editor(editor_id) = child else {
                return false;
            };
            let Some(editor) = self.editors.editor(*editor_id) else {
                return false;
            };
            let doc = editor.doc_signal().get();
            doc.content.with(|content| match source {
                MarkdownPreviewSource::Scratch(name) => {
                    matches!(content, DocContent::Scratch { name: its, .. } if its == name)
                }
                _ => path.is_some() && content.path() == path.as_ref(),
            })
        })
    }

    /// The tab in front of the group.
    pub(crate) fn front_child(&self, group: EditorTabId) -> Option<EditorTabChild> {
        let editor_tab = self.editor_tabs.with(|tabs| tabs.get(&group).copied())?;
        editor_tab.with(|tab| {
            let (_, _, child) = tab.children.get(tab.active)?;
            Some(child.clone())
        })
    }

    /// Whether the preview of the document in front of the group shows, or `None` when neither a
    /// Markdown document nor a preview is in front. Tracked.
    pub fn markdown_preview_shown(&self, group: EditorTabId) -> Option<bool> {
        match self.front_child(group)? {
            EditorTabChild::MarkdownPreview(_) => Some(true),
            EditorTabChild::Editor(editor_id) => {
                let source =
                    self.preview_source_of(&self.editors.editor(editor_id)?)?;
                let preview = self.preview_tab(&source);
                Some(preview.is_some_and(|preview| preview.is_in_front()))
            }
            _ => None,
        }
    }

    /// Shows the preview of the Markdown document in front of the group beside it, or closes the
    /// one that shows. With a preview in front, closes it and goes back to its document.
    pub fn toggle_markdown_preview(&self, group: EditorTabId) {
        Effect::untrack(|| match self.front_child(group) {
            Some(EditorTabChild::Editor(editor_id)) => {
                let editor = self.editors.editor(editor_id);
                let source =
                    editor.and_then(|editor| self.preview_source_of(&editor));
                let Some(source) = source else {
                    tracing::debug!("the tab in front shows no markdown document");
                    return;
                };
                match self.preview_tab(&source) {
                    Some(preview) if preview.is_in_front() => {
                        self.editor_tab_child_close(
                            preview.group,
                            preview.child,
                            false,
                        );
                    }
                    Some(preview) => preview.bring_to_front(),
                    None => {
                        self.previews.wanted(&source);
                        self.show_preview_beside(group, source);
                    }
                }
            }
            Some(child @ EditorTabChild::MarkdownPreview(_)) => {
                self.go_back_to_source(group, child)
            }
            _ => tracing::debug!("no markdown document or preview is in front"),
        })
    }

    /// Closes the `preview` in the group and shows the document it renders.
    fn go_back_to_source(&self, group: EditorTabId, preview: EditorTabChild) {
        let EditorTabChild::MarkdownPreview(id) = &preview else {
            return;
        };
        let Some(source) = self.previews.source(*id) else {
            return;
        };
        if self.source_tab(&source).is_none()
            && let Some(path) = self.path_of(&source)
        {
            // Opened before the preview closes: the group would go with its last tab.
            self.active_editor_tab.set(Some(group));
            self.jump_to_location(
                EditorLocation {
                    path,
                    position: None,
                    scroll_offset: None,
                    ignore_unconfirmed: true,
                    same_editor_tab: true,
                },
                None,
            );
        }
        let source = self.source_tab(&source);
        self.editor_tab_child_close(group, preview, false);
        if let Some(source) = source {
            self.focus_child(&source.child);
        }
    }

    /// Adds a preview of `source` beside the group. With the previews shown on their own, it is
    /// the one that follows the active document, and takes the place of the one that did.
    fn show_preview_beside(
        &self,
        group: EditorTabId,
        source: MarkdownPreviewSource,
    ) {
        let preview = self.previews.create(source);
        if !self.shows_previews() {
            self.add_markdown_preview_to_the_side(group, preview);
            return;
        }
        let previous = self.automatic_preview();
        if let EditorTabChild::MarkdownPreview(id) = &preview {
            self.previews.automatic.set(Some(*id));
        }
        match previous {
            Some(previous) => previous.editor_tab.update(|tab| {
                if let EditorTabChild::MarkdownPreview(id) = &previous.child {
                    self.previews.remove(*id);
                }
                tab.children[previous.index] = (
                    tab.scope.create_rw_signal(previous.index),
                    tab.scope.create_rw_signal(Default::default()),
                    preview,
                );
                // The user can have moved it into the group of the document.
                if previous.group != group {
                    tab.active = previous.index;
                }
            }),
            None => self.add_markdown_preview_to_the_side(group, preview),
        }
    }

    /// Whether `editor.show-markdown-preview` is on. Tracked.
    fn shows_previews(&self) -> bool {
        self.common
            .config
            .with(|config| config.editor.show_markdown_preview)
    }

    /// Forgets the preview `id`, whose tab was closed, and keeps one of what it was opened for
    /// from being shown on its own.
    pub(crate) fn preview_closed(&self, id: MarkdownPreviewId) {
        let tab = Effect::untrack(|| self.previews.tab(id));
        if let Some(tab) = tab
            && Effect::untrack(|| self.shows_previews())
        {
            let source = tab
                .history
                .with_untracked(|history| history.origin().clone());
            self.previews.closed.update(|closed| {
                closed.insert(source);
            });
        }
        self.previews.remove(id);
    }

    /// The preview that follows the active document, if it is open.
    fn automatic_preview(&self) -> Option<Place> {
        let automatic = self.previews.automatic.get()?;
        self.find_tab(|child| {
            matches!(child, EditorTabChild::MarkdownPreview(id) if *id == automatic)
        })
    }

    /// The group and the source of the active editor when it is a tab with a Markdown document.
    fn active_source(&self) -> Option<(EditorTabId, MarkdownPreviewSource)> {
        let group = self.active_editor_tab.get()?;
        let Some(EditorTabChild::Editor(editor_id)) = self.front_child(group) else {
            return None;
        };
        let editor = self.editors.editor(editor_id)?;
        Some((group, self.preview_source_of(&editor)?))
    }

    /// Whether the document the preview was shown on its own for has no editor any more. Links
    /// can have led it elsewhere since.
    fn automatic_preview_is_left(&self) -> bool {
        let preview = self.automatic_preview().map(|preview| preview.child);
        let Some(EditorTabChild::MarkdownPreview(id)) = preview else {
            return false;
        };
        self.previews.tab(id).is_some_and(|tab| {
            let origin = tab.history.with(|history| history.origin().clone());
            self.source_tab(&origin).is_none()
        })
    }

    /// Shows the preview of the active Markdown document while the setting is on.
    pub(crate) fn follow_with_preview(&self) {
        let main_split = self.clone();
        self.scope.create_effect(move |previous| {
            if !main_split.shows_previews() {
                return None;
            }
            // Closing the tab of a document is seen even when the active one stays.
            main_split.editor_tabs.track();
            let now = (
                main_split.active_source(),
                main_split.automatic_preview_is_left(),
            );
            if previous.flatten().as_ref() != Some(&now)
                && (now.0.is_some() || now.1)
            {
                // What changes the tabs has to be done with it first.
                let main_split = main_split.clone();
                Timer::after(Duration::ZERO, move || {
                    // The window can have closed meanwhile.
                    if main_split.previews.automatic.try_get_untracked().is_some() {
                        Effect::untrack(|| main_split.update_automatic_preview());
                    }
                });
            }
            Some(now)
        });
    }

    fn update_automatic_preview(&self) {
        if !self.shows_previews() {
            return;
        }
        let closed = self.previews.closed;
        let gone: Vec<_> = closed
            .get()
            .into_iter()
            .filter(|source| self.source_tab(source).is_none())
            .collect();
        for source in gone {
            self.previews.wanted(&source);
        }

        if let Some((group, source)) = self.active_source()
            && !closed.with(|closed| closed.contains(&source))
        {
            match self.preview_tab(&source) {
                None => self.show_preview_beside(group, source),
                Some(preview) => {
                    if preview.group != group {
                        preview.bring_to_front();
                    }
                    // One restored with the session goes on following.
                    if self.automatic_preview().is_none()
                        && let EditorTabChild::MarkdownPreview(id) = preview.child
                    {
                        self.previews.automatic.set(Some(id));
                    }
                }
            }
        } else if self.automatic_preview_is_left()
            && let Some(preview) = self.automatic_preview()
        {
            self.editor_tab_child_close(preview.group, preview.child, false);
        }
    }
}

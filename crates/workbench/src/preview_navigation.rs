//! Finding the way in previews and pages: opening a page, following a link, back and forward, and
//! the source of what shows.

use std::path::{Path, PathBuf};

use app_types::{
    editor_location::{EditorLocation, EditorPosition},
    editor_tab::EditorTabChild,
    id::{EditorTabId, MarkdownPreviewId},
    markdown_preview::MarkdownPreviewSource,
};
use command::InternalCommand;
use floem::reactive::{Effect, SignalGet, SignalUpdate, SignalWith};
use markdown::LinkTarget;

use crate::{
    main_split::MainSplitData,
    markdown_preview::add_tab_child,
    pages::link::{Goal, Links, source_of_route},
    preview_history::Visit,
    preview_state::PreviewTab,
};

impl MainSplitData {
    /// The title of the preview `id`: a page has its own. Tracked.
    pub fn preview_title(&self, id: MarkdownPreviewId) -> String {
        match self.previews.source(id) {
            Some(MarkdownPreviewSource::Page(route)) => {
                self.pages.title(&route).unwrap_or(route)
            }
            Some(source) => source.title(),
            None => String::new(),
        }
    }

    /// The preview in front of the active group. Tracked.
    fn active_preview(&self) -> Option<PreviewTab> {
        let group = self.active_editor_tab.get()?;
        match self.front_child(group)? {
            EditorTabChild::MarkdownPreview(id) => self.previews.tab(id),
            _ => None,
        }
    }

    pub(crate) fn is_preview_active(&self) -> bool {
        Effect::untrack(|| self.active_preview()).is_some()
    }

    /// Goes back or forward in the active tab. False when it is no preview, or has nowhere to go.
    pub(crate) fn step_in_active_preview(&self, forward: bool) -> bool {
        Effect::untrack(|| self.active_preview())
            .is_some_and(|tab| tab.step(forward))
    }

    /// Shows the page with `route`: its tab when it has one. Otherwise the page tab in front of
    /// the active group goes to it, or with `apart` it gets a tab of its own.
    pub fn open_page(&self, route: &str, apart: bool) {
        let source = MarkdownPreviewSource::Page(route.to_string());
        self.previews.wanted(&source);
        if let Some(open) = Effect::untrack(|| self.preview_tab(&source)) {
            self.focus_child(&open.child);
            return;
        }
        let visit = Visit {
            source,
            place: None,
        };
        let here = Effect::untrack(|| self.active_preview()).filter(|tab| {
            let source = Effect::untrack(|| tab.source());
            !apart && matches!(source, MarkdownPreviewSource::Page(_))
        });
        match here {
            Some(tab) => tab.go(visit),
            None => self.open_preview(visit),
        }
    }

    /// Opens a new preview in front of the active group, or of the first one there is.
    fn open_preview(&self, visit: Visit) {
        let group = self.group_to_open_in();
        add_tab_child(group, self.previews.create_at(visit));
        self.tab_opened.notify();
        let id = group.with_untracked(|group| group.editor_tab_id);
        if self.active_editor_tab.get_untracked() != Some(id) {
            self.active_editor_tab.set(Some(id));
        }
    }

    /// Does what a click on a link in the preview `id` does: documents and pages show in its tab,
    /// or with `apart` in one of their own.
    pub(crate) fn follow_preview_link(
        &self,
        id: MarkdownPreviewId,
        target: &LinkTarget,
        apart: bool,
    ) {
        let Some(tab) = Effect::untrack(|| self.previews.tab(id)) else {
            return;
        };
        let from = Effect::untrack(|| tab.source());
        let path = self.path_of(&from);
        let goal = Links {
            from: &from,
            base_dir: path.as_deref().and_then(|path| path.parent()),
            workspace: self.pages.workspace(),
            is_page: &|route| self.pages.info(route).is_some(),
            is_file: &|path| path.is_file(),
        }
        .resolve(target);
        match goal {
            Goal::Preview { source, place } => {
                let source = Effect::untrack(|| self.pages.preview_of(source));
                let visit = Visit { source, place };
                if apart {
                    self.open_preview(visit);
                } else {
                    tab.go(visit);
                }
            }
            other => self.leave_preview(other, target),
        }
    }

    /// Does what a click on a link in a message of the agent does. Paths are those of the
    /// project, as in a page: a page and a Markdown file show in the tab they have, in the one in
    /// front when both are pages, or in a new one.
    pub(crate) fn follow_message_link(&self, target: &LinkTarget) {
        let workspace = self.pages.workspace();
        let is_page = |route: &str| {
            let has_source = |workspace| source_of_route(workspace, route).is_file();
            self.pages.info(route).is_some() || workspace.is_some_and(has_source)
        };
        if let LinkTarget::File { path, .. } = target
            && path.starts_with('/')
            && !is_page(path.trim_end_matches('/'))
            && !Path::new(path).is_file()
        {
            tracing::debug!("the link {target:?} in a message leads nowhere");
            return;
        }
        let goal = Links {
            from: &MarkdownPreviewSource::Page("/".to_string()),
            base_dir: workspace,
            workspace,
            is_page: &is_page,
            is_file: &|path| path.is_file(),
        };
        let goal = match target {
            // It is of the message, which has no headings to go to.
            LinkTarget::Anchor { .. } => Goal::Nothing,
            _ => Effect::untrack(|| goal.resolve(target)),
        };
        let Goal::Preview { source, place } = goal else {
            return self.leave_preview(goal, target);
        };
        if let MarkdownPreviewSource::Page(route) = &source
            && place.is_none()
        {
            return self.open_page(route, false);
        }
        self.previews.wanted(&source);
        let source = Effect::untrack(|| self.pages.preview_of(source));
        let open = Effect::untrack(|| self.preview_tab(&source));
        let visit = Visit { source, place };
        match open {
            Some(open) => {
                self.focus_child(&open.child);
                if let Some(tab) = Effect::untrack(|| self.active_preview()) {
                    tab.go(visit);
                }
            }
            None => self.open_preview(visit),
        }
    }

    /// Goes to what is no preview.
    fn leave_preview(&self, goal: Goal, target: &LinkTarget) {
        match goal {
            Goal::Preview { .. } => {}
            Goal::File { path, line } => {
                self.common
                    .internal_command
                    .send(InternalCommand::JumpToLocation {
                        location: location(path, line, false),
                    })
            }
            Goal::Uri(uri) => self
                .common
                .internal_command
                .send(InternalCommand::OpenWebUri { uri }),
            Goal::Nothing => {
                tracing::debug!("the link {target:?} leads nowhere")
            }
        }
    }

    /// Shows the file at `path` in an editor beside the preview `id`, at a line counted from 0:
    /// where it is open, otherwise in the group next to the preview's, which is made if there is
    /// none.
    pub(crate) fn open_beside_preview(
        &self,
        id: MarkdownPreviewId,
        path: PathBuf,
        line: Option<usize>,
    ) {
        let source = MarkdownPreviewSource::File(path.clone());
        let open = Effect::untrack(|| self.source_tab(&source));
        let group = match open {
            Some(open) => {
                self.focus_child(&open.child);
                Some(open.group)
            }
            None => self.group_beside(&EditorTabChild::MarkdownPreview(id)),
        };
        if group.is_some() {
            self.active_editor_tab.set(group);
        }
        self.jump_to_location(location(path, line, true), None);
    }

    /// The group after the one with `child` in layout order, the one before it when it is the
    /// last, or a new one when it is the only one.
    fn group_beside(&self, child: &EditorTabChild) -> Option<EditorTabId> {
        let order = Effect::untrack(|| self.editor_tabs_in_layout_order());
        let at = order.iter().position(|(_, group)| {
            group.with_untracked(|group| group.child_index(child).is_some())
        })?;
        let neighbour = order
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|before| order.get(before)));
        match neighbour {
            Some((id, _)) => Some(*id),
            None => {
                let group = self.empty_group_beside(order[at].0)?;
                Some(group.with_untracked(|group| group.editor_tab_id))
            }
        }
    }
}

fn location(
    path: PathBuf,
    line: Option<usize>,
    same_editor_tab: bool,
) -> EditorLocation {
    EditorLocation {
        path,
        position: line.map(EditorPosition::Line),
        scroll_offset: None,
        ignore_unconfirmed: false,
        same_editor_tab,
    }
}

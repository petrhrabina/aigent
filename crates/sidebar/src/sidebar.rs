//! The sidebar: the rail with an icon for each panel, and the panel that is open next to it.
//!
//! `WindowState` has what is selected and the data, the panel keeps only the state of the trees and the switch of
//! the archive. A project is a folder in the tree of pages. Workspaces and threads are not here: they have tabs,
//! and the palette finds the archived threads.

mod items;
mod projects;
mod rail;
mod section;
mod sources;
mod tree_panel;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use explorer::Explorer;
use gpui_kit::component::{
    ActiveTheme, StyledExt, h_flex,
    sidebar::{SidebarItem, SidebarMenu, SidebarMenuItem},
    v_flex,
};
use gpui_kit::{
    AnyElement, AnyView, App, AppContext, Context, Entity, EntityId, FocusHandle,
    Focusable, InteractiveElement, IntoElement, ParentElement, Rems, Render,
    SharedString, StatefulInteractiveElement, Styled, TestSupportExt, Window,
    assets, div, rems,
};
use lsp_view::PlacesPanel;
use page::Page;
use project::{Project, ProjectId};
use search_view::SearchPanel;
use window::{Panel, ShowProject, TabKind, View, WindowState};
use workspace::WorkspaceId;

pub use projects::new_project;

use items::{action, active, placeholder};
use section::section;
use sources::{FileExplorerSource, PageSource, folder_of, page_of, row_of};
use tree_panel::{TreePanel, TreePanelEvent};

/// That of the panel, without the rail.
const PANEL_WIDTH: Rems = rems(16.25);

/// The width of the sidebar. Without a panel only the rail is left.
#[must_use]
pub fn width(has_panel: bool) -> Rems {
    let panel = if has_panel { PANEL_WIDTH.0 } else { 0. };
    rems(rail::WIDTH.0 + panel)
}

pub struct SidebarPanel {
    /// Of the panel, without the rail.
    focus: FocusHandle,
    state: Entity<WindowState>,
    file_explorer: Entity<TreePanel>,
    pages: Entity<TreePanel>,
    /// `None` when the window cannot search.
    search: Option<Entity<SearchPanel>>,
    /// The panel of the changes. `workbench` makes it, here is only its place. `None` when the window has no
    /// git.
    changes: Option<AnyView>,
    places: Entity<PlacesPanel>,
    /// The workspace whose pages the tree shows.
    shown: Option<WorkspaceId>,
    /// The folder whose files the Explorer shows.
    shown_cwd: Option<PathBuf>,
    /// What its search leaves out.
    left_out: Vec<String>,
    /// The number of the change of the data that each tree was last loaded after.
    loaded: HashMap<EntityId, usize>,
    /// Whether the list of projects has only the archived ones.
    is_archive: bool,
    /// The projects that the tree was last made of.
    shown_projects: Known,
    /// The project that is to be unfolded.
    wanted: Option<ProjectId>,
}

/// Who reads the pages, `None` when the window cannot show any.
fn pages_of(state: &WindowState, cx: &App) -> Option<Arc<dyn page::Source>> {
    state.pages().map(|it| it.read(cx).source())
}

/// The projects as the tree needs them: `None` until they are read, or why they could not be.
type Known = Result<Option<Vec<Project>>, String>;

fn projects_of(state: &WindowState, cx: &App) -> Known {
    let list = state.projects(cx);
    match list.error() {
        Some(error) => Err(error.to_string()),
        None => Ok(list.ready().cloned()),
    }
}

impl SidebarPanel {
    /// Puts the cursor into the search field, after a key has opened the panel.
    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        if let Some(search) = self.search.clone() {
            search.update(cx, |search, cx| search.focus(window, cx));
        }
    }

    /// Searches in files for a text that is selected elsewhere.
    pub fn search_for(&self, text: String, window: &mut Window, cx: &mut App) {
        if let Some(search) = self.search.clone() {
            search.update(cx, |search, cx| search.search_for(text, window, cx));
        }
    }

    pub fn new(
        state: Entity<WindowState>,
        changes: Option<AnyView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let file_explorer = cx.new(|cx| {
            let source = FileExplorerSource::new(state.read(cx), cx);
            let source = Arc::new(source);
            let is_searchable = state.read(cx).search().is_some();
            TreePanel::new("Search files", source, window, cx)
                .searchable(is_searchable)
        });
        let pages = cx.new(|cx| {
            let source = Arc::new(PageSource {
                source: pages_of(state.read(cx), cx),
                workspace: None,
                projects: Vec::new(),
            });
            TreePanel::new("Search pages", source, window, cx).with_home("Overview")
        });

        for tree in [&file_explorer, &pages] {
            cx.subscribe(tree, |this, tree, event, cx| {
                this.on_tree_event(&tree, event, cx);
            })
            .detach();
        }
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.update_trees(cx);
            this.unfold_wanted(window, cx);
            // The window keeps the sidebar as it was drawn until it is told of a change.
            cx.notify();
        })
        .detach();

        cx.subscribe_in(
            &state,
            window,
            |this, _, show: &ShowProject, window, cx| {
                this.wanted = Some(show.0.clone());
                this.update_trees(cx);
                this.unfold_wanted(window, cx);
            },
        )
        .detach();

        let search = state.read(cx).search().cloned();
        let mut panel = Self {
            focus: cx.focus_handle(),
            search: search.map(|search| {
                let contents = search.contents;
                cx.new(|cx| SearchPanel::new(state.clone(), contents, window, cx))
            }),
            changes,
            places: cx.new(|cx| PlacesPanel::new(state.clone(), window, cx)),
            shown_cwd: None,
            left_out: Vec::new(),
            loaded: HashMap::new(),
            state,
            file_explorer,
            pages,
            shown: None,
            is_archive: false,
            shown_projects: Ok(None),
            wanted: None,
        };
        panel.update_trees(cx);
        panel
    }

    /// When another workspace is selected, changes the data of the trees and loads the
    /// open one.
    fn update_trees(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let workspace = state.workspace.as_ref().map(|it| it.owner().clone());

        // The Explorer follows its folder, which a worktree has of its own.
        let explorer = state.explorer().map(|it| it.read(cx));
        let cwd = explorer.and_then(|it| it.cwd().map(PathBuf::from));
        let files = explorer.map_or(0, Explorer::version);
        let pages = state.pages().map_or(0, |it| it.read(cx).version());
        let left_out = explorer.map_or(&[][..], Explorer::left_out);
        if self.shown_cwd != cwd || self.left_out != left_out {
            self.left_out = left_out.to_vec();
            let source = FileExplorerSource::new(state, cx);
            self.file_explorer
                .update(cx, |tree, cx| tree.set_source(Arc::new(source), cx));
            self.shown_cwd = cwd;
            self.loaded.remove(&self.file_explorer.entity_id());
        }
        if self.shown != workspace {
            self.is_archive = false;
            let source = PageSource {
                source: pages_of(self.state.read(cx), cx),
                workspace: workspace.clone(),
                projects: Vec::new(),
            };
            self.pages
                .update(cx, |tree, cx| tree.set_source(Arc::new(source), cx));
            self.loaded.remove(&self.pages.entity_id());
            self.shown = workspace;
            self.show_projects(cx);
        } else if projects_of(self.state.read(cx), cx) != self.shown_projects {
            self.show_projects(cx);
        }
        self.mark_open(cx);

        // A hidden tree is loaded when the user opens it.
        if let Some(tree) = self.open_tree(cx) {
            let now = if tree == self.file_explorer {
                files
            } else {
                pages
            };
            let before = self.loaded.insert(tree.entity_id(), now);
            if before.is_some_and(|before| before != now) {
                tree.update(cx, TreePanel::refresh);
            }
            tree.update(cx, TreePanel::open);
        }
        cx.notify();
    }

    /// Marks the rows of what is in the center, and no row when none leads to it.
    fn mark_open(&self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let page = state.page_in_sight();
        let page = page.map(|(scope, id)| row_of(scope, id));
        let is_overview = state.view == View::Overview && state.tab.is_none();
        let tab = state.active_tab().filter(|it| it.kind == TabKind::File);
        let file = tab.filter(|it| Some(&it.cwd) == self.shown_cwd.as_ref());
        let file = file.map(|it| it.path.clone());
        self.pages.update(cx, |tree, cx| {
            tree.set_home_open(is_overview, cx);
            tree.set_open(page, cx);
        });
        self.file_explorer
            .update(cx, |tree, cx| tree.set_open(file, cx));
    }

    fn on_tree_event(
        &mut self,
        tree: &Entity<TreePanel>,
        event: &TreePanelEvent,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.shown.clone();
        self.state.update(cx, |state, cx| match event {
            TreePanelEvent::OpenHome => state.go_home(cx),
            TreePanelEvent::Used { action, detail } => state.note(action, detail),
            TreePanelEvent::Failed(error) => {
                state.report("Cannot be read", error, cx);
            }
            TreePanelEvent::Open { id, .. } if *tree == self.file_explorer => {
                state.open_file(id.clone(), cx);
            }
            TreePanelEvent::RetrySection => state.retry_projects(cx),
            TreePanelEvent::Open { id, title } => {
                if let Some(workspace) = &workspace {
                    let (scope, id) = page_of(workspace, id);
                    let page = Page {
                        id: id.to_string(),
                        title: title.clone(),
                        icon: None,
                        is_folder: false,
                    };
                    state.open_page(scope, page, cx);
                }
            }
        });
    }

    /// The tree that is in sight.
    fn open_tree(&self, cx: &App) -> Option<Entity<TreePanel>> {
        match self.state.read(cx).shown_panel(cx)? {
            Panel::FileExplorer => Some(self.file_explorer.clone()),
            Panel::Pages => Some(self.pages.clone()),
            Panel::Search | Panel::Changes | Panel::Places | Panel::Workflows => {
                None
            }
        }
    }

    /// Shows the archived projects in place of the others, or the others again.
    pub(crate) fn toggle_archive(&mut self, cx: &mut Context<Self>) {
        self.is_archive = !self.is_archive;
        let state = self.state.read(cx);
        state.note("show archived projects", self.is_archive);
        self.show_projects(cx);
    }

    /// The pages of the projects that the section has now.
    fn show_projects(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let list = state.projects(cx);
        let projects = list.items().iter();
        let projects = projects.filter(|it| it.archived == self.is_archive);
        let source = PageSource {
            source: pages_of(state, cx),
            workspace: self.shown.clone(),
            projects: projects
                .map(|it| (it.id.clone(), it.name.clone()))
                .collect(),
        };
        self.shown_projects = projects_of(state, cx);
        let section = section(&self.state, &cx.entity(), self.is_archive, cx);
        self.pages.update(cx, |tree, cx| {
            tree.set_section(Arc::new(source), section, cx);
        });
    }

    /// Unfolds the project that somebody wants to see, once it is in the list.
    fn unfold_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wanted) = &self.wanted else { return };
        let Some(project) = self.state.read(cx).find_project(wanted, cx) else {
            return;
        };
        let (folder, is_archived) = (folder_of(wanted), project.archived);
        self.wanted = None;
        if self.is_archive != is_archived {
            self.is_archive = is_archived;
            self.show_projects(cx);
        }
        self.pages
            .update(cx, |tree, cx| tree.unfold(&folder, window, cx));
    }

    fn workflows_menu(&self, cx: &Context<Self>) -> SidebarMenu {
        let state = self.state.read(cx);
        let new = SidebarMenuItem::new("New workflow")
            .id("new-workflow")
            .icon(assets::IconName::Plus);
        let menu = SidebarMenu::new().child(action(
            new,
            &self.state,
            WindowState::new_workflow,
        ));
        let Some(workflows) = state.workflows().map(|it| it.read(cx)) else {
            return menu;
        };
        menu.children(placeholder(
            workflows.list(),
            ("retry-workflows", |state, cx| state.retry_workflows(cx)),
            "No workflows in this workspace",
            &self.state,
            cx,
        ))
        .children(workflows.list().items().iter().map(|workflow| {
            let id = workflow.id.clone();
            let is_active = state.view == View::Workflow(id.clone());
            let item = SidebarMenuItem::new(workflow.name.clone())
                .id(SharedString::from(format!("workflow-{id}")))
                .icon(assets::IconName::Workflow);
            let item = action(item, &self.state, move |state, cx| {
                state.open_workflow(id.clone(), cx);
            });
            active(item, is_active, cx)
        }))
    }

    /// What is in the panel. It knows nothing of the others.
    fn content(
        &self,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match panel {
            Panel::FileExplorer => {
                Some(self.file_explorer.clone().into_any_element())
            }
            Panel::Search => self.search.clone().map(IntoElement::into_any_element),
            Panel::Changes => {
                self.changes.clone().map(IntoElement::into_any_element)
            }
            Panel::Places => Some(self.places.clone().into_any_element()),
            Panel::Pages => Some(self.pages.clone().into_any_element()),
            Panel::Workflows => {
                let menu = self.workflows_menu(cx);
                let menu = div()
                    .id("workflows")
                    .size_full()
                    .overflow_y_scroll()
                    .child(menu.render("workflows-menu", window, cx));
                Some(menu.into_any_element())
            }
        }
    }
}

impl Focusable for SidebarPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SidebarPanel {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        ui::built("sidebar");
        let shown = self.state.read(cx).shown_panel(cx);
        let panel = shown.map(|panel| {
            v_flex()
                .id("panel")
                .track_focus(&self.focus)
                .test_support()
                .w(PANEL_WIDTH)
                .h_full()
                .flex_shrink_0()
                .border_r_1()
                .border_color(cx.theme().sidebar_border)
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .font_semibold()
                        .child(rail::title(panel)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .px_3()
                        .pb_2()
                        .children(self.content(panel, window, cx)),
                )
        });
        h_flex()
            .h_full()
            .w(width(shown.is_some()))
            .flex_shrink_0()
            .items_stretch()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .child(rail::rail(&self.state, cx))
            .children(panel)
    }
}

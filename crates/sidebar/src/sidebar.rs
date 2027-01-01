//! The sidebar: the rail with an icon for each panel, and the panel that is open next to it.
//!
//! `WindowState` has what is selected and the data, the panel keeps only the state of the trees and
//! the switch of the archive. Workspaces and threads are not here: they have tabs, and the
//! palette finds the archived threads.

mod items;
mod rail;
mod section;
mod sources;
mod tree_panel;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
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
    assets, div, relative, rems,
};
use lsp_view::PlacesPanel;
use page::{Page, Scope};
use search_view::SearchPanel;
use window::{Panel, View, WindowState};
use workspace::WorkspaceId;

use items::{action, active, placeholder, project_item};
use section::{AddButton, ArchiveToggle, group_with_actions};
use sources::{FileExplorerSource, PageSource};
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
}

/// Who reads the pages, `None` when the window cannot show any.
fn pages_of(state: &WindowState, cx: &App) -> Option<Arc<dyn page::Source>> {
    state.pages().map(|it| it.read(cx).source())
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
                scope: None,
            });
            TreePanel::new("Search pages", source, window, cx).with_home("Overview")
        });

        for tree in [&file_explorer, &pages] {
            cx.subscribe(tree, |this, tree, event, cx| {
                this.on_tree_event(&tree, event, cx);
            })
            .detach();
        }
        cx.observe(&state, |this, _, cx| {
            this.update_trees(cx);
            // The window keeps the sidebar as it was drawn until it is told of a change.
            cx.notify();
        })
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
        };
        panel.update_trees(cx);
        panel
    }

    /// When another workspace is selected, changes the data of the trees and loads the
    /// open one.
    fn update_trees(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let source = pages_of(state, cx);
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
                source,
                scope: workspace.clone().map(Scope::Workspace),
            };
            self.pages
                .update(cx, |tree, cx| tree.set_source(Arc::new(source), cx));
            self.loaded.remove(&self.pages.entity_id());
            self.shown = workspace;
        }

        let is_overview = self.state.read(cx).view == View::Overview;
        self.pages
            .update(cx, |tree, cx| tree.set_home_open(is_overview, cx));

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
            TreePanelEvent::Open { id, title } => {
                if let Some(scope) = workspace.map(Scope::Workspace) {
                    let page = Page {
                        id: id.clone(),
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

    /// The tree of the pages and below it the projects.
    fn pages_and_projects(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let projects = self.state.clone();
        let panel = cx.entity();
        let projects = group_with_actions(
            "Projects",
            self.archive_toggle(cx),
            AddButton {
                id: "new-project",
                tooltip: "New project",
                create: Rc::new(move |window, cx| {
                    // A new item would not be seen in the archive.
                    panel.update(cx, |panel, cx| {
                        panel.is_archive = false;
                        cx.notify();
                    });
                    project_view::new_project(projects.clone(), window, cx);
                }),
            },
            self.projects_menu(cx),
        );
        v_flex()
            .size_full()
            .gap_2()
            .child(div().flex_1().min_h_0().child(self.pages.clone()))
            .child(
                div()
                    .id("projects")
                    .flex_shrink_0()
                    .max_h(relative(0.5))
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(cx.theme().sidebar_border)
                    .child(projects.render("projects-group", window, cx)),
            )
            .into_any_element()
    }

    fn archive_toggle(&self, cx: &Context<Self>) -> ArchiveToggle {
        let panel = cx.entity();
        ArchiveToggle {
            id: "archived-projects",
            is_on: self.is_archive,
            toggle: Rc::new(move |cx| {
                panel.update(cx, |this, cx| {
                    this.is_archive = !this.is_archive;
                    let state = this.state.read(cx);
                    state.note("show archived projects", this.is_archive);
                    cx.notify();
                });
            }),
        }
    }

    /// The projects, only the archived ones when the switch is on.
    fn projects_menu(&self, cx: &Context<Self>) -> SidebarMenu {
        let state = self.state.read(cx);
        let is_archive = self.is_archive;
        let projects = state.projects(cx).filtered(|it| it.archived == is_archive);
        let empty = if is_archive {
            "No archived projects"
        } else {
            "No projects"
        };

        SidebarMenu::new()
            .children(placeholder(
                &projects,
                ("retry-projects", WindowState::retry_projects),
                empty,
                &self.state,
                cx,
            ))
            .children(
                projects
                    .items()
                    .iter()
                    .map(|project| project_item(project, &self.state, cx)),
            )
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
            Panel::Pages => Some(self.pages_and_projects(window, cx)),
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

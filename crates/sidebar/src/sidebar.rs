//! The left panel: the switch of workspaces, the menu, a nested project, the trees and the footer.
//!
//! `WindowState` has what is selected and the data, the panel keeps only the state of the trees and
//! the switch of the archive. Threads are not here: they have tabs in the status bar, and the
//! palette finds the archived ones.

mod items;
mod section;
mod sources;
mod tree_panel;
mod workspaces;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use explorer::Explorer;
use git_view::ChangesPanel;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    sidebar::{
        Sidebar, SidebarFooter, SidebarHeader, SidebarItem, SidebarMenu,
        SidebarMenuItem,
    },
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext, Context, Entity, EntityId,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, assets, div, px,
    relative,
};
use loadable::Loadable;
use lsp_view::PlacesPanel;
use page::{Page, Scope};
use project::ProjectId;
use search_view::SearchPanel;
use thread::Profile;
use window::{Panel, View, WindowState};
use workspace::WorkspaceId;

use items::{action, active, placeholder, project_item, run_item, worktree_item};
use section::{AddButton, ArchiveToggle, Section};
use sources::{FileExplorerSource, PageSource};
use tree_panel::{TreePanel, TreePanelEvent};
pub use workspaces::rename_workspace;

pub const WIDTH: Pixels = px(260.);

/// A list that can be switched to its archived items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum List {
    Projects,
}

pub struct SidebarPanel {
    state: Entity<WindowState>,
    file_explorer: Entity<TreePanel>,
    pages: Entity<TreePanel>,
    project_pages: Entity<TreePanel>,
    /// `None` when the window cannot search.
    search: Option<Entity<SearchPanel>>,
    /// `None` when the window has no git.
    changes: Option<Entity<ChangesPanel>>,
    places: Entity<PlacesPanel>,
    /// The workspace and the project whose data the trees show.
    shown: (Option<WorkspaceId>, Option<ProjectId>),
    /// The folder whose files the Explorer shows.
    shown_cwd: Option<PathBuf>,
    /// What its search leaves out.
    left_out: Vec<String>,
    /// The number of the change of the data that each tree was last loaded after.
    loaded: HashMap<EntityId, usize>,
    /// Which lists show only archived items.
    archived: HashSet<List>,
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
        let mut pages = || {
            cx.new(|cx| {
                let source = Arc::new(PageSource {
                    source: pages_of(state.read(cx), cx),
                    scope: None,
                });
                TreePanel::new("Search pages", source, window, cx)
                    .with_home("Overview")
            })
        };
        let (pages, project_pages) = (pages(), pages());

        for tree in [&file_explorer, &pages, &project_pages] {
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

        let git = state.read(cx).changes().cloned();
        let search = state.read(cx).search().cloned();
        let mut panel = Self {
            search: search.map(|search| {
                let contents = search.contents;
                cx.new(|cx| SearchPanel::new(state.clone(), contents, window, cx))
            }),
            changes: git.map(|git| {
                cx.new(|cx| ChangesPanel::new(state.clone(), git, window, cx))
            }),
            places: cx.new(|cx| PlacesPanel::new(state.clone(), window, cx)),
            shown_cwd: None,
            left_out: Vec::new(),
            loaded: HashMap::new(),
            state,
            file_explorer,
            pages,
            project_pages,
            shown: (None, None),
            archived: HashSet::new(),
        };
        panel.update_trees(cx);
        panel
    }

    /// When another workspace or project is selected, changes the data of the trees and loads the
    /// open one.
    fn update_trees(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let source = pages_of(state, cx);
        let workspace = state.workspace.as_ref().map(|it| it.id.clone());
        let shown = (workspace, state.project.clone());

        // The Explorer follows the selected worktree, not only the workspace.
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
        if self.shown.0 != shown.0 {
            self.archived.clear();
            let source = PageSource {
                source: source.clone(),
                scope: shown.0.clone().map(Scope::Workspace),
            };
            self.pages
                .update(cx, |tree, cx| tree.set_source(Arc::new(source), cx));
            self.loaded.remove(&self.pages.entity_id());
        }
        if self.shown.1 != shown.1 {
            let source = PageSource {
                source,
                scope: shown.1.clone().map(Scope::Project),
            };
            self.project_pages
                .update(cx, |tree, cx| tree.set_source(Arc::new(source), cx));
            self.loaded.remove(&self.project_pages.entity_id());
        }
        self.shown = shown;

        let view = &self.state.read(cx).view;
        let (is_overview, is_project) =
            (*view == View::Overview, *view == View::Project);
        self.pages
            .update(cx, |tree, cx| tree.set_home_open(is_overview, cx));
        self.project_pages
            .update(cx, |tree, cx| tree.set_home_open(is_project, cx));

        // A hidden tree is loaded when the user opens it.
        if let Some((_, tree)) = self.open_tree(cx)
            && self.shown.0.is_some()
        {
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
        let (workspace, project) = self.shown.clone();
        self.state.update(cx, |state, cx| match event {
            TreePanelEvent::OpenHome => state.open_home(cx),
            TreePanelEvent::Used { action, detail } => state.note(action, detail),
            TreePanelEvent::Failed(error) => {
                state.report("Cannot be read", error, cx);
            }
            TreePanelEvent::Open { id, .. } if *tree == self.file_explorer => {
                state.open_file(id.clone(), cx);
            }
            TreePanelEvent::Open { id, title } => {
                let scope = if *tree == self.pages {
                    workspace.map(Scope::Workspace)
                } else {
                    project.map(Scope::Project)
                };
                if let Some(scope) = scope {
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

    /// The title and the tree that is open in place of the menu.
    fn open_tree(&self, cx: &App) -> Option<(&'static str, Entity<TreePanel>)> {
        match self.state.read(cx).shown_panel() {
            Panel::Main
            | Panel::Search
            | Panel::Changes
            | Panel::Places
            | Panel::Workflows
            | Panel::Project => None,
            Panel::FileExplorer => Some(("Explorer", self.file_explorer.clone())),
            Panel::Pages => Some(("Pages", self.pages.clone())),
            Panel::ProjectPages => {
                Some(("Project pages", self.project_pages.clone()))
            }
        }
    }

    /// The selected workspace. A click opens the list of all, in the collapsed panel only the icon
    /// is left.
    fn header(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let state = self.state.read(cx);
        let icon = Icon::new(assets::IconName::FolderGit2)
            .size_4()
            .flex_shrink_0();
        let header = if state.is_sidebar_collapsed {
            SidebarHeader::new().child(icon)
        } else {
            let (name, label) = match (&state.workspace, state.workspaces(cx)) {
                (Some(workspace), _) => {
                    (workspace.name.clone(), workspace.label.clone())
                }
                (None, Loadable::Failed(error)) => {
                    ("Failed".into(), error.to_string())
                }
                (None, Loadable::Loading) => ("Loading…".into(), String::new()),
                (None, Loadable::Ready(_)) => ("No workspace".into(), String::new()),
            };
            SidebarHeader::new()
                .child(icon)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .line_height(relative(1.25))
                        .child(div().truncate().child(name))
                        .child(div().text_xs().truncate().child(label)),
                )
                .child(Icon::new(IconName::ChevronsUpDown).size_4().flex_shrink_0())
        };

        let entity = self.state.clone();
        let switcher = header.dropdown_menu(move |menu, _, cx| {
            workspaces::switcher_menu(menu, &entity, cx)
        });

        // The menu is only as wide as its contents, the column stretches it to the whole width.
        v_flex()
            .id("workspace-switcher")
            .test_support()
            .w_full()
            .child(switcher)
    }

    /// The profile of Claude, a click opens the list of all.
    fn footer(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let state = self.state.read(cx);
        let threads = state.threads()?.read(cx);
        let is_collapsed = state.is_sidebar_collapsed;
        let name = match (threads.profile(), threads.profiles()) {
            (Some(profile), _) => profile_label(profile),
            (None, Loadable::Failed(error)) => error.to_string(),
            (None, Loadable::Loading) => "Loading…".to_string(),
            (None, Loadable::Ready(_)) => "No profile".to_string(),
        };

        let footer = SidebarFooter::new()
            .justify_between()
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(IconName::CircleUser)
                    .when(!is_collapsed, |this| {
                        this.child(div().truncate().child(name))
                    }),
            )
            .when(!is_collapsed, |this| {
                this.child(
                    Icon::new(IconName::ChevronsUpDown).size_4().flex_shrink_0(),
                )
            });

        let entity = self.state.clone();
        let profiles = threads.profiles().items().to_vec();
        let selected = threads.profile().cloned();
        // The footer is at the bottom of the window, so the menu opens upwards.
        let switcher = footer.dropdown_menu_with_anchor(
            Anchor::BottomLeft,
            move |menu, _, _| {
                profiles
                    .iter()
                    .fold(menu.scrollable(true), |menu, profile| {
                        let (state, clicked) = (entity.clone(), profile.clone());
                        menu.item(
                            PopupMenuItem::new(profile_label(profile))
                                .checked(selected.as_ref() == Some(profile))
                                .on_click(move |_, _, cx| {
                                    state.update(cx, |state, cx| {
                                        state.select_profile(clicked.clone(), cx);
                                    });
                                }),
                        )
                    })
            },
        );

        let footer = v_flex().id("profile-switcher").test_support().w_full();
        Some(footer.child(switcher))
    }

    /// The contents for a workspace: tools, pages, workflows and projects.
    fn workspace_sections(&self, cx: &Context<Self>) -> Vec<Section> {
        let mut sections = vec![Section::menu(self.main_menu(cx))];
        if self.state.read(cx).workspace.is_some() {
            let projects = self.state.clone();
            let panel = cx.entity();
            sections.push(Section::group_with_actions(
                "Projects",
                self.archive_toggle("archived-projects", List::Projects, cx),
                AddButton {
                    id: "new-project",
                    tooltip: "New project",
                    create: Rc::new(move |window, cx| {
                        // A new item would not be seen in the archive.
                        hide_archived(&panel, List::Projects, cx);
                        project_view::new_project(projects.clone(), window, cx);
                    }),
                },
                self.projects_menu(cx),
            ));
        }
        sections
    }

    fn archive_toggle(
        &self,
        id: &'static str,
        list: List,
        cx: &Context<Self>,
    ) -> ArchiveToggle {
        let panel = cx.entity();
        ArchiveToggle {
            id,
            is_on: self.archived.contains(&list),
            toggle: Rc::new(move |cx| {
                panel.update(cx, |this, cx| {
                    let is_on = this.archived.insert(list);
                    if !is_on {
                        this.archived.remove(&list);
                    }
                    let state = this.state.read(cx);
                    state.note("show archived", format!("{list:?}, {is_on}"));
                    cx.notify();
                });
            }),
        }
    }

    /// The tools over the code, the pages and the workflows. They are above the groups and have no
    /// title.
    fn main_menu(&self, cx: &Context<Self>) -> SidebarMenu {
        let state = self.state.read(cx);
        let view = &state.view;
        let changes = state.git_status(cx).map_or(0, |git| git.changes.len());
        let is_page = matches!(
            view,
            View::Overview
                | View::Page {
                    scope: Scope::Workspace(_),
                    ..
                }
        );

        let tools: [(&str, Icon, Panel); 5] = [
            ("Explorer", IconName::Folder.into(), Panel::FileExplorer),
            ("Search", IconName::Search.into(), Panel::Search),
            (
                "Changes",
                assets::IconName::GitCompare.into(),
                Panel::Changes,
            ),
            ("Pages", IconName::BookOpen.into(), Panel::Pages),
            (
                "Workflows",
                assets::IconName::Workflow.into(),
                Panel::Workflows,
            ),
        ];
        let tools = tools
            .into_iter()
            .filter(|(.., panel)| state.offers_panel(*panel));
        SidebarMenu::new().children(tools.map(|(label, icon, panel)| {
            let (is_active, count) = match panel {
                Panel::Changes => (false, changes),
                Panel::Pages => (is_page, 0),
                Panel::Workflows => (matches!(view, View::Workflow(_)), 0),
                _ => (false, 0),
            };
            self.panel_item(label, icon, is_active, panel, count)
        }))
    }

    /// An item that puts something else in the panel when it is clicked.
    fn panel_item(
        &self,
        label: &'static str,
        icon: Icon,
        is_active: bool,
        panel: Panel,
        count: usize,
    ) -> SidebarMenuItem {
        let item = SidebarMenuItem::new(label)
            .id(label)
            .icon(icon)
            .active(is_active)
            .suffix(move |_, cx| {
                let color = cx.theme().muted_foreground;
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(color)
                    .when(count > 0, |this| this.child(count.to_string()))
                    .child(
                        Icon::new(IconName::ChevronRight).size_4().text_color(color),
                    )
            });
        action(item, &self.state, move |state, cx| {
            state.open_panel(panel, cx);
        })
    }

    /// The projects, only the archived ones when the switch is on.
    fn projects_menu(&self, cx: &Context<Self>) -> SidebarMenu {
        let state = self.state.read(cx);
        let is_archived = self.archived.contains(&List::Projects);
        let projects = state.projects(cx).filtered(|it| it.archived == is_archived);
        let empty = if is_archived {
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

    /// The contents for the project the user has entered.
    fn project_sections(&self, cx: &Context<Self>) -> Vec<Section> {
        let state = self.state.read(cx);
        let title = state
            .current_project(cx)
            .map_or_else(|| "Project".to_string(), |project| project.name.clone());
        let back = SidebarMenuItem::new(title)
            .id("back")
            .icon(IconName::ChevronLeft);
        let back = action(back, &self.state, WindowState::close_panel);

        let is_page = matches!(
            state.view,
            View::Project
                | View::Page {
                    scope: Scope::Project(_),
                    ..
                }
        );
        let pages = state.offers_pages().then(|| {
            let panel = Panel::ProjectPages;
            self.panel_item("Pages", IconName::BookOpen.into(), is_page, panel, 0)
        });
        let menu = SidebarMenu::new().child(back).children(pages);

        let Some(project) = &state.project else {
            return vec![Section::menu(menu)];
        };
        let mut sections = vec![
            Section::menu(menu),
            Section::group("Worktrees", self.worktrees_menu(project, cx)),
        ];
        if state.offers_workflows() {
            sections.push(Section::group("Runs", self.runs_menu(project, cx)));
        }
        sections
    }

    /// The worktrees of the project, a click opens the main thread in the panel on the right.
    fn worktrees_menu(
        &self,
        project: &ProjectId,
        cx: &Context<Self>,
    ) -> SidebarMenu {
        let state = self.state.read(cx);
        let worktrees = state.worktrees_of(project, cx);
        let menu = SidebarMenu::new().children(placeholder(
            state.worktrees(cx),
            ("retry-worktrees", WindowState::retry_worktrees),
            "No worktrees",
            &self.state,
            cx,
        ));
        if state.worktrees(cx).items().is_empty() {
            return menu;
        }
        if worktrees.is_empty() {
            return menu.child(SidebarMenuItem::new("No worktrees").disable(true));
        }

        menu.children(
            worktrees
                .into_iter()
                .map(|worktree| worktree_item(worktree, &self.state, cx)),
        )
    }

    fn runs_menu(&self, project: &ProjectId, cx: &Context<Self>) -> SidebarMenu {
        let state = self.state.read(cx);
        let runs = state.runs_of(project, cx);
        let Some(all) = state.runs(cx) else {
            return SidebarMenu::new();
        };
        if all.ready().is_some() && runs.is_empty() {
            return SidebarMenu::new()
                .child(SidebarMenuItem::new("No runs").disable(true));
        }
        SidebarMenu::new()
            .children(placeholder(
                all,
                ("retry-runs", |state, cx| state.retry_workflows(cx)),
                "No runs",
                &self.state,
                cx,
            ))
            .children(runs.into_iter().map(|run| run_item(run, &self.state, cx)))
    }

    /// A panel open in place of the menu. `Sidebar` can only have a menu, so the tree has a wrapper
    /// of its own with the same sizes and colours.
    fn panel_view(
        &self,
        title: &'static str,
        content: AnyElement,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.state.clone();
        v_flex()
            .w(WIDTH)
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(div().pt_3().px_3().child(self.header(cx)))
            .child(
                h_flex().px_3().py_2().child(
                    Button::new("back")
                        .ghost()
                        .small()
                        .icon(IconName::ChevronLeft)
                        .label(title)
                        .tooltip("Back")
                        .on_click(move |_, _, cx| {
                            state.update(cx, WindowState::close_panel);
                        }),
                ),
            )
            .child(div().flex_1().min_h_0().px_3().pb_2().child(content))
            .children(
                self.footer(cx)
                    .map(|footer| div().pb_3().px_3().child(footer)),
            )
    }
}

fn hide_archived(panel: &Entity<SidebarPanel>, list: List, cx: &mut App) {
    panel.update(cx, |panel, cx| {
        panel.archived.remove(&list);
        cx.notify();
    });
}

fn profile_label(profile: &Profile) -> String {
    // A folder outside of the home one has its whole path as the name.
    if profile.name.starts_with('/') {
        profile.name.clone()
    } else {
        format!("~/{}", profile.name)
    }
}

impl Render for SidebarPanel {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        ui::built("sidebar");
        let state = self.state.read(cx);
        let (is_collapsed, panel) =
            (state.is_sidebar_collapsed, state.shown_panel());
        if !is_collapsed {
            if let Some((title, tree)) = self.open_tree(cx) {
                return self
                    .panel_view(title, tree.into_any_element(), cx)
                    .into_any_element();
            }
            let tool = match panel {
                Panel::Search => {
                    let panel = self.search.clone();
                    panel.map(|it| ("Search", it.into_any_element()))
                }
                Panel::Changes => {
                    let panel = self.changes.clone();
                    panel.map(|it| ("Changes", it.into_any_element()))
                }
                Panel::Places => {
                    Some(("Places", self.places.clone().into_any_element()))
                }
                _ => None,
            };
            if let Some((title, tool)) = tool {
                return self.panel_view(title, tool, cx).into_any_element();
            }
            if panel == Panel::Workflows {
                let menu = self.workflows_menu(cx);
                let menu = div()
                    .id("workflows")
                    .size_full()
                    .overflow_y_scroll()
                    .child(menu.render("workflows-menu", window, cx));
                return self
                    .panel_view("Workflows", menu.into_any_element(), cx)
                    .into_any_element();
            }
        }

        let is_project = panel == Panel::Project;
        Sidebar::new(if is_project { "project" } else { "sidebar" })
            .collapsed(is_collapsed)
            .w(WIDTH)
            .gap_0()
            .header(self.header(cx))
            .children(if is_project {
                self.project_sections(cx)
            } else {
                self.workspace_sections(cx)
            })
            .when_some(self.footer(cx), Sidebar::footer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use thread::{Profile, ProfileId};

    use super::profile_label;

    #[test]
    fn a_profile_outside_of_the_home_folder_has_its_whole_path() {
        let label = |name: &str| {
            profile_label(&Profile {
                id: ProfileId::new("main"),
                name: name.to_string(),
            })
        };
        assert_eq!(label(".claude"), "~/.claude");
        assert_eq!(label("/opt/claude"), "/opt/claude");
    }
}

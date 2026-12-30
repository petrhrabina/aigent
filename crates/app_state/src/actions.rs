//! What the user does. Each action is written down first, the journal makes the way to an error of
//! them.

use domain::{ProjectId, Result};
use gpui_kit::{Context, Task};
use page::Scope;

use crate::AppState;
use crate::data::{Panel, View};

impl AppState {
    /// Shows a page. That selects its tab too, or the change would not be seen behind a file.
    pub(crate) fn set_view(&mut self, view: View) {
        self.data.view = view;
        self.data.tab = None;
    }

    /// The button "Retry" of an error in the selected tab.
    pub fn retry_tab(&mut self, cx: &mut Context<Self>) {
        self.note("retry", "tab");
        self.load_tab(cx);
        self.changed(cx);
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.data.is_sidebar_collapsed = !self.data.is_sidebar_collapsed;
        self.note("toggle sidebar", self.data.is_sidebar_collapsed);
        self.changed(cx);
    }

    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        self.note("go home", "");
        self.set_view(View::Overview);
        self.data.panel = Panel::Main;
        self.data.project = None;
        self.changed(cx);
    }

    /// Puts something else in the sidebar, such as the tree of files.
    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.note("open panel", format!("{panel:?}"));
        self.data.panel = panel;
        // The main page of the documentation is the overview, but a page that is being read stays.
        let is_reading = match panel {
            Panel::Pages => matches!(
                &self.data.view,
                View::Page {
                    scope: Scope::Workspace(_),
                    ..
                }
            ),
            Panel::ProjectPages => matches!(
                &self.data.view,
                View::Page {
                    scope: Scope::Project(_),
                    ..
                }
            ),
            _ => true,
        };
        if !is_reading {
            self.set_view(self.home());
        }
        // Neither the tree nor a project fits into the collapsed sidebar.
        self.data.is_sidebar_collapsed = false;
        self.changed(cx);
    }

    /// The back button of the sidebar.
    pub fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.note("close panel", format!("{:?}", self.data.panel));
        self.data.panel = match self.data.panel {
            Panel::ProjectPages => Panel::Project,
            _ => Panel::Main,
        };
        if self.data.panel == Panel::Main && self.data.project.take().is_some() {
            self.set_view(View::Overview);
        }
        self.changed(cx);
    }

    /// The first page of where the user is now.
    fn home(&self) -> View {
        match self.data.project {
            Some(_) => View::Project,
            None => View::Overview,
        }
    }

    pub fn open_home(&mut self, cx: &mut Context<Self>) {
        self.note("open overview", "");
        self.set_view(self.home());
        self.changed(cx);
    }

    pub fn open_problems(&mut self, cx: &mut Context<Self>) {
        self.note("open problems", "");
        self.set_view(View::Problems);
        self.changed(cx);
    }

    // Projects

    pub fn open_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.note("open project", &project);
        self.enter_project(project, cx);
    }

    /// Sets the project and its page at once: the history would keep a place "a project with the overview
    /// of the workspace", which does not exist.
    pub(crate) fn enter_project(
        &mut self,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) {
        self.data.panel = Panel::Project;
        self.set_view(View::Project);
        self.data.is_sidebar_collapsed = false;
        self.data.project = Some(project);
        self.changed(cx);
    }

    /// An action that makes no sense without a selected workspace, profile or project.
    pub(crate) fn nothing_selected<T: Clone + Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Task<Result<T>> {
        self.change(
            "Nothing is selected",
            "check_selection",
            String::new(),
            |_| Err(domain::BackendError::refused("Choose a workspace first")),
            |_, _, _| {},
            cx,
        )
    }
}

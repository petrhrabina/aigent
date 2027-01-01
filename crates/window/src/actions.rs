//! What the user does. Each action is written down first, the journal makes the way to an error of
//! them.

use gpui_kit::Context;
use project::ProjectId;

use crate::data::{Panel, View};
use crate::{Error, WindowState};

impl WindowState {
    /// Shows a page in the workspace in sight.
    pub(crate) fn set_view(&mut self, view: View) {
        self.data.set_view(view);
    }

    /// The button "Retry" of an error in the selected tab.
    pub fn retry_tab(&mut self, cx: &mut Context<Self>) {
        self.note("retry", "tab");
        self.load_tab(cx);
        self.changed(cx);
    }

    /// Shows the panel of the sidebar or hides it.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.data.is_sidebar_collapsed = !self.data.is_sidebar_collapsed;
        self.note("toggle sidebar", self.data.is_sidebar_collapsed);
        self.changed(cx);
    }

    /// Shows the overview of the workspace and leaves the project.
    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        self.note("go home", "");
        self.set_view(View::Overview);
        self.data.project = None;
        self.changed(cx);
    }

    /// Shows a panel in the sidebar, such as the tree of files. The center stays as it is.
    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.note("open panel", format!("{panel:?}"));
        self.show_panel(panel, true, cx);
    }

    /// A click on an icon of the rail: shows its panel, and hides the one that is shown already.
    pub fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.note("toggle panel", format!("{panel:?}"));
        let is_shown = self.shown_panel(cx) == Some(panel);
        self.show_panel(panel, !is_shown, cx);
    }

    fn show_panel(&mut self, panel: Panel, is_shown: bool, cx: &mut Context<Self>) {
        self.data.panel = panel;
        self.data.is_sidebar_collapsed = !is_shown;
        self.changed(cx);
    }

    /// Shows the page of problems.
    pub fn open_problems(&mut self, cx: &mut Context<Self>) {
        self.note("open problems", "");
        self.set_view(View::Problems);
        self.changed(cx);
    }

    // Projects

    /// Enters a project.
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
        self.set_view(View::Project);
        self.data.project = Some(project);
        self.changed(cx);
    }

    /// Tells the user that an action makes no sense without a workspace.
    pub(crate) fn nothing_selected(&mut self, cx: &mut Context<Self>) {
        let error = Error::NothingSelected;
        tracing::warn!(
            error = &error as &dyn std::error::Error,
            "nothing is selected"
        );
        self.report("Nothing is selected", &error, cx);
    }
}

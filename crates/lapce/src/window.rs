use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use agent_ui::AgentPanelData;
use app_types::{
    alert::AlertButton,
    workspace::{ShowThread, project_folder},
};

pub use app_types::window::{TabsInfo, WindowInfo};
pub use common::WindowCommonData;
use floem::{
    ViewId,
    peniko::kurbo::{Point, Size},
    reactive::{Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    window::{Window, WindowId},
};

use crate::{
    app::{AppCommand, state::of_tab},
    command::{InternalCommand, WindowCommand},
    config::LapceConfig,
    db::{LapceDb, LapceDbExt},
    focus_target::FocusTarget,
    id::WindowTabId,
    keypress::EventRef,
    listener::Listener,
    window_tab::WindowTabData,
    workspace::LapceWorkspace,
};
use workbench::projects::{OpenProject, ProjectsData};

/// `WindowData` is the application model for a top-level window.
///
/// A top-level window can be independently moved around and
/// resized using your window manager. Normally Lapce has only one
/// top-level window, but new ones can be created using the "New Window"
/// command.
///
/// Each window has its own collection of "window tabs" (again, there is
/// normally only one window tab), size, position etc.
#[derive(Clone)]
pub struct WindowData {
    pub window_id: WindowId,
    pub scope: Scope,
    /// The set of tabs within the window. These tabs are high-level
    /// constructs for workspaces, in particular they are not **editor tabs**.
    pub window_tabs: RwSignal<im::Vector<(RwSignal<usize>, Rc<WindowTabData>)>>,
    pub num_window_tabs: Memo<usize>,
    /// The index of the active window tab.
    pub active: RwSignal<usize>,
    pub app_command: Listener<AppCommand>,
    pub position: RwSignal<Point>,
    pub root_view_id: RwSignal<ViewId>,
    pub window_scale: RwSignal<f64>,
    pub config: RwSignal<Arc<LapceConfig>>,
    pub ime_enabled: RwSignal<bool>,
    pub common: Rc<WindowCommonData>,
    /// Whether the window has the focus of the system.
    pub(crate) focused: RwSignal<bool>,
    pub(crate) projects: ProjectsData,
}

/// What an alert does when the user agrees.
type Agreed = Rc<dyn Fn()>;

impl WindowData {
    /// Ends the proxies of the window's tabs, with their plugins, terminals and file watchers.
    pub(crate) fn shutdown_proxies(&self) {
        for (_, tab) in self.window_tabs.get_untracked() {
            tab.shutdown();
        }
    }

    pub fn new(
        window_id: WindowId,
        app_view_id: RwSignal<ViewId>,
        info: WindowInfo,
        window_scale: RwSignal<f64>,
        extra_plugin_paths: Arc<Vec<PathBuf>>,
        app_command: Listener<AppCommand>,
        projects: ProjectsData,
    ) -> Self {
        let cx = Scope::new();
        let config =
            LapceConfig::load(&LapceWorkspace::default(), &[], &extra_plugin_paths);
        let config = cx.create_rw_signal(Arc::new(config));
        let root_view_id = cx.create_rw_signal(ViewId::new());

        let window_tabs = cx.create_rw_signal(im::Vector::new());
        let num_window_tabs =
            cx.create_memo(move |_| window_tabs.with(|tabs| tabs.len()));
        let active = info.tabs.active_tab;
        let window_command = Listener::new_empty(cx);
        let ime_allowed = cx.create_rw_signal(false);
        let window_maximized = cx.create_rw_signal(false);
        let size = cx.create_rw_signal(Size::ZERO);
        let layout_size = cx.create_memo(move |_| {
            let scale = window_scale.get();
            let size = size.get();
            Size::new(size.width / scale, size.height / scale)
        });
        let window_tab_header_height = cx.create_rw_signal(0.0);
        let cursor_blink_timer = cx.create_rw_signal(None);
        let hide_cursor = cx.create_rw_signal(false);

        let common = Rc::new(WindowCommonData {
            window_command,
            window_scale,
            size,
            layout_size,
            num_window_tabs,
            window_maximized,
            window_tab_header_height,
            ime_allowed,
            cursor_blink_timer,
            hide_cursor,
            app_view_id,
            extra_plugin_paths,
        });

        // Only the project that is shown runs from the start: a proxy, plugins and maybe an agent
        // for each of the others would cost a lot. They are in the list and start when shown.
        for path in info.tabs.workspaces.iter().filter_map(|w| w.path.as_ref()) {
            projects.add(path);
        }
        let shown = info.tabs.workspaces.get(active);
        let shown = shown.or(info.tabs.workspaces.last()).cloned();

        let active = cx.create_rw_signal(0);
        let position = cx.create_rw_signal(info.pos);

        let window_data = Self {
            window_id,
            scope: cx,
            window_tabs,
            num_window_tabs,
            active,
            position,
            root_view_id,
            window_scale,
            app_command,
            config,
            ime_enabled: cx.create_rw_signal(false),
            common,
            focused: cx.create_rw_signal(true),
            projects,
        };
        let first = window_data.new_tab(shown.unwrap_or_default());
        window_tabs.update(|tabs| tabs.push_back(first));

        {
            let window_data = window_data.clone();
            window_data.common.window_command.listen(move |cmd| {
                window_data.run_window_command(cmd);
            });
        }

        {
            cx.create_effect(move |_| {
                let active = active.get();
                let tab = window_tabs
                    .with(|tabs| tabs.get(active).map(|(_, tab)| tab.clone()));
                if let Some(tab) = tab {
                    tab.common
                        .internal_command
                        .send(InternalCommand::ResetBlinkCursor);
                }
            });

            let focused = window_data.focused;
            cx.create_effect(move |_| {
                let (active, focused) = (active.get(), focused.get());
                let tabs = window_tabs.get();
                for (at, (_, tab)) in tabs.iter().enumerate() {
                    let is_active = at == active.min(tabs.len() - 1);
                    let in_front = is_active && focused;
                    if tab.in_front.get_untracked() != in_front {
                        tab.in_front.set(in_front);
                    }
                }
            });
        }

        window_data
    }

    /// A window tab for `workspace`, which the projects know of.
    fn new_tab(
        &self,
        workspace: LapceWorkspace,
    ) -> (RwSignal<usize>, Rc<WindowTabData>) {
        let path = workspace.path.as_deref().map(project_folder);
        let tab = Rc::new(WindowTabData::new(
            self.scope,
            Arc::new(workspace),
            self.common.clone(),
            self.projects.clone(),
        ));
        if let Some(path) = path {
            self.projects.opened(OpenProject {
                tab: tab.window_tab_id,
                path,
                window: self.window_id,
                window_command: self.common.window_command,
                agent: tab.agent.clone(),
            });
        }
        (self.scope.create_rw_signal(0), tab)
    }

    /// Shows the project at `path`: its tab in this window or in another one, or a new tab, which
    /// takes the place of an active one without a folder.
    fn show_project(&self, path: &Path, then: ShowThread) {
        let path = project_folder(path);
        let tabs = self.projects.tabs_of(&path);
        let here = tabs.iter().find(|of| of.window == self.window_id);
        if let Some(open) = here {
            let window_tabs = self.window_tabs.get_untracked();
            let at = window_tabs
                .iter()
                .position(|(_, tab)| tab.window_tab_id == open.tab);
            if let Some(at) = at {
                self.active.set(at);
                window_tabs[at].1.show_thread(then);
            }
            return;
        }
        if let Some(open) = tabs.first() {
            // Two agents of one thread would write into one history.
            Window::from(open.window).focus();
            let command = WindowCommand::ShowProject { path, then };
            open.window_command.send(command);
            return;
        }
        let is_missing = !path.is_dir();
        self.projects.set_missing(&path, is_missing);
        if is_missing {
            if let Some(tab) = self.active_window_tab() {
                let message = format!("The folder {} is not there.", path.display());
                tab.common.show_error("Projects", message);
            }
            return;
        }
        let workspace = LapceWorkspace {
            path: Some(path),
            last_open: 0,
        };
        save_as_recent(&workspace);
        let is_empty = self
            .active_window_tab()
            .is_some_and(|tab| tab.workspace.path.is_none());
        if is_empty {
            self.replace_active(workspace);
        } else {
            let tab = self.new_tab(workspace);
            self.window_tabs.update(|tabs| tabs.push_back(tab));
            let last = self.window_tabs.with_untracked(|tabs| tabs.len() - 1);
            self.active.set(last);
        }
        if let Some(tab) = self.active_window_tab() {
            tab.show_thread(then);
        }
    }

    /// Puts a tab for `workspace` in the place of the active one, which ends.
    fn replace_active(&self, workspace: LapceWorkspace) {
        let active = self.active.get_untracked();
        let tabs = self.window_tabs.get_untracked();
        let Some(active) = tabs.len().checked_sub(1).map(|last| last.min(active))
        else {
            let tab = self.new_tab(workspace);
            return self.window_tabs.update(|tabs| tabs.push_back(tab));
        };
        let old = &tabs[active].1;
        if let Err(err) = LapceDb::global().insert_window_tab(old.clone()) {
            tracing::warn!(
                "the state of a workspace that is left could not be saved: {err:#}"
            );
        }
        old.shutdown();
        let tab = self.new_tab(workspace);
        self.window_tabs.update(|tabs| {
            tabs.set(active, tab);
        });
    }

    /// Closes the window tab. The last one of a window becomes one without a folder.
    fn close_tab(&self, tab: WindowTabId) {
        let tabs = self.window_tabs.get_untracked();
        let Some(index) = tabs.iter().position(|(_, of)| of.window_tab_id == tab)
        else {
            return;
        };
        if tabs.len() < 2 {
            self.replace_active(LapceWorkspace::default());
            return;
        }
        let closed = tabs[index].1.clone();
        closed.shutdown();
        self.window_tabs.update(|tabs| {
            tabs.remove(index);
        });
        if let Err(err) = LapceDb::global().save_window_tab(closed) {
            tracing::error!("the state of a closed workspace is not saved: {err:#}");
        }
        let active = self.active.get_untracked();
        let last = tabs.len() - 2;
        if active > index {
            self.active.set(active - 1);
        } else if active > last {
            self.active.set(last);
        }
    }

    /// Does `end`, which ends the agents of `panels`. When some of them do something the user is
    /// asked before, with `question` and `button`.
    fn end_agents(
        &self,
        panels: &[AgentPanelData],
        question: &str,
        button: &str,
        end: Agreed,
    ) {
        let working: usize = panels.iter().map(AgentPanelData::working).sum();
        let Some(tab) = self.active_window_tab().filter(|_| working > 0) else {
            return end();
        };
        let agents = match working {
            1 => "An agent still works or waits for you. It would be stopped."
                .to_string(),
            many => format!(
                "{many} agents still work or wait for you. They would be stopped."
            ),
        };
        let asked = tab.alert_data.active;
        let agree = AlertButton {
            text: button.to_string(),
            action: Rc::new(move || {
                asked.set(false);
                end();
            }),
        };
        tab.show_alert(question.to_string(), agents, vec![agree]);
    }

    /// Closes the window tabs of the project at `path`, in whichever window, and takes it off the
    /// list if it is to be `forgotten`. Asks before if an agent works there.
    fn end_project(&self, path: &Path, forgotten: bool) {
        let path = project_folder(path);
        let open = self.projects.tabs_of(&path);
        let panels: Vec<_> = open.iter().map(|of| of.agent.panel.clone()).collect();
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy();
        let (question, button) = match forgotten {
            true => (format!("Remove {name} from Projects?"), "Remove"),
            false => (format!("Close {name}?"), "Close"),
        };
        let this = self.clone();
        let end = move || {
            if forgotten {
                this.projects.forget(&path);
            }
            for open in &open {
                let command = WindowCommand::CloseWorkspaceTab {
                    index: None,
                    tab: Some(open.tab),
                };
                open.window_command.send(command);
            }
        };
        self.end_agents(&panels, &question, button, Rc::new(end));
    }

    pub fn reload_config(&self) {
        let config = LapceConfig::load(
            &LapceWorkspace::default(),
            &[],
            &self.common.extra_plugin_paths,
        );
        self.config.set(Arc::new(config));
        let window_tabs = self.window_tabs.get_untracked();
        for (_, window_tab) in window_tabs {
            window_tab.reload_config();
        }
    }

    pub fn run_window_command(&self, cmd: WindowCommand) {
        tracing::debug!(target: "aigent::action", "{}", cmd.told());
        match cmd {
            WindowCommand::SetWorkspace { workspace } => {
                save_as_recent(&workspace);
                self.replace_active(workspace);
            }
            WindowCommand::ShowProject { path, then } => {
                self.show_project(&path, then);
            }
            WindowCommand::CloseProject { path } => self.end_project(&path, false),
            WindowCommand::RemoveProject { path } => self.end_project(&path, true),
            WindowCommand::NewWorkspaceTab { workspace, end } => {
                save_as_recent(&workspace);
                let window_tab = self.new_tab(workspace);
                let active = self.active.get_untracked();
                let active = self
                    .window_tabs
                    .try_update(|tabs| {
                        let index = if end {
                            tabs.len()
                        } else {
                            tabs.len().min(active + 1)
                        };
                        tabs.insert(index, window_tab);
                        index
                    })
                    .unwrap();
                self.active.set(active);
            }
            // One the user has agreed to close.
            WindowCommand::CloseWorkspaceTab { tab: Some(tab), .. } => {
                self.close_tab(tab);
            }
            WindowCommand::CloseWorkspaceTab { index, tab: None } => {
                let index = index.unwrap_or(self.active.get_untracked());
                let tabs = self.window_tabs.get_untracked();
                if tabs.len() < 2 {
                    return;
                }
                if let Some((_, tab)) = tabs.get(index) {
                    let name = tab.workspace.display();
                    let name = name.unwrap_or_else(|| "New Tab".to_string());
                    let (this, id) = (self.clone(), tab.window_tab_id);
                    self.end_agents(
                        std::slice::from_ref(&tab.agent.panel),
                        &format!("Close {name}?"),
                        "Close",
                        Rc::new(move || {
                            this.close_tab(id);
                            this.app_command.send(AppCommand::SaveApp);
                        }),
                    );
                }
            }
            WindowCommand::NextWorkspaceTab => {
                let active = self.active.get_untracked();
                let tabs_len = self.window_tabs.with_untracked(|tabs| tabs.len());
                if tabs_len > 1 {
                    let active = if active >= tabs_len - 1 {
                        0
                    } else {
                        active + 1
                    };
                    self.active.set(active);
                }
            }
            WindowCommand::PreviousWorkspaceTab => {
                let active = self.active.get_untracked();
                let tabs_len = self.window_tabs.with_untracked(|tabs| tabs.len());
                if tabs_len > 1 {
                    let active = if active == 0 {
                        tabs_len - 1
                    } else {
                        active - 1
                    };
                    self.active.set(active);
                }
            }
            WindowCommand::NewWindow => {
                self.app_command
                    .send(AppCommand::NewWindow { folder: None });
            }
            WindowCommand::CloseWindow => {
                self.app_command
                    .send(AppCommand::CloseWindow(self.window_id));
            }
        }
        self.app_command.send(AppCommand::SaveApp);
    }

    /// Sends an input method's event to the active window tab.
    pub fn ime(&self, event: &floem::event::ImeEvent) {
        let active = self.active.get_untracked();
        let window_tab = self.window_tabs.with_untracked(|window_tabs| {
            window_tabs
                .get(active)
                .or_else(|| window_tabs.last())
                .cloned()
        });
        if let Some((_, window_tab)) = window_tab {
            window_tab.ime(event);
        }
    }

    pub fn key_down<'a>(&self, event: impl Into<EventRef<'a>> + Copy) -> bool {
        let active = self.active.get_untracked();
        let window_tab = self.window_tabs.with_untracked(|window_tabs| {
            window_tabs
                .get(active)
                .or_else(|| window_tabs.last())
                .cloned()
        });
        if let Some((_, window_tab)) = window_tab {
            window_tab.key_down(event)
        } else {
            false
        }
    }

    /// The window for the journal of errors. Call it where nothing is tracked.
    pub(crate) fn state(&self) -> serde_json::Value {
        let info = self.info();
        let tabs = self.window_tabs.get();
        let tabs = tabs.iter().map(|(_, tab)| of_tab(tab));
        serde_json::json!({
            "id": format!("{:?}", self.window_id),
            "size": info.size,
            "position": info.pos,
            "has_focus": self.focused.get(),
            "active_tab": info.tabs.active_tab,
            "tabs": tabs.collect::<Vec<_>>(),
        })
    }

    pub fn info(&self) -> WindowInfo {
        let workspaces: Vec<LapceWorkspace> = self
            .window_tabs
            .get_untracked()
            .iter()
            .map(|(_, t)| (*t.workspace).clone())
            .collect();
        WindowInfo {
            size: self.common.size.get_untracked(),
            pos: self.position.get_untracked(),
            maximised: false,
            tabs: TabsInfo {
                active_tab: self.active.get_untracked(),
                workspaces,
            },
        }
    }

    /// The view the active window tab sends keys to, tracked.
    pub fn focus_target_view(&self) -> Option<ViewId> {
        let window_tabs = self.window_tabs.get();
        let active = self.active.get().min(window_tabs.len().saturating_sub(1));
        window_tabs.get(active)?.1.focus_target_view()
    }

    /// The active window tab's [`WindowTabData::focus_state_target`], tracked.
    pub fn focus_state_target(&self) -> Option<FocusTarget> {
        let window_tabs = self.window_tabs.get();
        let active = self.active.get().min(window_tabs.len().saturating_sub(1));
        window_tabs.get(active)?.1.focus_state_target()
    }

    pub fn active_window_tab(&self) -> Option<Rc<WindowTabData>> {
        let window_tabs = self.window_tabs.get_untracked();
        let active = self
            .active
            .get_untracked()
            .min(window_tabs.len().saturating_sub(1));
        window_tabs.get(active).map(|(_, tab)| tab.clone())
    }

    pub(crate) fn move_tab(&self, tab: WindowTabId, to_index: usize) {
        let from_index = self.window_tabs.with_untracked(|tabs| {
            tabs.iter().position(|(_, t)| t.window_tab_id == tab)
        });
        let Some(from_index) = from_index else {
            return;
        };
        if from_index == to_index {
            return;
        }

        let to_index = if from_index < to_index {
            to_index - 1
        } else {
            to_index
        };
        self.window_tabs.update(|tabs| {
            let tab = tabs.remove(from_index);
            tabs.insert(to_index, tab);
        });
        self.active.set(to_index);
    }
}

/// Makes `workspace` the one that was used last, if it has a folder.
fn save_as_recent(workspace: &LapceWorkspace) {
    if let Err(err) = LapceDb::global().update_recent_workspace(workspace) {
        tracing::error!("the recent workspaces are not saved: {err:#}");
    }
}

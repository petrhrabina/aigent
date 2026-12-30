//! The tabs and the splits of the terminals, by the dock of the kit. Each workspace has a dock of its
//! own, which stays while another workspace is shown.
//!
//! Which terminals there are says the state, the dock follows it. How they stand says the dock, and the
//! state keeps it for the next start.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockAreaState, DockEvent, DockLayout, DockPlacement,
    DockSkin, InsertTarget, NodeId, PanelId, PanelInfo, PanelState, PanelStyle,
    panel_handle,
};
use gpui_kit::component::{Placement, Sizable, v_flex};
use gpui_kit::{
    App, AppContext, Axis, Context, Entity, IntoElement, ParentElement, Render,
    Styled, Subscription, Window, px,
};
use terminal::{Id, Layout, Place, Terminals};
use ui::message;
use window::WindowState;
use workspace::WorkspaceId;

use crate::{NewTerminal, TerminalView};

struct Dock {
    area: Entity<DockArea>,
    /// The terminal the user was in last, a new one goes next to it.
    last: Option<Id>,
    _skin: Rc<DockSkin>,
    _changes: Subscription,
}

impl Dock {
    /// The terminals from the left and from the top.
    fn views(&self, cx: &App) -> Vec<Entity<TerminalView>> {
        let area = self.area.read(cx);
        let Some(tree) = area.layout(DockPlacement::Center) else {
            return Vec::new();
        };
        let panels = tree.panels().filter_map(|id| area.panel(id));
        // There are no other panels in it.
        panels.filter_map(|it| it.view().downcast().ok()).collect()
    }

    fn view(&self, id: Id, cx: &App) -> Option<Entity<TerminalView>> {
        let mut views = self.views(cx).into_iter();
        views.find(|view| view.read(cx).id() == id)
    }

    fn has_focus(&self, window: &Window, cx: &App) -> bool {
        let views = self.views(cx);
        views
            .iter()
            .any(|view| view.read(cx).focus.contains_focused(window, cx))
    }

    /// The group of tabs in which the terminal is.
    fn group(&self, view: &Entity<TerminalView>, cx: &App) -> Option<NodeId> {
        let tree = self.area.read(cx).layout(DockPlacement::Center)?;
        tree.find_panel_node(panel_id(view))
    }
}

fn panel_id(view: &Entity<TerminalView>) -> PanelId {
    PanelId::from(view.entity_id())
}

pub struct TerminalPanels {
    state: Entity<WindowState>,
    /// `None` when the window has no shells.
    terminals: Option<Entity<Terminals>>,
    docks: HashMap<WorkspaceId, Dock>,
}

impl TerminalPanels {
    pub fn new(
        state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        let terminals = state.read(cx).terminals().cloned();
        if let Some(terminals) = &terminals {
            cx.observe_in(terminals, window, |this, _, window, cx| {
                this.follow(window, cx);
                cx.notify();
            })
            .detach();
        }
        Self {
            state,
            terminals,
            docks: HashMap::new(),
        }
    }

    // What the user asks for

    /// Opens a new shell, in a tab, or in a split at that side of the one the user is in.
    pub fn open(
        &mut self,
        side: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let beside = self.state.read(cx).selected_terminal(cx);
        let opened = self.state.update(cx, |state, cx| {
            // A split goes on in the same folder.
            let folder = side.and(beside).and_then(|id| {
                let open = state.terminals()?.read(cx).find(id)?;
                Some(open.terminal.read(cx).folder())
            });
            state.open_terminal(folder, cx)
        });
        let Some(opened) = opened else {
            return;
        };
        self.follow(window, cx);
        if let (Some(side), Some(beside), Some(dock)) =
            (side, beside, self.shown(cx))
            && let (Some(view), Some(other)) =
                (dock.view(opened, cx), dock.view(beside, cx))
            && let Some(node) = dock.group(&other, cx)
        {
            dock.area.clone().update(cx, |area, cx| {
                area.split_at(node, panel_id(&view), side, window, cx);
            });
        }
        self.focus(window, cx);
    }

    /// Goes to the next terminal, or to the previous one, over all the groups.
    pub fn step(
        &mut self,
        is_next: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.state.read(cx).selected_terminal(cx);
        let Some(dock) = self.shown(cx) else {
            return;
        };
        let views = dock.views(cx);
        let index = views
            .iter()
            .position(|view| Some(view.read(cx).id()) == current);
        let Some(index) = index else {
            return;
        };
        let step = if is_next { 1 } else { views.len() - 1 };
        let next = views[(index + step) % views.len()].clone();
        self.show(&next, window, cx);
    }

    /// Goes to the terminal the user was in last.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(window, cx);
        let last = self.state.read(cx).selected_terminal(cx);
        let view = last.and_then(|id| self.shown(cx)?.view(id, cx));
        if let Some(view) = view {
            self.show(&view, window, cx);
        }
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.docks.values().any(|dock| dock.has_focus(window, cx))
    }

    fn show(
        &self,
        view: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dock) = self.shown(cx) {
            dock.area.clone().update(cx, |area, cx| {
                area.select_panel(panel_id(view), window, cx);
            });
        }
        view.update(cx, |view, cx| view.come_to(window, cx));
    }

    // The docks

    fn shown(&self, cx: &App) -> Option<&Dock> {
        let workspace = self.state.read(cx).workspace.as_ref()?;
        self.docks.get(&workspace.id)
    }

    /// Puts the docks in step with the terminals of the state.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminals) = self.terminals.clone() else {
            return;
        };
        for (workspace, dock) in &self.docks {
            for view in dock.views(cx) {
                if terminals.read(cx).find(view.read(cx).id()).is_none() {
                    tracing::debug!(%workspace, "a terminal leaves the panel");
                    dock.area.clone().update(cx, |area, cx| {
                        area.remove_panel(view, window, cx);
                    });
                }
            }
        }
        let state = self.state.read(cx);
        if let Some(workspaces) = state.workspaces(cx).ready() {
            self.docks
                .retain(|id, _| workspaces.iter().any(|it| it.id == *id));
        }

        let is_open = state.is_bottom_open && state.offers_terminals();
        let shown = state
            .workspace
            .as_ref()
            .map(|it| (it.id.clone(), it.cwd.clone()));
        let Some((workspace, cwd)) = shown.filter(|_| is_open) else {
            return;
        };
        if !self.docks.contains_key(&workspace) {
            let dock = Self::dock(&terminals, &workspace, window, cx);
            self.docks.insert(workspace.clone(), dock);
            self.restore(&terminals, &workspace, cwd, window, cx);
        }
        self.add_new(&terminals, &workspace, window, cx);
        let last = self.state.read(cx).selected_terminal(cx);
        if let Some(dock) = self.docks.get_mut(&workspace) {
            dock.last = last;
        }
    }

    fn dock(
        terminals: &Entity<Terminals>,
        workspace: &WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Dock {
        let (area, skin) = DockSkin::dock_area("terminals", None, window, cx);
        skin.set_panel_style(PanelStyle::TabBar, cx);
        skin.set_toggle_button_visible(false, cx);
        let (terminals, workspace) = (terminals.clone(), workspace.clone());
        let changes = cx.subscribe(&area, move |_, area, event, cx| {
            if !matches!(event, DockEvent::LayoutChanged) {
                return;
            }
            match serde_json::to_value(area.read(cx).dump(cx)) {
                Ok(panels) => terminals.update(cx, |terminals, cx| {
                    terminals.set_panels(&workspace, panels, cx);
                }),
                Err(error) => {
                    tracing::error!("the terminals will not come back: {error}");
                }
            }
        });
        Dock {
            area,
            last: None,
            _skin: skin,
            _changes: changes,
        }
    }

    /// Opens the terminals of the last start as they stood, with new shells in the same folders.
    fn restore(
        &mut self,
        terminals: &Entity<Terminals>,
        workspace: &WorkspaceId,
        cwd: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = terminals.read(cx).saved(workspace).cloned();
        let Some(Layout { panels, folders }) = saved else {
            return;
        };
        let panels = match serde_json::from_value::<DockAreaState>(panels) {
            Ok(state) => state.center,
            Err(error) => {
                tracing::warn!("the saved terminals cannot be read: {error}");
                return;
            }
        };
        let mut restoring = Restoring {
            state: self.state.clone(),
            terminals: terminals.clone(),
            workspace: workspace.clone(),
            cwd,
            folders,
        };
        let layout = restoring.layout(&panels, window, cx);
        if let (Some(layout), Some(dock)) = (layout, self.docks.get(workspace)) {
            dock.area.clone().update(cx, |area, cx| {
                area.set_center(layout, window, cx);
            });
        }
    }

    /// Adds the terminals that are not in the dock yet, next to the one the user was in.
    fn add_new(
        &mut self,
        terminals: &Entity<Terminals>,
        workspace: &WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dock) = self.docks.get(workspace) else {
            return;
        };
        let views = dock.views(cx);
        let new: Vec<_> = terminals
            .read(cx)
            .of(workspace)
            .filter(|it| views.iter().all(|view| view.read(cx).id() != it.id))
            .map(|it| (it.id, it.terminal.clone()))
            .collect();
        for (id, terminal) in new {
            // The new tab hides the one with the focus, which would then be nowhere.
            let had_focus = dock.has_focus(window, cx);
            let (state, terminals) = (self.state.clone(), terminals.clone());
            let view = cx.new(|cx| {
                TerminalView::new(state, terminals, id, terminal, window, cx)
            });
            let last = dock.last.and_then(|id| dock.view(id, cx));
            let group = last.and_then(|last| dock.group(&last, cx));
            dock.area.clone().update(cx, |area, cx| {
                let center = DockPlacement::Center;
                area.add_panel_view(
                    panel_handle(view.clone()),
                    center,
                    None,
                    window,
                    cx,
                );
                if let Some(node) = group {
                    let target = InsertTarget::Tabs {
                        node,
                        ix: None,
                        activate: true,
                    };
                    area.move_panel(panel_id(&view), target, window, cx);
                }
                area.select_panel(panel_id(&view), window, cx);
            });
            if had_focus {
                view.update(cx, |view, cx| view.come_to(window, cx));
            }
        }
    }
}

/// Makes the layout of the kit from a saved one.
struct Restoring {
    state: Entity<WindowState>,
    terminals: Entity<Terminals>,
    workspace: WorkspaceId,
    /// Its main folder.
    cwd: PathBuf,
    folders: BTreeMap<String, PathBuf>,
}

impl Restoring {
    /// `None` when nothing of it comes back, as of a group that had only tasks.
    fn layout(
        &mut self,
        saved: &PanelState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<DockLayout> {
        match &saved.info {
            PanelInfo::Stack { sizes, .. } => {
                let mut split = match saved.info.axis() {
                    Some(Axis::Vertical) => DockLayout::v_split(),
                    _ => DockLayout::h_split(),
                };
                let mut is_empty = true;
                for (index, child) in saved.children.iter().enumerate() {
                    if let Some(child) = self.layout(child, window, cx) {
                        let size = sizes.get(index).copied();
                        split = split.child(child, size.filter(|it| *it > px(0.)));
                        is_empty = false;
                    }
                }
                (!is_empty).then_some(split)
            }
            PanelInfo::Tabs { active_index } => {
                let mut tabs = DockLayout::tabs();
                let (mut count, mut active) = (0, 0);
                for (index, child) in saved.children.iter().enumerate() {
                    if let Some(panel) = self.panel(child, window, cx) {
                        if index <= *active_index {
                            active = count;
                        }
                        tabs = tabs.panel_view(panel, cx);
                        count += 1;
                    }
                }
                (count > 0).then(|| tabs.active_index(active))
            }
            PanelInfo::Panel(_) => {
                let panel = self.panel(saved, window, cx)?;
                Some(DockLayout::tabs().panel_view(panel, cx))
            }
        }
    }

    fn panel(
        &mut self,
        saved: &PanelState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<dyn BasePanelView>> {
        let PanelInfo::Panel(id) = &saved.info else {
            return None;
        };
        let folder = self.folders.remove(id.as_str()?)?;
        let place = Place {
            workspace: self.workspace.clone(),
            cwd: self.cwd.clone(),
            folder,
        };
        let (id, terminal) = self.terminals.update(cx, |terminals, cx| {
            let id = terminals.open(place, None, cx);
            Some((id, terminals.find(id)?.terminal.clone()))
        })?;
        let (state, terminals) = (self.state.clone(), self.terminals.clone());
        let view = cx
            .new(|cx| TerminalView::new(state, terminals, id, terminal, window, cx));
        Some(panel_handle(view))
    }
}

impl Render for TerminalPanels {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dock = self.shown(cx).filter(|dock| !dock.views(cx).is_empty());
        if let Some(dock) = dock {
            return dock.area.clone().into_any_element();
        }
        v_flex()
            .size_full()
            .items_start()
            .gap_3()
            .p_4()
            .child(message("No terminal is open.", cx))
            .child(
                Button::new("first-terminal")
                    .outline()
                    .small()
                    .icon(IconName::Plus)
                    .label("New Terminal")
                    .tooltip("Open a shell in the folder of the workspace")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(NewTerminal), cx);
                    }),
            )
            .into_any_element()
    }
}

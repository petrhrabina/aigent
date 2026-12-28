use std::{path::PathBuf, rc::Rc};

pub use app_types::panel::{
    AgentColumn, PanelInfo, PanelOrder, PanelSection, PanelSize, default_panel_order,
};
use floem::{
    kurbo::Size,
    reactive::{Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
};

use super::{
    columns::{
        AGENT_MIN_WIDTH, AgentPlace, CENTRE_MIN_WIDTH, Columns, SIDE_MIN_WIDTH,
    },
    kind::PanelKind,
    position::{PanelContainerPosition, PanelPosition},
    style::PanelStyle,
};
use app_types::{focus::Focus, panel::LAYOUT_VERSION};
use common::CommonData;
use db::LapceDb;

#[derive(Clone)]
pub struct PanelData {
    pub panels: RwSignal<PanelOrder>,
    pub styles: RwSignal<im::HashMap<PanelPosition, PanelStyle>>,
    pub size: RwSignal<PanelSize>,
    /// The agent's column as the user set it.
    pub agent: RwSignal<AgentColumn>,
    /// Whether the agent takes the place of the centre. It ends when the centre is used, see
    /// `WindowTabData::uncover_centre_when_used`, and is not stored.
    pub agent_maximized: RwSignal<bool>,
    /// The widths the columns are shown with.
    pub columns: Memo<Columns>,
    pub available_size: Memo<Size>,
    pub sections: RwSignal<im::HashMap<PanelSection, RwSignal<bool>>>,
    /// The files collapsed in the problem panel, by section.
    pub problem_collapsed: RwSignal<im::HashSet<(PanelSection, PathBuf)>>,
    pub common: Rc<CommonData>,
}

impl PanelData {
    pub(crate) fn new(
        cx: Scope,
        panels: PanelOrder,
        info: PanelInfo,
        available_size: Memo<Size>,
        common: Rc<CommonData>,
    ) -> Self {
        let styles = cx.create_rw_signal(info.styles);
        let size = cx.create_rw_signal(info.size);
        let agent = cx.create_rw_signal(info.agent);
        let agent_maximized = cx.create_rw_signal(false);
        let focus = common.focus;
        let workbench_size = common.workbench_size;
        let columns = cx.create_memo(move |_| {
            let shown = |first: PanelPosition| {
                styles.with(|styles| {
                    [first, first.peer()].iter().any(|position| {
                        styles.get(position).is_some_and(|style| style.shown)
                    })
                })
            };
            let size = size.get();
            Columns::fit(
                workbench_size.get().width,
                shown(PanelPosition::LeftTop).then_some(size.left),
                agent.get(),
                agent_maximized.get(),
                focus.get() == Focus::Agent,
                shown(PanelPosition::RightTop).then_some(size.right),
            )
        });
        let sections = info
            .sections
            .into_iter()
            .map(|(key, value)| (key, cx.create_rw_signal(value)))
            .collect();

        Self {
            panels: cx.create_rw_signal(panels),
            styles,
            size,
            agent,
            agent_maximized,
            columns,
            available_size,
            sections: cx.create_rw_signal(sections),
            problem_collapsed: cx.create_rw_signal(im::HashSet::new()),
            common,
        }
    }

    pub(crate) fn panel_info(&self) -> PanelInfo {
        PanelInfo {
            version: LAYOUT_VERSION,
            styles: self.styles.get_untracked(),
            size: self.size.get_untracked(),
            agent: self.agent.get_untracked(),
            sections: self
                .sections
                .get_untracked()
                .into_iter()
                .map(|(key, value)| (key, value.get_untracked()))
                .collect(),
        }
    }

    /// Whether the agent's column is on screen, in its place or in the centre's.
    pub(crate) fn is_agent_visible(&self) -> bool {
        self.columns.get_untracked().agent != AgentPlace::Hidden
    }

    pub(crate) fn show_agent(&self) {
        self.agent.update(|agent| agent.shown = true);
    }

    pub(crate) fn hide_agent(&self) {
        self.agent_maximized.set(false);
        self.agent.update(|agent| agent.shown = false);
    }

    /// Gives the centre its place back from a maximized agent.
    pub(crate) fn uncover_centre(&self) {
        if self.agent_maximized.get_untracked() {
            self.agent_maximized.set(false);
        }
    }

    /// Sets the width of the agent's column, as far as the columns beside it leave it.
    pub(crate) fn resize_agent(&self, width: f64) {
        let columns = self.columns.get_untracked();
        let available = self.common.workbench_size.get_untracked().width;
        let most = available
            - CENTRE_MIN_WIDTH
            - columns.left.unwrap_or(0.0)
            - columns.right.unwrap_or(0.0);
        let width = width.min(most).max(AGENT_MIN_WIDTH);
        if self.agent.with_untracked(|agent| agent.width != width) {
            self.agent.update(|agent| agent.width = width);
        }
    }

    /// Sets the width of the left or right panels. The other side gives way when it has to, and
    /// so does the agent's column, down to its least width.
    pub(crate) fn resize_side(&self, side: PanelContainerPosition, width: f64) {
        let agent = match self.columns.get_untracked().agent {
            AgentPlace::Column(_) => AGENT_MIN_WIDTH,
            AgentPlace::Hidden | AgentPlace::Centre => 0.0,
        };
        let space = self.common.workbench_size.get_untracked().width
            - CENTRE_MIN_WIDTH
            - agent;
        let other_shown = self.is_container_shown(
            &match side {
                PanelContainerPosition::Left => PanelContainerPosition::Right,
                _ => PanelContainerPosition::Left,
            },
            false,
        );
        let other_least = if other_shown { SIDE_MIN_WIDTH } else { 0.0 };
        let width = width.min(space - other_least).max(SIDE_MIN_WIDTH);
        let mut size = self.size.get_untracked();
        let (own, other) = match side {
            PanelContainerPosition::Left => (&mut size.left, &mut size.right),
            _ => (&mut size.right, &mut size.left),
        };
        *own = width;
        if other_shown {
            *other = other.min(space - width).max(SIDE_MIN_WIDTH);
        }
        if self.size.with_untracked(|current| *current != size) {
            self.size.set(size);
        }
    }

    pub fn is_container_shown(
        &self,
        position: &PanelContainerPosition,
        tracked: bool,
    ) -> bool {
        self.is_position_shown(&position.first(), tracked)
            || self.is_position_shown(&position.second(), tracked)
    }

    pub(crate) fn is_position_empty(
        &self,
        position: &PanelPosition,
        tracked: bool,
    ) -> bool {
        if tracked {
            self.panels
                .with(|panels| panels.get(position).map(|p| p.is_empty()))
                .unwrap_or(true)
        } else {
            self.panels
                .with_untracked(|panels| panels.get(position).map(|p| p.is_empty()))
                .unwrap_or(true)
        }
    }

    pub(crate) fn is_position_shown(
        &self,
        position: &PanelPosition,
        tracked: bool,
    ) -> bool {
        let styles = if tracked {
            self.styles.get()
        } else {
            self.styles.get_untracked()
        };
        styles.get(position).map(|s| s.shown).unwrap_or(false)
    }

    pub fn panel_position(
        &self,
        kind: &PanelKind,
    ) -> Option<(usize, PanelPosition)> {
        self.panels
            .with_untracked(|panels| panel_position(panels, kind))
    }

    pub fn is_panel_visible(&self, kind: &PanelKind) -> bool {
        self.is_panel_shown(kind, false)
    }

    /// Whether `kind` is the selected panel of a shown position.
    pub(crate) fn is_panel_shown(&self, kind: &PanelKind, tracked: bool) -> bool {
        let position = |panels: &PanelOrder| panel_position(panels, kind);
        let Some((index, position)) = (if tracked {
            self.panels.with(position)
        } else {
            self.panels.with_untracked(position)
        }) else {
            return false;
        };
        let shown = |styles: &im::HashMap<PanelPosition, PanelStyle>| {
            styles
                .get(&position)
                .is_some_and(|style| style.shown && style.active == index)
        };
        if tracked {
            self.styles.with(shown)
        } else {
            self.styles.with_untracked(shown)
        }
    }

    pub fn show_panel(&self, kind: &PanelKind) {
        if let Some((index, position)) = self.panel_position(kind) {
            self.styles.update(|styles| {
                if let Some(style) = styles.get_mut(&position) {
                    style.shown = true;
                    style.active = index;
                }
            });
        }
    }

    pub fn hide_panel(&self, kind: &PanelKind) {
        if let Some((_, position)) = self.panel_position(kind)
            && let Some((active_panel, _)) =
                self.active_panel_at_position(&position, false)
            && &active_panel == kind
        {
            self.set_shown(&position, false);
            let peer_position = position.peer();
            if let Some(order) = self
                .panels
                .with_untracked(|panels| panels.get(&peer_position).cloned())
                && order.is_empty()
            {
                self.set_shown(&peer_position, false);
            }
        }
    }

    /// Get the active panel kind at that position, if any.  
    /// `tracked` decides whether it should track the signal or not.
    pub fn active_panel_at_position(
        &self,
        position: &PanelPosition,
        tracked: bool,
    ) -> Option<(PanelKind, bool)> {
        let style = if tracked {
            self.styles.with(|styles| styles.get(position).cloned())?
        } else {
            self.styles
                .with_untracked(|styles| styles.get(position).cloned())?
        };
        let order = if tracked {
            self.panels.with(|panels| panels.get(position).cloned())?
        } else {
            self.panels
                .with_untracked(|panels| panels.get(position).cloned())?
        };
        order
            .get(style.active)
            .cloned()
            .or_else(|| order.last().cloned())
            .map(|p| (p, style.shown))
    }

    pub(crate) fn set_shown(&self, position: &PanelPosition, shown: bool) {
        self.styles.update(|styles| {
            if let Some(style) = styles.get_mut(position) {
                style.shown = shown;
            }
        });
    }

    pub(crate) fn toggle_active_maximize(&self) {
        let focus = self.common.focus.get_untracked();
        if let Focus::Panel(kind) = focus
            && let Some((_, pos)) = self.panel_position(&kind)
            && pos.is_bottom()
        {
            self.toggle_bottom_maximize();
        }
    }

    pub(crate) fn toggle_maximize(&self, kind: &PanelKind) {
        if let Some((_, p)) = self.panel_position(kind)
            && p.is_bottom()
        {
            self.toggle_bottom_maximize();
        }
    }

    pub(crate) fn toggle_bottom_maximize(&self) {
        let maximized = !self.panel_bottom_maximized(false);
        self.styles.update(|styles| {
            if let Some(style) = styles.get_mut(&PanelPosition::BottomLeft) {
                style.maximized = maximized;
            }
            if let Some(style) = styles.get_mut(&PanelPosition::BottomRight) {
                style.maximized = maximized;
            }
        });
    }

    pub fn panel_bottom_maximized(&self, tracked: bool) -> bool {
        let styles = if tracked {
            self.styles.get()
        } else {
            self.styles.get_untracked()
        };
        styles
            .get(&PanelPosition::BottomLeft)
            .map(|p| p.maximized)
            .unwrap_or(false)
            || styles
                .get(&PanelPosition::BottomRight)
                .map(|p| p.maximized)
                .unwrap_or(false)
    }

    pub fn toggle_container_visual(&self, position: &PanelContainerPosition) {
        if position.is_bottom() {
            // It is a part of the centre.
            self.uncover_centre();
        }
        let is_hidden = !self.is_container_shown(position, false);
        if is_hidden {
            self.styles.update(|styles| {
                let style = styles.entry(position.first()).or_default();
                style.shown = true;
                let style = styles.entry(position.second()).or_default();
                style.shown = true;
            });
        } else {
            if let Some((kind, _)) =
                self.active_panel_at_position(&position.second(), false)
            {
                self.hide_panel(&kind);
            }
            if let Some((kind, _)) =
                self.active_panel_at_position(&position.first(), false)
            {
                self.hide_panel(&kind);
            }
            self.styles.update(|styles| {
                let style = styles.entry(position.first()).or_default();
                style.shown = false;
                let style = styles.entry(position.second()).or_default();
                style.shown = false;
            });
        }
    }

    pub(crate) fn move_panel_to_position(
        &self,
        kind: PanelKind,
        position: &PanelPosition,
    ) {
        let current_position = self.panel_position(&kind);
        if current_position.as_ref().map(|(_, pos)| pos) == Some(position) {
            return;
        }

        let mut new_index_at_old_position = None;
        let index = self
            .panels
            .try_update(|panels| {
                if let Some((index, current_position)) = current_position
                    && let Some(panels) = panels.get_mut(&current_position)
                {
                    panels.remove(index);

                    let max_index = panels.len().saturating_sub(1);
                    if index > max_index {
                        new_index_at_old_position = Some(max_index);
                    }
                }
                let panels = panels.entry(*position).or_default();
                panels.push_back(kind);
                panels.len() - 1
            })
            .unwrap();
        self.styles.update(|styles| {
            if let Some((_, current_position)) = current_position
                && let Some(new_index) = new_index_at_old_position
            {
                let style = styles.entry(current_position).or_default();
                style.active = new_index;
            }

            let style = styles.entry(*position).or_default();
            style.active = index;
            style.shown = true;
        });

        let db = LapceDb::global();
        db.save_panel_orders(self.panels.get_untracked());
    }

    pub(crate) fn section_open(&self, section: PanelSection) -> RwSignal<bool> {
        let open = self
            .sections
            .with_untracked(|sections| sections.get(&section).cloned());
        if let Some(open) = open {
            return open;
        }

        let open = self.common.scope.create_rw_signal(true);
        self.sections.update(|sections| {
            sections.insert(section, open);
        });
        open
    }
}

pub fn panel_position(
    order: &PanelOrder,
    kind: &PanelKind,
) -> Option<(usize, PanelPosition)> {
    for (pos, panels) in order.iter() {
        let index = panels.iter().position(|k| k == kind);
        if let Some(index) = index {
            return Some((index, *pos));
        }
    }
    None
}

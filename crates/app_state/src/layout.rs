//! What of the window is the same after the next start: its place, the sizes of its panels, which of
//! them are open, the workspace, the worktree of the tools, the thread and the terminals.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;
use std::time::Duration;

use domain::Backend;
use gpui_kit::{AppContext, Context, Task};
use serde::{Deserialize, Serialize};

use crate::data::{Data, Panel, PanelSizes, WindowPlace};
use crate::{AppState, observe, update};

/// The key in the state of the window that the backend keeps.
const KEY: &str = "layout";

/// The pause after a change before it is saved. Dragging the edge of the window changes it with each
/// pixel.
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// A field that an older version did not save has its default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// `None` until the window was moved or resized.
    pub place: Option<WindowPlace>,
    /// The id of the last used workspace.
    pub(crate) workspace: Option<String>,
    /// The folder of the worktree that the tools work over, `None` is the main one.
    pub(crate) root: Option<PathBuf>,
    /// The id of the thread in the panel.
    pub(crate) thread: Option<String>,
    pub(crate) panel: Panel,
    pub(crate) is_sidebar_collapsed: bool,
    pub(crate) is_bottom_open: bool,
    pub(crate) sizes: PanelSizes,
    /// By the id of the workspace.
    pub(crate) terminals: BTreeMap<String, terminal::Layout>,
}

impl Layout {
    /// Reads the saved layout, so it belongs to a background thread. One that cannot be read is
    /// written down and the default one is used.
    pub fn load(backend: &dyn Backend) -> Self {
        let saved = observe(backend, "ui_state", KEY, false, |it| it.ui_state(KEY));
        let Ok(Some(saved)) = saved else {
            // There is none yet, or `observe` has written down why.
            return Self::default();
        };
        serde_json::from_value(saved).unwrap_or_else(|error| {
            tracing::warn!(
                error = &error as &dyn Error,
                "the saved layout of the window is broken, the default one is used"
            );
            Self::default()
        })
    }
}

impl Data {
    /// The state at the start.
    pub(crate) fn restored(layout: &Layout) -> Self {
        Self {
            last_workspace: layout.workspace.clone(),
            last_thread: layout.thread.clone(),
            wanted_root: layout.root.clone(),
            panel: layout.panel,
            is_sidebar_collapsed: layout.is_sidebar_collapsed,
            is_bottom_open: layout.is_bottom_open,
            panel_sizes: layout.sizes,
            place: layout.place.clone(),
            ..Self::default()
        }
    }

    fn layout(&self, terminals: BTreeMap<String, terminal::Layout>) -> Layout {
        Layout {
            place: self.place.clone(),
            workspace: self.last_workspace.clone(),
            thread: self.last_thread.clone(),
            root: self.root_folder(),
            panel: match self.panel {
                // Neither a project is open after a start nor a list of places.
                Panel::Project | Panel::ProjectPages | Panel::Places => Panel::Main,
                panel => panel,
            },
            is_sidebar_collapsed: self.is_sidebar_collapsed,
            is_bottom_open: self.is_bottom_open,
            sizes: self.panel_sizes,
            terminals,
        }
    }
}

impl AppState {
    /// The window was moved or resized. It draws itself, so nobody is told.
    pub fn set_place(&mut self, place: WindowPlace, cx: &mut Context<Self>) {
        self.data.place = Some(place);
        self.keep_layout(cx);
    }

    /// The user has dragged the edge of a panel. The panels have their sizes themselves, here they
    /// are for the next start.
    pub fn set_panel_sizes(&mut self, sizes: PanelSizes, cx: &mut Context<Self>) {
        self.data.panel_sizes = sizes;
        self.keep_layout(cx);
    }

    /// Saves the layout after a pause, if it is another than the last one.
    pub(crate) fn keep_layout(&mut self, cx: &mut Context<Self>) {
        let terminals = match &self.terminals {
            Some(terminals) => terminals.read(cx).layouts(cx),
            // They come back once there are terminals again.
            None => self.kept_layout.terminals.clone(),
        };
        let layout = self.data.layout(terminals);
        if layout == self.kept_layout {
            return;
        }
        self.kept_layout = layout;
        // A new change takes the place of the one that waits.
        self.saving_layout = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            update(&this, cx, |this, cx| this.save_layout(cx).detach());
        }));
    }

    /// Saves at once what waits for its pause, for the end of the application.
    pub fn save_layout(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if self.saving_layout.take().is_none() {
            return Task::ready(());
        }
        let (backend, layout) = (self.backend.clone(), self.kept_layout.clone());
        cx.background_spawn(async move {
            let saved = serde_json::to_value(layout).map_err(|error| {
                domain::BackendError::failed("The layout cannot be written", error)
            });
            // `observe` writes a failure down. For the user it is not worth a notification.
            if observe(backend.as_ref(), "set_ui_state", KEY, true, |it| {
                it.set_ui_state(KEY, &saved?)
            })
            .is_ok()
            {
                tracing::debug!("the layout of the window is saved");
            }
        })
    }
}

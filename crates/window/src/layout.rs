//! What of the window is the same after the next start: its place, the sizes of its panels, which of
//! them are open, the last workspace, and of each one the worktree of the tools, the thread and the
//! terminals.

use std::collections::BTreeMap;
use std::time::Duration;

use diagnostics::Call;
use gpui_kit::{AppContext, Context, Task};
use serde::{Deserialize, Serialize};

use crate::data::{Data, Desk, Left, Panel, PanelSizes, WindowPlace};
use crate::{Error, Store, WindowState, update};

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
    /// By the id of the workspace.
    pub(crate) left: BTreeMap<String, Left>,
    /// What an older version has saved, which was so only of the last used workspace.
    #[serde(flatten, skip_serializing)]
    pub(crate) left_last: Left,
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
    pub fn load(store: &dyn Store) -> Self {
        let kept = Call::new("window", "layout", "").observe(|| {
            let kept = store.layout();
            if let Err(error @ Error::Broken(_)) = &kept {
                tracing::warn!(
                    error = error as &dyn std::error::Error,
                    "the saved layout of the window is not used, the default one is"
                );
                return Ok(None);
            }
            kept
        });
        // `observe` has written down why there is none.
        kept.ok().flatten().unwrap_or_default()
    }
}

impl Data {
    /// The state at the start.
    pub(crate) fn restored(layout: &Layout) -> Self {
        let mut left = layout.left.clone();
        if let Some(last) = &layout.workspace
            && layout.left_last != Left::default()
        {
            let of_last = left.entry(last.clone());
            of_last.or_insert_with(|| layout.left_last.clone());
        }
        Self {
            desk: Desk {
                panel: layout.panel,
                ..Desk::default()
            },
            left,
            last_workspace: layout.workspace.clone(),
            is_sidebar_collapsed: layout.is_sidebar_collapsed,
            is_bottom_open: layout.is_bottom_open,
            panel_sizes: layout.sizes,
            place: layout.place.clone(),
            ..Self::default()
        }
    }

    fn layout(&self, terminals: BTreeMap<String, terminal::Layout>) -> Layout {
        let mut left = self.left.clone();
        left.extend(self.desks().filter_map(|desk| {
            let id = desk.workspace.as_ref()?.id.to_string();
            let (thread, root) = (desk.last_thread.clone(), desk.root_folder());
            Some((id, Left { thread, root }))
        }));
        // Most have neither.
        left.retain(|_, it| *it != Left::default());
        Layout {
            place: self.place.clone(),
            workspace: self.last_workspace.clone(),
            left,
            left_last: Left::default(),
            // Neither a project is open after a start nor a list of places.
            panel: self.panel.of_new(),
            is_sidebar_collapsed: self.is_sidebar_collapsed,
            is_bottom_open: self.is_bottom_open,
            sizes: self.panel_sizes,
            terminals,
        }
    }
}

impl WindowState {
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
        let (store, layout) = (self.store.clone(), self.kept_layout.clone());
        cx.background_spawn(async move {
            let call = Call {
                is_quiet: true,
                ..Call::new("window", "keep_layout", "")
            };
            // `observe` writes a failure down. For the user it is not worth a notification.
            if call.observe(|| store.keep_layout(&layout)).is_ok() {
                tracing::debug!("the layout of the window is saved");
            }
        })
    }
}

//! How the views change the state of the workflows.

use gpui_kit::{App, Context, Entity};
use window::WindowState;
use workflow::Workflows;

/// Changes the workflows, which are there while one is in sight.
pub(crate) fn change<R>(
    state: &Entity<WindowState>,
    cx: &mut App,
    change: impl FnOnce(&mut Workflows, &mut Context<Workflows>) -> R,
) -> Option<R> {
    let workflows = state.read(cx).workflows().cloned()?;
    Some(workflows.update(cx, change))
}

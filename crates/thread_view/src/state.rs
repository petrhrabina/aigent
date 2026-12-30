//! How the views change the threads.

use gpui_kit::{App, Context, Entity};
use thread::Threads;
use window::WindowState;

/// Changes the threads, which are there while one is in sight.
pub(crate) fn change<R>(
    state: &Entity<WindowState>,
    cx: &mut App,
    change: impl FnOnce(&mut Threads, &mut Context<Threads>) -> R,
) -> Option<R> {
    let threads = state.read(cx).threads().cloned()?;
    Some(threads.update(cx, change))
}

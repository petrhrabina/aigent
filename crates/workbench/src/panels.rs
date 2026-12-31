//! The panels that know nothing of the window, joined to it. Each is made here, is given the values that it
//! needs when the window changes, and what the user has done in it becomes a call of [`WindowState`].

use git_view::ChangesPanel;
use gpui_kit::{AnyView, App, AppContext, Context, Entity, EventEmitter, Window};
use window::WindowState;

use crate::Workbench;

/// The panel of the changes, `None` when the window has no git.
pub(crate) fn changes(
    state: &Entity<WindowState>,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Option<AnyView> {
    let changes = state.read(cx).changes()?.clone();
    let panel = cx.new(|cx| ChangesPanel::new(changes, window, cx));
    follow(state, &panel, cx, |state, panel, cx| {
        let unsaved = state.read(cx).unsaved(cx);
        panel.update(cx, |it, cx| it.set_unsaved(unsaved, cx));
    });
    hear(state, &panel, cx, |state, event, cx| match event {
        git_view::Event::FileClicked(path) => state.open_diff(path.clone(), cx),
        git_view::Event::AllFilesClicked => state.open_all_diffs(cx),
        git_view::Event::ThrowAwayClicked(changes) => {
            state.ask_to_throw_away(changes.clone(), cx);
        }
    });
    Some(panel.into())
}

/// Gives the panel its values now and after each change of the window. The panel draws itself again only
/// when they are others.
fn follow<P: 'static>(
    state: &Entity<WindowState>,
    panel: &Entity<P>,
    cx: &mut Context<Workbench>,
    give: impl Fn(&Entity<WindowState>, &Entity<P>, &mut App) + 'static,
) {
    give(state, panel, cx);
    let panel = panel.clone();
    cx.observe(state, move |_, state, cx| give(&state, &panel, cx))
        .detach();
}

/// Has the window do what follows from an event of the panel.
fn hear<P: EventEmitter<E>, E: 'static>(
    state: &Entity<WindowState>,
    panel: &Entity<P>,
    cx: &mut Context<Workbench>,
    act: impl Fn(&mut WindowState, &E, &mut Context<WindowState>) + 'static,
) {
    let state = state.clone();
    cx.subscribe(panel, move |_, _, event, cx| {
        state.update(cx, |state, cx| act(state, event, cx));
    })
    .detach();
}

//! The page of a document in Markdown.

use app_state::{AppState, Loadable, Slot, View};
use gpui_kit::component::text::TextView;
use gpui_kit::*;
use ui::{failed, loading};

pub fn page(state: &Entity<AppState>, cx: &App) -> AnyElement {
    let data = state.read(cx);
    let content = match &data.page {
        Loadable::Loading => loading(cx),
        Loadable::Failed(error) => {
            let state = state.clone();
            failed("retry-page", error, move |_, _, cx| {
                state.update(cx, |state, cx| state.retry(Slot::Page, cx));
            })
        }
        Loadable::Ready(text) => {
            let id = match &data.view {
                View::Page { scope, id, .. } => format!("{scope:?} {id}"),
                _ => String::new(),
            };
            TextView::markdown(SharedString::from(id), text.clone())
                .selectable(true)
                .into_any_element()
        }
    };
    div()
        .id("page")
        .size_full()
        .overflow_y_scroll()
        .child(content)
        .into_any_element()
}

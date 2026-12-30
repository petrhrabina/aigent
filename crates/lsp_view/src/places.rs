//! The places in the code that a language server has named, such as the references to a name.

use gpui_kit::component::{
    IndexPath,
    list::{List, ListState},
    v_flex,
};
use gpui_kit::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, ScrollStrategy,
    Styled, Window, div,
};
use lsp::{Found, Places};
use ui::{Matches, message};
use window::WindowState;

/// The list of places with their lines, by files.
pub struct PlacesPanel {
    places: Entity<Places>,
    list: Entity<ListState<Matches>>,
    /// The number of the places that are in the list.
    version: usize,
}

impl PlacesPanel {
    /// Over the places of the state. A click goes to one.
    pub fn new(
        state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let places = state.read(cx).places().clone();
        cx.observe_in(&places, window, |this, places, window, cx| {
            let version = places.read(cx).found().version;
            cx.notify();
            if this.version == version {
                return;
            }
            this.version = version;
            this.list.update(cx, |list, cx| {
                list.delegate_mut().unfold();
                list.delegate_mut().update_rows(cx);
                list.set_selected_index(None, window, cx);
                let first = IndexPath::default();
                list.scroll_to_item(first, ScrollStrategy::Top, window, cx);
                cx.notify();
            });
        })
        .detach();
        let read = places.clone();
        let rows = Matches::new(
            "place",
            move |cx| &read.read(cx).found().files,
            move |chosen, cx| {
                state.update(cx, |state, cx| state.open_place(chosen.at, cx));
            },
        );
        Self {
            places,
            list: cx.new(|cx| ListState::new(rows, window, cx)),
            version: 0,
        }
    }
}

/// What is above the list.
fn summary(places: &Found) -> String {
    let title = &places.title;
    if title.is_empty() {
        return "Find All References of a name in a file fills this list."
            .to_string();
    }
    if let Some(error) = &places.error {
        return format!("{title}: {error}");
    }
    if places.is_loading {
        return format!("{title}: searching…");
    }
    let files = match places.files.len() {
        0 => return format!("{title}: none"),
        1 => "1 file".to_string(),
        files => format!("{files} files"),
    };
    let first = if places.has_more { "the first " } else { "" };
    format!("{title}: {first}{} in {files}", places.count)
}

impl Render for PlacesPanel {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let places = self.places.read(cx).found();
        let list = (!places.files.is_empty()).then(|| {
            let list = List::new(&self.list).size_full();
            div().flex_1().min_h_0().child(list)
        });
        v_flex()
            .size_full()
            .gap_2()
            .child(message(summary(places), cx))
            .children(list)
    }
}

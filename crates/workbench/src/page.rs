//! The open page in the center.

use std::sync::Arc;

use app_state::{AppState, Loadable, Slot, View};
use domain::{PageContent, PageScope};
use gpui_kit::{
    AnyElement, App, AppContext, Entity, IntoElement, Subscription, Window,
};
use page_view::{LinkClicked, PageView};
use ui::{failed, loading};

/// The view of the page that was open last.
#[derive(Default)]
pub(crate) struct OpenPage {
    shown: Option<Shown>,
}

struct Shown {
    scope: PageScope,
    id: String,
    content: Arc<PageContent>,
    view: Entity<PageView>,
    _links: Subscription,
}

impl OpenPage {
    /// Is called with each change of the state. The same page keeps its view, with the place and all that the
    /// user has opened in it.
    pub(crate) fn follow(
        &mut self,
        state: &Entity<AppState>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let data = state.read(cx);
        let (View::Page { scope, id, .. }, Loadable::Ready(content)) =
            (&data.view, &data.page)
        else {
            return;
        };
        let (scope, id, content) = (scope.clone(), id.clone(), content.clone());
        let same = self
            .shown
            .as_mut()
            .filter(|it| it.scope == scope && it.id == id);
        if let Some(shown) = same {
            if !Arc::ptr_eq(&shown.content, &content) {
                shown
                    .view
                    .update(cx, |view, cx| view.show(&content, window, cx));
                shown.content = content;
            }
            return;
        }

        ui::forget_old_pictures(cx);
        let view = cx.new(|cx| {
            let mut view = PageView::default();
            view.show(&content, window, cx);
            view
        });
        let state = state.clone();
        let links = cx.subscribe(&view, move |_, link: &LinkClicked, cx| {
            state.update(cx, |state, cx| state.open_link(&link.0, cx));
        });
        self.shown = Some(Shown {
            scope,
            id,
            content,
            view,
            _links: links,
        });
    }

    pub(crate) fn draw(&self, state: &Entity<AppState>, cx: &App) -> AnyElement {
        match &state.read(cx).page {
            Loadable::Loading => loading(cx),
            Loadable::Failed(error) => {
                let state = state.clone();
                failed("retry-page", error, move |_, _, cx| {
                    state.update(cx, |state, cx| state.retry(Slot::Page, cx));
                })
            }
            Loadable::Ready(_) => match &self.shown {
                Some(shown) => shown.view.clone().into_any_element(),
                // It follows with the change of the state that is just being told.
                None => loading(cx),
            },
        }
    }
}

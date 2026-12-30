//! The open page in the center.

use loadable::Loadable;
use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, AppContext, Entity, IntoElement, Subscription, Window,
};
use page::{Content, Scope};
use page_view::{LinkClicked, PageView};
use ui::{failed, loading};
use window::{View, WindowState};

/// The view of the page that was open last.
#[derive(Default)]
pub(crate) struct OpenPage {
    shown: Option<Shown>,
}

struct Shown {
    scope: Scope,
    id: String,
    content: Arc<Content>,
    view: Entity<PageView>,
    _links: Subscription,
}

impl OpenPage {
    /// Is called with each change of the state. The same page keeps its view, with the place and all that the
    /// user has opened in it.
    pub(crate) fn follow(
        &mut self,
        state: &Entity<WindowState>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let data = state.read(cx);
        let (View::Page { scope, id, .. }, Some(Loadable::Ready(content))) =
            (&data.view, data.page(cx))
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

    pub(crate) fn draw(&self, state: &Entity<WindowState>, cx: &App) -> AnyElement {
        match state.read(cx).page(cx) {
            None | Some(Loadable::Loading) => loading(cx),
            Some(Loadable::Failed(error)) => {
                let pages = state.read(cx).pages().cloned();
                failed("retry-page", error, move |_, _, cx| {
                    if let Some(pages) = &pages {
                        pages.update(cx, page::Pages::retry);
                    }
                })
            }
            Some(Loadable::Ready(_)) => match &self.shown {
                Some(shown) => shown.view.clone().into_any_element(),
                // It follows with the change of the state that is just being told.
                None => loading(cx),
            },
        }
    }
}

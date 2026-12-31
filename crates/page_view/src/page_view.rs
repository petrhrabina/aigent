//! A page in the window. It takes the page as data and keeps what has not changed: the place in a
//! table, a selected text and opened details stay when the page comes anew.

mod parts;
mod rows;
mod table;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{StyledExt, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Context, EventEmitter, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, TestSupportExt,
    Window, div,
};
use page::Content;
use ui::message;

use crate::parts::{Clicks, Parts};

/// The page that was shown last, until then an empty one.
#[derive(Default)]
pub struct PageView {
    title: SharedString,
    parts: Parts,
    /// It stays while something else is in the place of the page.
    scroll: ScrollHandle,
}

/// The user has clicked on a link in the text, this is what it leads to.
pub struct LinkClicked(pub String);

impl EventEmitter<LinkClicked> for PageView {}

impl PageView {
    /// Shows `page` in place of the one before. The same one is not drawn again.
    pub fn show(
        &mut self,
        page: &Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut is_changed = self.parts.update(&page.blocks, window, cx);
        if self.title != page.title {
            self.title = page.title.clone().into();
            is_changed = true;
        }
        if is_changed {
            cx.notify();
        }
    }

    fn clicks(cx: &Context<Self>) -> Clicks {
        let (links, details) = (cx.weak_entity(), cx.weak_entity());
        Clicks {
            link: Arc::new(move |link, cx| {
                let link = LinkClicked(link.to_string());
                if let Err(error) = links.update(cx, |_, cx| cx.emit(link)) {
                    tracing::debug!(%error, "the page of a link is gone");
                }
            }),
            details: Rc::new(move |path, cx| {
                let toggled = details.update(cx, |this, cx| {
                    if this.parts.toggle(path) {
                        cx.notify();
                    }
                });
                if let Err(error) = toggled {
                    tracing::debug!(%error, "the page of the details is gone");
                }
            }),
        }
    }
}

impl Render for PageView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_empty = self.parts.is_empty();
        div()
            .id("page")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .pb_4()
                    .child(
                        div().text_2xl().font_semibold().child(self.title.clone()),
                    )
                    .when(is_empty, |this| {
                        this.child(message("There is nothing to show.", cx))
                    })
                    .children(self.parts.draw(&Self::clicks(cx), cx)),
            )
    }
}

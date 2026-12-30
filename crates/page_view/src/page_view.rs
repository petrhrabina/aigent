//! A page in the window. It takes the page as data and keeps what has not changed: the place in a
//! table, a selected text and opened details stay when the page comes anew.

mod parts;
mod rows;
mod table;

use domain::PageContent;
use gpui_kit::component::{StyledExt, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Context, EventEmitter, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, TestSupportExt,
    Window, div,
};
use ui::message;

use crate::parts::Parts;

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
        page: &PageContent,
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
                    .children(self.parts.draw(cx)),
            )
    }
}

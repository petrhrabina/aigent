//! The list of the items of a conversation. It draws only those in sight and follows the end while the
//! user is there.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, h_flex,
    marker::{Marker, MarkerContent, MarkerLoadingStyle},
    message_scroller::{MessageScroller, MessageScrollerState},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, AppContext, Context, Empty, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, TestSupportExt, Window, div, px,
};
use thread::{ThreadDetail, ThreadStatus};
use transcript::{Item, ItemId};
use ui::{forget_old_pictures, message};
use window::WindowState;

use crate::glide::{DrawRow, Glide, Gliding, GlidingRow};
use crate::item::{ItemView, chevron};
use crate::output::OnToggle;
use crate::rows::{Row, rows};

pub(crate) struct Transcript {
    app: Entity<WindowState>,
    scroller: Entity<MessageScrollerState>,
    items: Vec<Arc<Item>>,
    /// The views of the items that were in sight, the others have none yet.
    views: HashMap<ItemId, Entity<ItemView>>,
    rows: Vec<Row>,
    /// The turns whose steps are shown, by the item they began with.
    open_turns: HashSet<ItemId>,
    cwd: Arc<Path>,
    is_working: bool,
    is_waiting: bool,
    /// Something was opened or closed and is not drawn yet, so nobody knows what the end is.
    is_settling: bool,
    glide: Rc<RefCell<Glide>>,
}

impl Transcript {
    pub(crate) fn new(app: Entity<WindowState>, cx: &mut Context<Self>) -> Self {
        Self {
            app,
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
            items: Vec::new(),
            views: HashMap::new(),
            rows: Vec::new(),
            open_turns: HashSet::new(),
            cwd: Path::new("").into(),
            is_working: false,
            is_waiting: false,
            is_settling: false,
            glide: Rc::default(),
        }
    }

    /// It was not in sight, and comes back as it is now.
    pub(crate) fn rest(&self) {
        self.glide.borrow_mut().rest();
    }

    /// Another conversation takes the place of this one.
    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        self.items.clear();
        self.views.clear();
        self.rows.clear();
        self.open_turns.clear();
        self.rest();
        self.scroller.update(cx, |it, cx| it.reset(0, cx));
        forget_old_pictures(cx);
        cx.notify();
    }

    pub(crate) fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.scroller
            .update(cx, MessageScrollerState::scroll_to_end);
    }

    /// What the user has opened stays where it is and grows down, also at the end.
    fn stay(&mut self, cx: &mut Context<Self>) {
        let drawn = self.glide.borrow().top();
        self.scroller.update(cx, |scroller, cx| {
            if scroller.is_following_tail() {
                let top = drawn.unwrap_or_else(|| scroller.logical_scroll_top());
                scroller.scroll_to_offset(top, cx);
            }
        });
        self.is_settling = true;
        cx.notify();
    }

    /// Follows the end again when the user sees it, after what was opened is closed or fits in.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if self.is_settling {
            return;
        }
        self.scroller.update(cx, |scroller, cx| {
            if !scroller.is_following_tail() && !scroller.is_scrolled_up() {
                scroller.scroll_to_end(cx);
            }
        });
    }

    /// Takes over what is loaded and touches only what has changed.
    pub(crate) fn show(&mut self, detail: &ThreadDetail, cx: &mut Context<Self>) {
        let is_working = detail.thread.status == ThreadStatus::Working;
        let is_waiting = detail.thread.status == ThreadStatus::Waiting;
        if *self.cwd != *detail.thread.cwd {
            self.cwd = detail.thread.cwd.as_path().into();
        }
        self.follow(cx);
        // Comparing all of a long conversation is not for each step of an answer.
        if !self.glide.borrow().is_live()
            && !self.items.is_empty()
            && self.items != detail.items
        {
            self.glide.borrow_mut().wake();
        }
        self.items.clone_from(&detail.items);
        let has_state = (is_working, is_waiting);
        if (self.is_working, self.is_waiting) != has_state {
            (self.is_working, self.is_waiting) = has_state;
            cx.notify();
        }
        if !self.views.is_empty() {
            for item in &self.items {
                if let Some(view) = self.views.get(&item.id) {
                    view.update(cx, |view, cx| {
                        view.update_item(item, is_working, cx);
                    });
                }
            }
        }
        self.update_rows(cx);
    }

    /// Makes the rows anew and tells the list only what has changed, so that it does not jump.
    fn update_rows(&mut self, cx: &mut Context<Self>) {
        let new = rows(
            &self.items,
            self.is_working,
            self.is_waiting,
            &self.open_turns,
        );
        if new == self.rows {
            return;
        }
        let (old_count, new_count) = (self.rows.len(), new.len());
        let pairs = self.rows.iter().zip(&new);
        let start = pairs.take_while(|(old, new)| old == new).count();
        let rest = old_count.min(new_count) - start;
        let pairs = self.rows.iter().rev().zip(new.iter().rev()).take(rest);
        let end = pairs.take_while(|(old, new)| old == new).count();
        let (replaced, count) = (start..old_count - end, new_count - end - start);
        self.scroller.update(cx, |scroller, cx| {
            if !scroller.splice(replaced.clone(), count, cx) {
                tracing::error!(?replaced, count, "the transcript lost its rows");
                scroller.reset(new_count, cx);
            }
        });
        self.rows = new;
        cx.notify();
    }

    /// The item has another height. The list measures by itself only what is in sight.
    fn remeasure(&mut self, id: &ItemId, cx: &mut Context<Self>) {
        let row = self.rows.iter().position(
            |row| matches!(row, Row::Item(ix) if self.items[*ix].id == *id),
        );
        if let Some(row) = row {
            self.scroller.update(cx, |scroller, cx| {
                scroller.remeasure_items(row..row + 1, cx);
            });
        }
    }

    fn row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        // The list is drawn after the data have changed, so the row need not exist any more.
        match self.rows.get(ix) {
            Some(Row::Item(ix)) => {
                let item = self.items[*ix].clone();
                self.view_of(&item, cx).into_any_element()
            }
            Some(Row::Steps {
                turn,
                count,
                is_open,
            }) => Self::steps(turn.clone(), *count, *is_open, cx),
            Some(Row::Working) => div()
                .id("working")
                .test_support()
                .px_3()
                .child(
                    Marker::new()
                        .loading(true)
                        .with_loading_style(MarkerLoadingStyle::Shimmer)
                        .content(MarkerContent::new().text("Working…")),
                )
                .into_any_element(),
            None => Empty.into_any_element(),
        }
    }

    /// By it a row is known in the next frame. The mark of work has none, it stands still.
    fn name(&self, ix: usize) -> Option<String> {
        match self.rows.get(ix)? {
            Row::Item(ix) => Some(self.items[*ix].id.to_string()),
            Row::Steps { turn, .. } => Some(format!("steps-{turn}")),
            Row::Working => None,
        }
    }

    fn view_of(
        &mut self,
        item: &Arc<Item>,
        cx: &mut Context<Self>,
    ) -> Entity<ItemView> {
        if let Some(view) = self.views.get(&item.id) {
            return view.clone();
        }
        let this = cx.weak_entity();
        let on_toggle: OnToggle = Rc::new(move |cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, Self::stay);
            }
        });
        let view = cx.new(|_| {
            ItemView::new(
                self.app.clone(),
                item.clone(),
                self.cwd.clone(),
                self.is_working,
                on_toggle,
            )
        });
        let id = item.id.clone();
        cx.observe(&view, move |this, _, cx| this.remeasure(&id, cx))
            .detach();
        self.views.insert(item.id.clone(), view.clone());
        view
    }

    fn steps(
        turn: ItemId,
        count: usize,
        is_open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = if count == 1 {
            "1 step".to_string()
        } else {
            format!("{count} steps")
        };
        h_flex()
            .id(SharedString::from(format!("steps-{turn}")))
            .test_support()
            .w_full()
            .gap_2()
            .px_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .cursor_pointer()
            .hover(|this| this.text_color(cx.theme().foreground))
            .child(Icon::new(chevron(is_open)).small())
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let detail = format!("{turn}, {}", !is_open);
                this.app.read(cx).note("toggle steps", detail);
                if !this.open_turns.remove(&turn) {
                    this.open_turns.insert(turn.clone());
                }
                this.stay(cx);
                this.update_rows(cx);
            }))
            .into_any_element()
    }
}

impl Render for Transcript {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.is_settling = false;
        if self.rows.is_empty() {
            return message("Nothing has been written here yet.", cx);
        }
        let this = cx.entity();
        let count = self.rows.len();
        // The space around a row is a part of it, because the glide draws some rows without the list.
        let draw: DrawRow = Rc::new(move |ix, _, cx| {
            let row = this.update(cx, |this, cx| this.row(ix, cx));
            div()
                .w_full()
                .when(ix == 0, Styled::pt_2)
                .when(ix + 1 == count, Styled::pb_2)
                .child(div().w_full().min_w_0().pb(px(10.)).child(row))
                .into_any_element()
        });
        let (this, glide) = (cx.entity(), self.glide.clone());
        let none = || StyleRefinement::default().px(px(0.)).py(px(0.));
        let list = MessageScroller::new(
            "transcript",
            self.scroller.clone(),
            move |ix, window, cx| GlidingRow {
                glide: glide.clone(),
                ix,
                name: this.read(cx).name(ix),
                row: draw(ix, window, cx),
                draw: draw.clone(),
            },
        )
        .with_list_style(none())
        .with_row_style(none())
        .size_full();
        Gliding {
            glide: self.glide.clone(),
            scroller: self.scroller.clone(),
            is_written: self.is_working,
            list: list.into_any_element(),
        }
        .into_any_element()
    }
}

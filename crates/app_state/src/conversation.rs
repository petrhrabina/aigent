//! The conversation in the panel: how it is loaded and how it follows Claude, who may say a word every
//! few milliseconds.

use std::sync::Arc;
use std::time::Duration;

use domain::{Backend, Item, Result, ThreadDetail, ThreadId, ThreadStatus};
use gpui_kit::{AppContext, Context, EventEmitter};

use crate::data::Loadable;
use crate::{AppState, Slot, observe, update};

/// The changes of a conversation are gathered for this long, so a streamed answer is drawn 33 times
/// a second at most, however small its pieces are.
const GATHERING: Duration = Duration::from_millis(30);

/// Only the items of the shown conversation have changed. `AppState` is not notified about it: the
/// rest of the window does not depend on them and is not drawn again.
pub struct TranscriptChanged;

impl EventEmitter<TranscriptChanged> for AppState {}

impl AppState {
    /// While the conversation is read again, what is already loaded stays in sight.
    pub(crate) fn load_thread(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.data.shown_thread().cloned() else {
            return;
        };
        let shown = self.data.thread.ready();
        if shown.is_none_or(|detail| detail.thread.id != id) {
            self.data.thread = Loadable::Loading;
        }
        // This read is newer than the one that waits, which could otherwise end after it.
        self.chat_ticker = None;
        let done = |this: &mut Self, result, cx: &mut Context<Self>| {
            this.set_thread(result, cx);
        };
        self.load(
            Slot::Thread,
            "thread",
            id.to_string(),
            false,
            move |backend| backend.thread(&id),
            done,
            cx,
        );
    }

    pub(crate) fn on_thread_changed(
        &mut self,
        thread: &ThreadId,
        cx: &mut Context<Self>,
    ) {
        if self.data.shown_thread() != Some(thread) {
            return;
        }
        self.is_thread_stale = true;
        if self.chat_ticker.is_none() {
            self.follow_thread(cx);
        }
    }

    /// Reads the conversation once more after the pause. What changes meanwhile waits for the next
    /// read, one that runs is not cut off by it.
    fn follow_thread(&mut self, cx: &mut Context<Self>) {
        self.chat_ticker = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GATHERING).await;
            let mut asked = None;
            update(&this, cx, |this, _| {
                this.is_thread_stale = false;
                let shown = this.data.shown_thread().cloned();
                asked = shown.map(|id| (id, this.backend.clone()));
                // This read is newer than the one that runs.
                this.loads.remove(&Slot::Thread);
            });
            let Some((id, backend)) = asked else {
                return;
            };
            let read = cx.background_spawn(async move {
                let params = id.to_string();
                let call = |backend: &dyn Backend| backend.thread(&id);
                observe(backend.as_ref(), "thread", &params, true, call)
            });
            let result = read.await;
            update(&this, cx, |this, cx| this.refresh_thread(result, cx));
        }));
    }

    /// Tells the window only about what has changed.
    fn refresh_thread(
        &mut self,
        result: Result<ThreadDetail>,
        cx: &mut Context<Self>,
    ) {
        let (Loadable::Ready(old), Ok(new)) = (&mut self.data.thread, &result)
        else {
            self.set_thread(result, cx);
            self.changed(cx);
            return;
        };
        if old.thread != new.thread || old.chat != new.chat {
            self.set_thread(result, cx);
            self.changed(cx);
            return;
        }
        if !are_same(&old.items, &new.items) {
            old.items.clone_from(&new.items);
            cx.emit(TranscriptChanged);
        }
        self.follow_on(cx);
    }

    fn set_thread(&mut self, result: Result<ThreadDetail>, cx: &mut Context<Self>) {
        if let Ok(detail) = &result {
            self.update_listed_thread(&detail.thread, cx);
        }
        self.data.thread = self.loadable("thread", result, cx);
        self.follow_on(cx);
    }

    /// The threads of `mock_backend` go on without telling, so a working one is read again and again.
    /// The real one says `ThreadChanged`.
    fn follow_on(&mut self, cx: &mut Context<Self>) {
        let detail = self.data.thread.ready();
        let is_working =
            detail.is_some_and(|it| it.thread.status == ThreadStatus::Working);
        self.chat_ticker = None;
        if is_working || self.is_thread_stale {
            self.follow_thread(cx);
        }
    }
}

/// Most of the items are the same ones, so their texts are not compared.
fn are_same(old: &[Arc<Item>], new: &[Arc<Item>]) -> bool {
    let is_same =
        |(old, new): (&Arc<Item>, &Arc<Item>)| Arc::ptr_eq(old, new) || old == new;
    old.len() == new.len() && old.iter().zip(new).all(is_same)
}

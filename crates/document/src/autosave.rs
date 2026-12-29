//! A save that nobody has asked for, some time after the last letter. The document only says when it is
//! due, whoever holds it saves it as at any other time.

use std::time::Duration;

use gpui_kit::{Context, EventEmitter, Task};

use crate::Document;

/// The text has waited long enough and can be saved: nothing is wrong between it and the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveDue;

impl EventEmitter<SaveDue> for Document {}

#[derive(Default)]
pub(crate) struct Autosave {
    delay: Option<Duration>,
    /// A new letter takes its place.
    waiting: Option<Task<()>>,
}

impl Document {
    /// How long after the last letter it is to be saved, `None` is never.
    pub fn set_autosave(&mut self, delay: Option<Duration>, cx: &mut Context<Self>) {
        if self.autosave.delay != delay {
            self.autosave.delay = delay;
            self.save_later(cx);
        }
    }

    pub(crate) fn save_later(&mut self, cx: &mut Context<Self>) {
        self.autosave.waiting = self.autosave.delay.map(|delay| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let told = this.update(cx, |this, cx| {
                    if this.can_be_saved_by_itself(cx) {
                        cx.emit(SaveDue);
                    }
                });
                if let Err(error) = told {
                    tracing::debug!(%error, "a document was closed before its save");
                }
            })
        });
    }

    /// Where the user has to decide, or a letter is not whole yet, nothing is saved. The next letter asks
    /// again.
    fn can_be_saved_by_itself(&self, cx: &Context<Self>) -> bool {
        let state = self.state();
        state.is_unsaved
            && state.trouble.is_none()
            && !state.is_read_only
            && !self.is_composing(cx)
    }
}

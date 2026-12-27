//! Delivery of [`AgentEvent`]s to the UI thread.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use agent::AgentEvent;
use floem::reactive::{ExtSendTrigger, register_ext_trigger};

/// Hands [`AgentEvent`]s from any thread to a handler on the UI thread.
///
/// Made by [`ui_event_sender`]. Cheap to clone.
#[derive(Clone)]
pub struct UiEventSender {
    queue: Arc<Mutex<VecDeque<AgentEvent>>>,
    trigger: ExtSendTrigger,
}

impl std::fmt::Debug for UiEventSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiEventSender").finish_non_exhaustive()
    }
}

impl UiEventSender {
    /// Queues `event` for the UI thread and wakes it.
    pub fn send(&self, event: AgentEvent) {
        lock(&self.queue).push_back(event);
        register_ext_trigger(self.trigger);
    }
}

fn lock(
    queue: &Mutex<VecDeque<AgentEvent>>,
) -> std::sync::MutexGuard<'_, VecDeque<AgentEvent>> {
    // The queue is only pushed to and drained; a panic cannot leave it in a
    // state that is unsafe to read.
    queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Makes a sender whose events are given to `handler` on this (the UI)
/// thread, in order, until the current reactive scope is disposed.
///
/// Typical use: `let sender = ui_event_sender(move |event|
/// data.handle_event(event));` and then
/// `LocalBackend::spawn(command, move |event| sender.send(event))`.
/// Everything that is queued when the UI thread wakes up is handled in one
/// delivery, so a burst of streamed chunks causes one round of UI updates.
pub fn ui_event_sender(handler: impl Fn(AgentEvent) + 'static) -> UiEventSender {
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let trigger = ExtSendTrigger::new();
    let pending = queue.clone();
    trigger.on_delivery(move || {
        loop {
            let batch = std::mem::take(&mut *lock(&pending));
            if batch.is_empty() {
                break;
            }
            for event in batch {
                handler(event);
            }
        }
    });
    UiEventSender { queue, trigger }
}

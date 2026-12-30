//! One says something, and all who listen hear it, on whatever thread they are.

#![deny(missing_docs)]

use std::sync::{Arc, Mutex, PoisonError};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// The side that says it: hands each event to all who listen. Copies share the listeners.
#[derive(Clone)]
pub struct Sender<T> {
    listeners: Arc<Mutex<Vec<UnboundedSender<T>>>>,
}

/// Written by hand, as the derived one asks the same of `T`.
impl<T> Default for Sender<T> {
    fn default() -> Self {
        Self {
            listeners: Arc::default(),
        }
    }
}

impl<T: Clone> Sender<T> {
    /// The events from now on. Dropping the receiver ends it.
    #[must_use]
    pub fn subscribe(&self) -> UnboundedReceiver<T> {
        let (sender, receiver) = unbounded();
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(sender);
        receiver
    }

    /// Can be called from any thread and does not wait. Who has stopped listening, such as a closed
    /// window, is forgotten.
    pub fn send(&self, event: &T) {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|listener| listener.unbounded_send(event.clone()).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_listener_hears_what_came_after_it() {
        let sender = Sender::default();
        let mut first = sender.subscribe();
        sender.send(&"one");
        let mut second = sender.subscribe();
        let copy = sender.clone();
        copy.send(&"two");
        assert_eq!(first.try_recv().ok(), Some("one"));
        assert_eq!(first.try_recv().ok(), Some("two"));
        assert_eq!(second.try_recv().ok(), Some("two"));

        // One that has stopped listening is no hindrance to the others.
        drop(first);
        sender.send(&"three");
        assert_eq!(second.try_recv().ok(), Some("three"));
        assert_eq!(sender.listeners.lock().unwrap().len(), 1);
    }
}

//! How a run is stopped: one says it, and all that wait for something else hear it at once.

use std::sync::Arc;

use parking_lot::Mutex;

type Listener = Box<dyn FnOnce() + Send>;

#[derive(Clone, Default)]
pub(crate) struct Stop(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    is_stopped: bool,
    listeners: Vec<Listener>,
}

impl Stop {
    pub(crate) fn stop(&self) {
        let listeners = {
            let mut state = self.0.lock();
            state.is_stopped = true;
            std::mem::take(&mut state.listeners)
        };
        for listener in listeners {
            listener();
        }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.0.lock().is_stopped
    }

    /// Calls `listener` at the stop, or now when it was already.
    pub(crate) fn on_stop(&self, listener: impl FnOnce() + Send + 'static) {
        let mut state = self.0.lock();
        if !state.is_stopped {
            state.listeners.push(Box::new(listener));
            return;
        }
        drop(state);
        listener();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn who_comes_late_hears_it_too() {
        let (stop, (sender, heard)) = (Stop::default(), mpsc::channel());
        let listen = |name: &'static str| {
            let sender = sender.clone();
            stop.on_stop(move || sender.send(name).unwrap());
        };
        listen("early");
        assert!(!stop.is_stopped() && heard.try_recv().is_err());
        stop.clone().stop();
        assert_eq!(heard.try_recv(), Ok("early"));
        listen("late");
        assert_eq!(heard.try_recv(), Ok("late"));
        stop.stop();
        assert!(stop.is_stopped() && heard.try_recv().is_err());
    }
}

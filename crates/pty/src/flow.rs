//! How far the output of a program may be ahead of its reader.

use parking_lot::{Condvar, Mutex};

/// How much output may be on its way to the reader.
const LIMIT: usize = 0x8_0000;

#[derive(Default)]
struct State {
    /// The output that the reader is not done with.
    ahead: usize,
    /// The program has ended or is to end, so the rest is let through.
    is_open: bool,
    has_ended: bool,
}

/// Between the thread that reads the output of a program and the one who takes it.
#[derive(Default)]
pub(crate) struct Flow {
    state: Mutex<State>,
    changed: Condvar,
}

impl Flow {
    /// Returns once there is a place for more output.
    pub(crate) fn wait_for_place(&self) {
        let mut state = self.state.lock();
        self.changed
            .wait_while(&mut state, |it| it.ahead >= LIMIT && !it.is_open);
    }

    pub(crate) fn came(&self, bytes: usize) {
        self.state.lock().ahead += bytes;
    }

    pub fn took(&self, bytes: usize) {
        let mut state = self.state.lock();
        state.ahead = state.ahead.saturating_sub(bytes);
        self.changed.notify_all();
    }

    /// Nobody takes the output any more.
    pub fn open(&self) {
        self.state.lock().is_open = true;
        self.changed.notify_all();
    }

    /// Whether the program was told to end, or has ended.
    pub fn is_open(&self) -> bool {
        self.state.lock().is_open
    }

    pub fn end(&self) {
        let mut state = self.state.lock();
        (state.is_open, state.has_ended) = (true, true);
        self.changed.notify_all();
    }

    pub fn has_ended(&self) -> bool {
        self.state.lock().has_ended
    }

    pub fn wait_for_end(&self) {
        let mut state = self.state.lock();
        self.changed.wait_while(&mut state, |it| !it.has_ended);
    }
}

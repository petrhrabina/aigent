//! How far the host is with an action.

use floem::reactive::{RwSignal, SignalGet, SignalUpdate};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ActionState {
    Idle,
    Busy,
    /// Why it did not work, for the user.
    Failed(String),
}

/// How the host answers an action the user asked for.
///
/// The button is busy until [`ActionReply::finish`] is called or the reply is
/// dropped, which is what to do when the user takes the action back. It can be
/// kept until the view is gone.
pub struct ActionReply {
    state: RwSignal<ActionState>,
}

impl ActionReply {
    pub(crate) fn new(state: RwSignal<ActionState>) -> Self {
        let reply = Self { state };
        reply.set(ActionState::Busy);
        reply
    }

    /// Makes the button ready again, with the message of an error under it.
    pub fn finish(self, result: Result<(), String>) {
        if let Err(message) = result {
            self.set(ActionState::Failed(message));
        }
    }

    fn set(&self, state: ActionState) {
        // The signal ends with the view.
        if self
            .state
            .try_get_untracked()
            .is_some_and(|now| now != state)
        {
            self.state.set(state);
        }
    }
}

impl Drop for ActionReply {
    fn drop(&mut self) {
        if self.state.try_get_untracked() == Some(ActionState::Busy) {
            self.set(ActionState::Idle);
        }
    }
}

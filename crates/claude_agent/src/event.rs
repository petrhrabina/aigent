use futures::channel::mpsc::UnboundedReceiver;

use crate::{Elicitation, Message, Permission};

/// What happens in a session. It is a `Stream`, which ends after [`Event::Closed`].
pub type Events = UnboundedReceiver<Event>;

/// What happens in a session.
#[derive(Debug)]
pub enum Event {
    /// Claude said something, used a tool or ended a turn.
    Message(Message),
    /// Claude waits for a decision.
    Permission(Permission),
    /// An MCP server asks the user for something, with [`asks_input`](crate::Options::asks_input).
    Elicitation(Elicitation),
    /// The question with this id is not needed any more, for example after an interruption.
    Withdrawn(u64),
    /// The conversation is over, with an error when it was not closed on purpose.
    Closed(Option<String>),
}

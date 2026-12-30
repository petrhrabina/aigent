//! What is thrown away on purpose still leaves a line in the log.

use std::fmt::Display;

/// A send to a channel that nobody may read any more. The error carries what was sent, and that
/// is not for a log.
pub(crate) fn unsent<E>(sent: Result<(), E>, what: &str) {
    // Taken out, so that what was sent ends here.
    if let Err(_what_was_sent) = sent {
        tracing::trace!("{what}");
    }
}

/// A failure that changes nothing for the one who calls.
pub(crate) fn failed<T, E: Display>(result: Result<T, E>, what: &str) {
    if let Err(error) = result {
        tracing::trace!("{what}: {error}");
    }
}

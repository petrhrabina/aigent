//! What the servers of a folder say by themselves, given to all who listen to them.

use crate::said::{LogLevel, Said};
use lsp_types::MessageType;

/// Hears what the servers of one folder say by themselves, on a thread of that folder. It is dropped
/// when they have ended, whatever the way, and nothing more comes.
pub(crate) trait Listener: Send {
    /// Takes what is for it and leaves the rest be. Nothing else is heard until it returns.
    fn hear(&mut self, said: &Said);
}

/// All who listen to one folder.
pub(crate) struct Listeners(pub Vec<Box<dyn Listener>>);

impl Listeners {
    pub(crate) fn hear(&mut self, said: &Said) {
        match said {
            // What went wrong in the servers and in the plugins belongs to the journal.
            Said::MessageSent { title, message } => {
                log_message(message.typ, &format!("{title}: {}", message.message));
            }
            Said::MessageLogged { message, target } => {
                log_message(message.typ, &format!("{target}: {}", message.message));
            }
            Said::Logged {
                level,
                message,
                target,
            } => log(*level, target.as_deref(), message),
            said => {
                for listener in &mut self.0 {
                    listener.hear(said);
                }
            }
        }
    }
}

fn log_message(kind: MessageType, message: &str) {
    match kind {
        MessageType::ERROR => tracing::error!("{message}"),
        MessageType::WARNING => tracing::warn!("{message}"),
        _ => tracing::debug!("{message}"),
    }
}

fn log(level: LogLevel, of: Option<&str>, message: &str) {
    let of = of.unwrap_or("the servers");
    match level {
        LogLevel::Error => tracing::error!("{of}: {message}"),
        LogLevel::Warn => tracing::warn!("{of}: {message}"),
        LogLevel::Info | LogLevel::Debug => tracing::debug!("{of}: {message}"),
        LogLevel::Trace => tracing::trace!("{of}: {message}"),
    }
}

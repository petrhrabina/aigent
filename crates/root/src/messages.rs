//! What a proxy says by itself, given to all who listen to it.

use lsp_types::MessageType;
use rpc::{
    RequestId,
    core::{CoreHandler, CoreNotification, CoreRequest, LogLevel},
};

/// Hears what the proxy of one folder says by itself, on a thread of that proxy. It is dropped when
/// the proxy has ended, whatever the way, and nothing more comes.
pub trait Listener: Send {
    /// Takes what is for it and leaves the rest be. Nothing else is heard until it returns.
    fn hear(&mut self, message: &CoreNotification);
}

/// All who listen to one proxy.
pub(crate) struct Listeners(pub Vec<Box<dyn Listener>>);

impl CoreHandler for Listeners {
    fn handle_notification(&mut self, message: CoreNotification) {
        match &message {
            // What went wrong in the proxy and in the plugins belongs to the journal.
            CoreNotification::ShowMessage { title, message } => {
                log_message(message.typ, &format!("{title}: {}", message.message));
            }
            CoreNotification::LogMessage { message, target } => {
                log_message(message.typ, &format!("{target}: {}", message.message));
            }
            CoreNotification::Log {
                level,
                message,
                target,
            } => log(level, target.as_deref(), message),
            message => {
                for listener in &mut self.0 {
                    listener.hear(message);
                }
            }
        }
    }

    fn handle_request(&mut self, _: RequestId, request: CoreRequest) {
        match request {}
    }
}

fn log_message(kind: MessageType, message: &str) {
    match kind {
        MessageType::ERROR => tracing::error!("{message}"),
        MessageType::WARNING => tracing::warn!("{message}"),
        _ => tracing::debug!("{message}"),
    }
}

fn log(level: &LogLevel, of: Option<&str>, message: &str) {
    let of = of.unwrap_or("the proxy");
    match level {
        LogLevel::Error => tracing::error!("{of}: {message}"),
        LogLevel::Warn => tracing::warn!("{of}: {message}"),
        LogLevel::Info | LogLevel::Debug => tracing::debug!("{of}: {message}"),
        LogLevel::Trace => tracing::trace!("{of}: {message}"),
    }
}

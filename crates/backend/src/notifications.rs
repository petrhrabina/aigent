//! What a proxy says by itself about the open documents.

use std::path::{Path, PathBuf};

use domain::{BackendEvent, EventSender};
use root::Listener;
use rpc::core::CoreNotification;

/// Turns what one proxy says by itself into events of the domain.
pub(crate) struct Reader {
    cwd: PathBuf,
    events: EventSender,
}

impl Reader {
    pub fn new(cwd: PathBuf, events: EventSender) -> Self {
        Self { cwd, events }
    }

    /// The path from the folder of the proxy, or the whole one of a file outside of it.
    fn path(&self, path: &Path) -> String {
        let inside = path.strip_prefix(&self.cwd).unwrap_or(path);
        inside.to_string_lossy().into_owned()
    }
}

impl Listener for Reader {
    fn hear(&mut self, message: &CoreNotification) {
        let cwd = self.cwd.clone();
        match message {
            CoreNotification::TextNeeded { path } => {
                let path = self.path(path);
                self.events
                    .send(&BackendEvent::DocumentOutOfStep { cwd, path });
            }
            CoreNotification::OpenFileChanged { path, .. } => {
                let path = self.path(path);
                self.events
                    .send(&BackendEvent::DocumentFileChanged { cwd, path });
            }
            _ => {}
        }
    }
}

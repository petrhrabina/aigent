//! What a folder is told of the plugins, by the one who has them for all folders.

use lsp::{ServersRpc, VoltID};

use crossbeam_channel::{Receiver, Sender};

use crate::volt::VoltMetadata;

/// What a folder is to do with a plugin.
pub enum FolderMessage {
    /// It may start these, once a file that they are for is open.
    Offer(Vec<VoltMetadata>),
    /// It ends the plugin with its servers, and starts it no more until it is offered again.
    Stop(VoltID),
    /// It ends the plugin and starts this one, if a file needs it.
    Restart(Box<VoltMetadata>),
}

/// The way to the plugins of one folder. A copy leads to the same ones.
#[derive(Clone)]
pub struct FolderPlugins {
    /// The servers that the plugins start.
    pub servers: ServersRpc,
    messages: Sender<FolderMessage>,
}

impl FolderPlugins {
    /// Also gives what the folder is to read.
    #[must_use]
    pub fn new(servers: ServersRpc) -> (Self, Receiver<FolderMessage>) {
        let (messages, received) = crossbeam_channel::unbounded();
        (Self { servers, messages }, received)
    }

    /// It does not wait.
    pub fn tell(&self, message: FolderMessage) {
        if self.messages.send(message).is_err() {
            tracing::debug!("the plugins of the folder have ended");
            return;
        }
        self.servers.wake_plugins();
    }
}

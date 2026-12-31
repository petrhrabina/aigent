//! What the language servers need of the plugins, which start them.

use std::path::PathBuf;
use std::time::Instant;

use crate::ids::VoltID;

use crate::{requests::ServersRpc, running::Running};

/// Who gives the language servers of one folder. It is called on the thread of the servers, and what it
/// starts comes to them by [`ServersRpc::plugin_server_loaded`].
pub trait Plugins: Send {
    /// Starts what a file of `language` needs, which was opened now.
    fn file_opened(&mut self, language: &str, running: &mut Running);

    /// Notes what no open file needs any more, and what one needs again.
    fn look_for_idle(&mut self, running: &Running);

    /// When [`Self::end_idle`] has something to do, if nothing happens until then.
    fn next_end(&self) -> Option<Instant>;

    /// Ends what no file has needed for some time.
    fn end_idle(&mut self, running: &mut Running);

    /// Ends all that runs and starts what the open files need, also what has failed.
    fn restart(&mut self, running: &mut Running);

    /// Whether the plugin, which has started now, is to go on. It can have been turned off meanwhile.
    fn is_wanted(&self, id: &VoltID) -> bool;

    /// The name of the plugin for the user.
    fn name_of(&self, id: &VoltID) -> Option<String>;

    /// Does what was asked of it from other threads, after [`ServersRpc::wake_plugins`].
    fn hear(&mut self, running: &mut Running);

    /// A server of the plugin runs, or the plugin that is one itself, also after a failure.
    fn server_started(&mut self, id: &VoltID);

    /// The plugin or a server of it could not start, or has ended by itself. Returns whether the user is
    /// to be told: one can fail in more folders, and with each file.
    fn failed(&mut self, id: &VoltID, why: &str) -> bool;
}

/// The plugins of all folders.
pub trait PluginSource: Send + Sync {
    /// Those of one folder, before a file of it is open.
    fn of_folder(
        &self,
        workspace: Option<PathBuf>,
        servers: ServersRpc,
    ) -> Box<dyn Plugins>;
}

/// A folder without plugins.
#[cfg(test)]
pub(crate) struct Nobody;

#[cfg(test)]
impl PluginSource for Nobody {
    fn of_folder(&self, _: Option<PathBuf>, _: ServersRpc) -> Box<dyn Plugins> {
        Box::new(Self)
    }
}

#[cfg(test)]
impl Plugins for Nobody {
    fn file_opened(&mut self, _: &str, _: &mut Running) {}
    fn look_for_idle(&mut self, _: &Running) {}
    fn next_end(&self) -> Option<Instant> {
        None
    }
    fn end_idle(&mut self, _: &mut Running) {}
    fn restart(&mut self, _: &mut Running) {}
    fn is_wanted(&self, _: &VoltID) -> bool {
        true
    }
    fn name_of(&self, _: &VoltID) -> Option<String> {
        None
    }
    fn hear(&mut self, _: &mut Running) {}
    fn server_started(&mut self, _: &VoltID) {}
    fn failed(&mut self, _: &VoltID, _: &str) -> bool {
        true
    }
}

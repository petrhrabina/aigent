//! The plugins, which start the language servers. They are those of Lapce: a program in WASM with a
//! `volt.toml` that says what files it is for.
//!
//! The servers run in `lsp`, which knows the plugins only as [`lsp::Plugins`]. [`LocalPlugins`] gives them
//! to each folder.

pub mod catalog;
pub mod install;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod volt;
pub mod wasi;

use std::{collections::HashMap, path::PathBuf};

use lsp::{PluginSource, Plugins, ServersRpc};
use rpc::plugin::VoltID;

use crate::catalog::PluginCatalog;
pub use crate::catalog::{News, PluginsRpc};

/// The plugins that are installed, for the servers of each folder.
#[derive(Clone, Default)]
pub struct LocalPlugins {
    /// Those that are turned off.
    pub disabled: Vec<VoltID>,
    /// The folders of plugins that are not installed, as somebody works on them.
    pub extra_paths: Vec<PathBuf>,
    /// The settings of the plugins by their names.
    pub configurations: HashMap<String, HashMap<String, serde_json::Value>>,
    /// What the plugins of all folders come to.
    pub news: events::Sender<News>,
}

impl LocalPlugins {
    /// The plugins of one folder. It reads what is installed, and none starts before a file that it is
    /// for is open.
    #[must_use]
    pub fn catalog(
        &self,
        workspace: Option<PathBuf>,
        servers: ServersRpc,
    ) -> PluginCatalog {
        PluginCatalog::new(
            workspace,
            self.disabled.clone(),
            self.extra_paths.clone(),
            self.configurations.clone(),
            servers,
            self.news.clone(),
        )
    }
}

impl PluginSource for LocalPlugins {
    fn of_folder(
        &self,
        workspace: Option<PathBuf>,
        servers: ServersRpc,
    ) -> Box<dyn Plugins> {
        Box::new(self.catalog(workspace, servers))
    }
}

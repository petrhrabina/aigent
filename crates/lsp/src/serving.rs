//! What the proxy of each folder does: its language servers.

use std::sync::Arc;
use std::time::Duration;

use process::Environment;
use root::Serves;
use rpc::{
    core::CoreRpcHandler,
    proxy::{ProxyHandler, ProxyRpcHandler},
};

use crate::{PluginSource, dispatch::Dispatcher, wait_for_servers};

/// Runs the language servers that the plugins give in the proxies of folders.
pub struct LocalServes {
    environment: Environment,
    plugins: Arc<dyn PluginSource>,
}

impl LocalServes {
    /// The programs that it starts get `environment`.
    #[must_use]
    pub fn new(environment: Environment, plugins: Arc<dyn PluginSource>) -> Self {
        Self {
            environment,
            plugins,
        }
    }
}

impl Serves for LocalServes {
    fn handler(
        &self,
        core: CoreRpcHandler,
        rpc: ProxyRpcHandler,
    ) -> Box<dyn ProxyHandler> {
        let plugins = self.plugins.clone();
        Box::new(Dispatcher::new(
            core,
            rpc,
            self.environment.clone(),
            plugins,
        ))
    }

    fn wait_for_end(&self, limit: Duration) -> bool {
        wait_for_servers(limit)
    }
}

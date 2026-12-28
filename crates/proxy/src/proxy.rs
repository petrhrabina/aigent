#![allow(clippy::manual_clamp)]

pub mod agent;
mod bridge;
pub mod cli;
pub mod dispatch;
#[cfg(test)]
mod plugin_catalog_tests;
mod quiet_paths;
pub mod watcher;

use anyhow::{Result, anyhow};
// Kept for the crates that still name these by their old paths. To be removed once they name
// the crates themselves.
pub use http_client::{Offline, get_url, log_network_error, set_offline};
pub use plugin_host as plugin;
pub use pty as terminal;

pub fn register_lapce_path() -> Result<()> {
    let exedir = std::env::current_exe()?
        .parent()
        .ok_or(anyhow!("can't get parent dir of exe"))?
        .canonicalize()?;

    let current_path = std::env::var("PATH")?;
    let paths = std::env::split_paths(&current_path);
    for path in paths {
        // An entry of PATH that is not there, as many are, is not the folder of lapce.
        if path.canonicalize().is_ok_and(|path| path == exedir) {
            return Ok(());
        }
    }
    let paths = std::env::split_paths(&current_path);
    let paths = std::env::join_paths(std::iter::once(exedir).chain(paths))?;

    unsafe {
        std::env::set_var("PATH", paths);
    }

    Ok(())
}

#![allow(clippy::manual_clamp)]

pub mod cli;
pub mod dispatch;
mod git;
mod git_patch;
#[cfg(test)]
mod git_tests;
mod git_write;
#[cfg(test)]
mod plugin_catalog_tests;
mod quiet_paths;
pub mod search;
pub mod watcher;
pub mod worktrees;
#[cfg(test)]
mod worktrees_tests;

use anyhow::{Result, anyhow};

pub use plugin_host::lsp::wait_for_servers;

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

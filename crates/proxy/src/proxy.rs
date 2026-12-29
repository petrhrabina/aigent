#![allow(clippy::manual_clamp)]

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

pub use plugin_host::lsp::wait_for_servers;

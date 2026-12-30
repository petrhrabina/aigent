pub mod dispatch;
mod git;
mod git_patch;
#[cfg(test)]
mod git_tests;
mod git_write;
#[cfg(test)]
mod plugin_catalog_tests;
pub mod search;

pub use plugin_host::lsp::wait_for_servers;

// What `worktree` needs of git, until git leaves the proxy.
pub use dispatch::{git_error, without_links};
pub use git::WorkspaceRepository;
pub use git_write::{git, keep_in_trash, refused};

//! The plugins, which start the language servers. They are those of Lapce: a program in WASM with a
//! `volt.toml` that says what files it is for.
//!
//! [`Installed`] is what the window sees of them. It asks a [`Store`], which is [`LocalPlugins`]: what is
//! installed is one for all folders, and a plugin that is missing for an opened file comes by itself from a
//! folder of the user. In each folder a [`PluginCatalog`](catalog::PluginCatalog) runs those that the open
//! files need. The servers run in `lsp`, which knows the plugins only as [`lsp::Plugins`].

pub mod catalog;
mod choice;
mod error;
mod index;
pub mod install;
mod local;
pub mod messages;
mod state;
mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod volt;
pub mod wasi;

pub use error::Error;
pub use local::LocalPlugins;
pub use state::{Event, Installed};
pub use store::{List, ListSource, News, Plugin, PluginState, Store};

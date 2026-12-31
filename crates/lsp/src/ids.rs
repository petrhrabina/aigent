//! The numbers and the names of the plugins and the servers.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// The number of what runs: a plugin or a language server, as both are told and asked the same way.
#[derive(Eq, PartialEq, Hash, Clone, Copy, Debug)]
pub struct PluginId(
    /// The number.
    pub u64,
);

impl PluginId {
    /// Another one with each call.
    #[must_use]
    pub fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(1);
        Self(LAST.fetch_add(1, Ordering::Relaxed))
    }
}

/// Which plugin it is, whatever its version.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct VoltID {
    /// Who has made it.
    pub author: String,
    /// Its name, which only the plugins of one author have for themselves.
    pub name: String,
}

impl fmt::Display for VoltID {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.author, self.name)
    }
}

/// The number of a question of the application, by which it can be given up.
pub(crate) type RequestId = u64;

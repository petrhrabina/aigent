use std::io;
use std::path::PathBuf;
use std::sync::Arc;

type Cause = Arc<dyn std::error::Error + Send + Sync>;

/// Why something cannot be done with a plugin. The plugins are named by their author and name.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The list of the plugins that can be installed cannot be read.
    #[error("The list of plugins {} cannot be read: {source}", .path.display())]
    NoIndex {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        source: Cause,
    },
    /// There is no such plugin, or none that can be installed.
    #[error("There is no plugin {0}")]
    Unknown(String),
    /// The setting `plugins.folder` is empty.
    #[error("The setting plugins.folder says no folder to install {0} from")]
    NoFolder(String),
    /// The archive is not the one that the list speaks of.
    #[error(
        "The archive of {0} is another file than the list of plugins says, so it was not unpacked. \
         A repository without Git LFS has only links in place of the archives"
    )]
    WrongChecksum(String),
    /// It is not in its place, and what was there before is there again.
    #[error("{name} was not installed: {source}")]
    NotInstalled {
        /// Which one.
        name: String,
        /// Why.
        source: Cause,
    },
    /// It is still there.
    #[error("{name} was not removed: {source}")]
    NotRemoved {
        /// Which one.
        name: String,
        /// Why.
        source: Cause,
    },
    /// It holds only until the application ends.
    #[error("Which plugins are turned off or removed was not saved: {0}")]
    NotSaved(#[source] Arc<io::Error>),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        matches!(self, Self::Unknown(_) | Self::NoFolder(_))
    }
}

impl Error {
    pub(crate) fn not_installed(name: String, source: anyhow::Error) -> Self {
        let source = Arc::from(source.into_boxed_dyn_error());
        Self::NotInstalled { name, source }
    }

    pub(crate) fn not_removed(name: String, source: anyhow::Error) -> Self {
        let source = Arc::from(source.into_boxed_dyn_error());
        Self::NotRemoved { name, source }
    }
}

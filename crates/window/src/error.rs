use std::io;
use std::sync::Arc;

/// Why the window cannot do something that is not up to one of the parts, or why it cannot be put together.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// There is no workspace to do it over.
    #[error("Choose a workspace first")]
    NothingSelected,
    /// The system has not shown its dialog.
    #[error("The dialog did not open")]
    NoDialog(#[source] Arc<io::Error>),
    /// The layout of the last run cannot be read, or that of this one kept.
    #[error("The layout of the window cannot be read or kept")]
    Database(#[from] db::Error),
    /// What was kept is no layout.
    #[error("The layout of the window is broken")]
    Broken(#[source] Arc<serde_json::Error>),
    /// The home folder does not have what the workflows need.
    #[error("The folder of workflows cannot be used")]
    Folder(#[source] Arc<io::Error>),
    /// The runs cannot be read.
    #[error("The workflows cannot be used")]
    Workflows(#[source] workflow::Error),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        matches!(self, Self::NothingSelected)
    }
}

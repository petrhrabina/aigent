use std::io;

/// Why Aigent cannot start.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("The log cannot be written")]
    Log(#[source] io::Error),
    #[error("The home folder of Aigent cannot be used")]
    Home(#[source] io::Error),
    #[error("The folder for grammars cannot be made")]
    Grammars(#[source] io::Error),
    #[error("The folders for pages cannot be made")]
    Pages(#[source] io::Error),
    #[error(transparent)]
    Database(#[from] db::Error),
    #[error(transparent)]
    Page(#[from] page::Error),
    #[error(transparent)]
    Threads(#[from] thread::Error),
    #[error(transparent)]
    Backend(#[from] domain::BackendError),
}

//! Why a terminal does not run.

use std::io;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("the library of Ghostty has failed: {0}")]
    Library(#[from] libghostty_vt::Error),
    #[error("the shell does not start: {0:#}")]
    Shell(anyhow::Error),
    #[error("the system gives no thread: {0}")]
    Thread(io::Error),
}

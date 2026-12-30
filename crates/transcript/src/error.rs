use std::sync::Arc;

/// Why there is no patch of an edit.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// They were too large for Claude Code to keep.
    #[error("The conversation does not have the texts of this edit")]
    NoTexts,
    /// The texts cannot be compared.
    #[error("The edit cannot be shown")]
    NotCompared(#[from] Arc<git2::Error>),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        matches!(self, Self::NoTexts)
    }
}

//! Why a plugin or a language server has not answered as it was asked.

/// An error by the protocol, of the server itself or of who asks it here.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct RpcError {
    /// The number that the protocol has for the kind of the error, 0 for those from here.
    pub code: i64,
    /// In words.
    pub message: String,
}

impl RpcError {
    /// The error of a request that nobody is there to answer any more.
    pub(crate) const HAS_STOPPED: &str = "the plugin or language server has stopped";

    /// The error of a request made while no plugin is installed.
    pub(crate) const NO_PLUGIN: &str = "no available plugin could make a callback, because the plugins list is empty";

    /// The error of a request to a server that has not said it answers that method, or not for
    /// that document.
    pub(crate) const NOT_CAPABLE: &str = "server not capable";

    /// The error of a request a server answered with `null`: it has nothing to say there.
    pub const NOTHING: &str = "the server has nothing to say";

    /// What the Language Server Protocol names `RequestCancelled`, `ContentModified` and
    /// `ServerCancelled`: the text or the server's state changed under the request.
    const OUTDATED: [i64; 3] = [Self::CANCELLED, -32801, -32802];

    /// The code of a request that was given up before its answer came.
    const CANCELLED: i64 = -32800;

    /// Of a request that was given up.
    #[must_use]
    pub fn cancelled() -> Self {
        Self {
            code: Self::CANCELLED,
            message: "the request was given up".to_string(),
        }
    }

    /// Whether the answer would speak of a text or a state that is no more, so asking again can help.
    #[must_use]
    pub(crate) fn is_outdated(&self) -> bool {
        Self::OUTDATED.contains(&self.code)
    }

    /// Whether the request ended so in ordinary use, with nothing wrong: no server has the
    /// feature or something to say, or the request is outdated. Why a server stopped is logged
    /// where it stops.
    #[must_use]
    pub fn is_expected(&self) -> bool {
        self.is_outdated()
            || [
                Self::HAS_STOPPED,
                Self::NO_PLUGIN,
                Self::NOT_CAPABLE,
                Self::NOTHING,
            ]
            .contains(&self.message.as_str())
    }
}

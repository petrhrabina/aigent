use std::fmt;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use rpc::RpcError;

/// Why git did not do what it was asked for.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The folder is gone.
    #[error("The folder {} does not exist", .0.display())]
    NoFolder(PathBuf),
    /// git, a hook or a rule does not allow it.
    #[error("{reason}")]
    Refused {
        /// In a sentence without its full stop.
        reason: String,
        /// All that git and the hooks have written, when it is more than the reason.
        #[source]
        said: Option<Said>,
    },
    /// It has gone wrong.
    #[error("{what}")]
    Failed {
        /// What was not done, in words for the user.
        what: String,
        /// Why.
        source: Arc<dyn std::error::Error + Send + Sync>,
    },
}

/// All that git and the hooks have written before the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said(String);

impl fmt::Display for Said {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Said {}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        matches!(self, Self::Refused { .. })
    }
}

impl Error {
    /// A rule does not allow it.
    pub fn refused(reason: impl Into<String>) -> Self {
        Self::Refused {
            reason: reason.into(),
            said: None,
        }
    }

    /// `what` was not done, as `source` says.
    pub fn failed(
        what: impl Into<String>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::Failed {
            what: what.into(),
            source: Arc::new(source),
        }
    }

    /// `what` the proxy has not done. git says the reason of a refusal last, the lines before it are in
    /// the cause.
    #[must_use]
    pub fn of_answer(what: &str, error: root::Error) -> Self {
        match error {
            root::Error::Folder { cwd, source }
                if source.kind() == ErrorKind::NotFound =>
            {
                Self::NoFolder(cwd)
            }
            root::Error::Refused(error)
                if error.code == RpcError::REFUSED_BY_GIT =>
            {
                let lines = error.message.lines().map(str::trim);
                let mut lines = lines.filter(|line| !line.is_empty());
                let reason = lines.next_back().unwrap_or(what).to_string();
                let is_all = lines.next().is_none();
                Self::Refused {
                    reason,
                    said: (!is_all).then_some(Said(error.message)),
                }
            }
            error => Self::failed(what, error),
        }
    }
}

#[cfg(test)]
mod tests {
    use loadable::causes;

    use super::*;

    #[test]
    fn the_reason_of_git_is_its_last_line_and_the_rest_the_cause() {
        let refused = |message: &str| {
            let error = RpcError {
                code: RpcError::REFUSED_BY_GIT,
                message: message.to_string(),
            };
            let error = Error::of_answer("No commit", root::Error::Refused(error));
            assert!(matches!(error, Error::Refused { .. }));
            (error.to_string(), causes(&error))
        };
        assert_eq!(refused("one\n"), ("one".into(), vec![]));
        let all = "test a\ntest b failed\n\n";
        let expected = ("test b failed".into(), vec![all.to_string()]);
        assert_eq!(refused(all), expected);
        assert_eq!(refused(""), ("No commit".into(), vec![]));

        let ended = Error::of_answer("No commit", root::Error::Ended);
        assert_eq!(ended.to_string(), "No commit");
        assert_eq!(causes(&ended), ["the proxy of the folder has ended"]);
    }
}

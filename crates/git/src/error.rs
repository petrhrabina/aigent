use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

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

/// The words of git: all that it and the hooks have written before the end, or why it has failed.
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

    /// git has ended with an error and has written this. It says the reason last, the lines before it are in
    /// the cause.
    pub(crate) fn said(all: String) -> Self {
        let lines = all.lines().map(str::trim);
        let mut lines = lines.filter(|line| !line.is_empty());
        let reason = lines
            .next_back()
            .unwrap_or("git has refused it")
            .to_string();
        let is_all = lines.next().is_none();
        Self::Refused {
            reason,
            said: (!is_all).then_some(Said(all)),
        }
    }

    /// `what` was not done, and `error` says why. One that is a refusal, or a folder that is gone, stays
    /// that, with what the error adds before it.
    #[must_use]
    pub fn of(what: &str, error: &anyhow::Error) -> Self {
        let mut words = Vec::new();
        for cause in error.chain() {
            match cause.downcast_ref::<Self>() {
                Some(Self::NoFolder(cwd)) => return Self::NoFolder(cwd.clone()),
                Some(Self::Refused { reason, said }) => {
                    words.push(reason.clone());
                    let (reason, said) = (words.join(": "), said.clone());
                    return Self::Refused { reason, said };
                }
                Some(Self::Failed { .. }) | None => {}
            }
            words.push(match cause.downcast_ref::<git2::Error>() {
                // It would add its class and code, which say nothing to a reader.
                Some(error) => error.message().to_string(),
                None => cause.to_string(),
            });
        }
        Self::failed(what, Said(words.join(": ")))
    }
}

#[cfg(test)]
mod tests {
    use anyhow::{Context, anyhow};
    use loadable::causes;

    use super::*;

    #[test]
    fn the_reason_of_git_is_its_last_line_and_the_rest_the_cause() {
        let refused = |message: &str| {
            let error = Error::said(message.to_string());
            assert!(matches!(error, Error::Refused { .. }));
            (error.to_string(), causes(&error))
        };
        assert_eq!(refused("one\n"), ("one".into(), vec![]));
        let all = "test a\ntest b failed\n\n";
        let expected = ("test b failed".into(), vec![all.to_string()]);
        assert_eq!(refused(all), expected);
    }

    #[test]
    fn a_refusal_stays_one_and_the_rest_has_its_words() {
        let refused: anyhow::Result<()> = Err(Error::refused("it is locked").into());
        let refused = refused.context("a cannot be removed").unwrap_err();
        let refused = Error::of("Nothing was done", &refused);
        assert!(matches!(refused, Error::Refused { .. }));
        assert_eq!(refused.to_string(), "a cannot be removed: it is locked");

        let broken = git2::Error::from_str("the disk is broken");
        let failed = Error::of("Nothing was done", &anyhow!(broken).context("a"));
        assert!(matches!(failed, Error::Failed { .. }));
        assert_eq!(failed.to_string(), "Nothing was done");
        assert_eq!(causes(&failed), ["a: the disk is broken"]);
    }
}

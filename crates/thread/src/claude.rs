//! Which Claude Code is used, how long is waited for it, and its errors in words for the user.

use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{RecvTimeoutError, bounded};
use futures::executor::block_on;

/// Which Claude Code to use and how. The defaults are those of the person.
#[derive(Clone, Debug)]
pub struct ClaudeSettings {
    /// The program, otherwise it is looked for.
    pub program: Option<PathBuf>,
    /// Added to the environment of Claude Code.
    pub env: Vec<(OsString, OsString)>,
    /// How long the Claude of a thread that nobody looks at and that does nothing keeps running. After
    /// five minutes the API forgets what it has read already, so there is nothing more to be gained
    /// by it, and it holds hundreds of megabytes. The next message starts it in half a second.
    pub idle: Duration,
}

impl Default for ClaudeSettings {
    fn default() -> Self {
        Self {
            program: None,
            env: Vec::new(),
            idle: Duration::from_mins(5),
        }
    }
}

/// Why a call of Claude has no result.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Fault {
    #[error(transparent)]
    Claude(#[from] claude_agent::Error),
    #[error("there was no answer in {} s", .0.as_secs())]
    Late(Duration),
}

impl Fault {
    /// Whether the other side is gone, so that a new one could answer.
    pub fn is_end(&self) -> bool {
        matches!(self, Self::Claude(claude_agent::Error::Ended))
    }

    /// The error for the user, with what to do when that is known. `what` failed.
    pub fn told(self, what: &str) -> crate::Error {
        let message = match &self {
            Self::Claude(claude_agent::Error::NotInstalled) => {
                return crate::Error::NotInstalled;
            }
            Self::Claude(claude_agent::Error::Refused(reason)) if is_too_old(reason) => {
                "Claude Code is too old for Aigent. Run `claude update` in a terminal and try again"
                    .to_string()
            }
            Self::Claude(claude_agent::Error::Ended) => format!("{what}. Claude has ended, try again"),
            Self::Late(_) => format!("{what}. Claude does not answer, try again"),
            Self::Claude(_) => what.to_string(),
        };
        // The cause is told only by its own words, `Fault` adds nothing to them.
        crate::Error::claude(message, self)
    }
}

/// The SDK says it in more ways, by what an older Claude Code did not understand.
fn is_too_old(reason: &str) -> bool {
    ["too old", "or newer: update", "unknown option"]
        .iter()
        .any(|it| reason.contains(it))
}

/// The first start unpacks a program of 75 MB.
pub(crate) const START: Duration = Duration::from_secs(30);

/// Waits for the answer, not longer than `limit`.
pub(crate) fn within<T: Send + 'static>(
    limit: Duration,
    answer: impl Future<Output = Result<T, claude_agent::Error>> + Send + 'static,
) -> Result<T, Fault> {
    let (sender, received) = bounded(1);
    thread::Builder::new()
        .name("wait for Claude".into())
        .spawn(move || {
            if sender.send(block_on(answer)).is_err() {
                tracing::warn!("Claude has answered after the time limit");
            }
        })
        .map_err(claude_agent::Error::Start)?;
    match received.recv_timeout(limit) {
        Ok(answer) => Ok(answer?),
        Err(RecvTimeoutError::Timeout) => Err(Fault::Late(limit)),
        // The thread has panicked, which is in the journal.
        Err(RecvTimeoutError::Disconnected) => {
            Err(claude_agent::Error::Ended.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn an_error_says_what_to_do() {
        let refused =
            |text: &str| Fault::Claude(claude_agent::Error::Refused(text.into()));
        for (fault, expected) in [
            (
                Fault::Claude(claude_agent::Error::NotInstalled),
                "https://claude.com/claude-code",
            ),
            (
                refused(
                    "This Claude Code (version 1.0) is too old to read MCP servers",
                ),
                "claude update",
            ),
            (
                refused("exited with code 1: error: unknown option '--x'"),
                "claude update",
            ),
            (refused("the disk is full"), "It failed"),
            (Fault::Claude(claude_agent::Error::Ended), "try again"),
            (Fault::Late(Duration::from_secs(3)), "does not answer"),
        ] {
            let error = fault.told("It failed");
            assert!(error.to_string().contains(expected), "{error}");
        }
        let error = refused("the disk is full").told("It failed");
        assert_eq!(loadable::causes(&error), ["the disk is full"]);
    }

    #[test]
    fn nobody_waits_for_ever() {
        let started = Instant::now();
        let limit = Duration::from_millis(50);
        let never = within::<()>(limit, futures::future::pending());
        assert!(matches!(never, Err(Fault::Late(_))));
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}

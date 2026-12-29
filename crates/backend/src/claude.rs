//! Claude Code of the one account: when it starts, how long is waited for it, and its errors in words
//! for the user.

use std::env;
use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use claude_agent::{Claude, Error, Settings};
use crossbeam_channel::{RecvTimeoutError, bounded};
use domain::{BackendError, Profile, ProfileId};
use futures::executor::block_on;
use parking_lot::Mutex;

use crate::configuration::Configured;

/// The variable of Claude Code with the folder of its settings and conversations.
const CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// The id of the one account there is now.
pub(crate) const PROFILE: &str = "main";

/// Which Claude Code to use and how. The defaults are those of the person.
#[derive(Clone, Debug)]
pub struct ClaudeSettings {
    /// The program, otherwise it is looked for.
    pub program: Option<PathBuf>,
    /// Added to the environment of Claude Code.
    pub env: Vec<(OsString, OsString)>,
    /// Nothing starts until it is set: Claude Code needs the environment of the login shell.
    pub environment: Arc<OnceLock<()>>,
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
            environment: Arc::new(OnceLock::from(())),
            idle: Duration::from_secs(5 * 60),
        }
    }
}

/// Why a call of Claude has no result.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Fault {
    #[error(transparent)]
    Claude(#[from] Error),
    #[error("there was no answer in {} s", .0.as_secs())]
    Late(Duration),
}

impl Fault {
    /// Whether the other side is gone, so that a new one could answer.
    pub fn is_end(&self) -> bool {
        matches!(self, Self::Claude(Error::Ended))
    }

    /// The error for the user, with what to do when that is known. `what` failed.
    pub fn told(self, what: &str) -> BackendError {
        let message = match &self {
            Self::Claude(Error::NotInstalled) => {
                return BackendError::refused(
                    "Claude Code is not installed. Install it from https://claude.com/claude-code \
                     and try again",
                );
            }
            Self::Claude(Error::Refused(reason)) if is_too_old(reason) => {
                "Claude Code is too old for Aigent. Run `claude update` in a terminal and try again"
                    .to_string()
            }
            Self::Claude(Error::Ended) => format!("{what}. Claude has ended, try again"),
            Self::Late(_) => format!("{what}. Claude does not answer, try again"),
            Self::Claude(_) => what.to_string(),
        };
        // The cause is told only by its own words, `Fault` adds nothing to them.
        BackendError::failed(message, self)
    }
}

/// The SDK says it in more ways, by what an older Claude Code did not understand.
fn is_too_old(reason: &str) -> bool {
    ["too old", "or newer: update", "unknown option"]
        .iter()
        .any(|it| reason.contains(it))
}

pub(crate) struct Account {
    pub settings: ClaudeSettings,
    /// Where the user can have chosen the program.
    configured: Option<Arc<Configured>>,
    /// One for all threads. The number tells it from the one that was here before it.
    running: Mutex<(u64, Option<Claude>)>,
}

impl Account {
    pub fn new(
        settings: ClaudeSettings,
        configured: Option<Arc<Configured>>,
    ) -> Self {
        Self {
            settings,
            configured,
            running: Mutex::new((0, None)),
        }
    }

    /// The account as the window shows it, by the folder of its settings.
    pub fn profile(&self) -> Profile {
        self.settings.environment.wait();
        let given = self
            .settings
            .env
            .iter()
            .find(|(name, _)| name == CONFIG_DIR);
        let folder = given
            .map(|(_, value)| value.clone())
            .or_else(|| env::var_os(CONFIG_DIR))
            .filter(|it| !it.is_empty())
            .map(PathBuf::from);
        let home = env::home_dir();
        let name = match (&folder, &home) {
            (None, _) => ".claude".to_string(),
            (Some(folder), Some(home)) => folder
                .strip_prefix(home)
                .unwrap_or(folder)
                .display()
                .to_string(),
            (Some(folder), None) => folder.display().to_string(),
        };
        Profile {
            id: ProfileId::new(PROFILE),
            name,
        }
    }

    /// Asks Claude, and starts it when it does not run. When it turns out that it has ended, another
    /// one is started and asked once more, so the call must not mind being made twice.
    pub fn call<T, F>(
        &self,
        limit: Duration,
        call: impl Fn(Claude) -> F,
    ) -> Result<T, Fault>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        let (number, claude) = self.running()?;
        let answer = within(limit, call(claude));
        let Err(fault) = answer else { return answer };
        if !fault.is_end() {
            return Err(fault);
        }
        self.forget(number);
        let (number, claude) = self.running()?;
        let answer = within(limit, call(claude));
        if answer.as_ref().is_err_and(Fault::is_end) {
            self.forget(number);
        }
        answer
    }

    /// The one that runs, for whoever asks it by themselves.
    pub fn claude(&self) -> Result<Claude, Fault> {
        let (number, claude) = self.running()?;
        if !claude.has_ended() {
            return Ok(claude);
        }
        self.forget(number);
        Ok(self.running()?.1)
    }

    fn running(&self) -> Result<(u64, Claude), Fault> {
        self.settings.environment.wait();
        // Whoever comes meanwhile waits for the same start.
        let mut running = self.running.lock();
        if let (number, Some(claude)) = &*running {
            return Ok((*number, claude.clone()));
        }
        let settings = Settings {
            claude_code: self.program(),
            env: self.settings.env.clone(),
        };
        let claude = within(START, Claude::start(settings))?;
        let number = running.0 + 1;
        *running = (number, Some(claude.clone()));
        tracing::info!(number, "Claude starts");
        Ok((number, claude))
    }

    /// The program to start, `None` is the one that is found.
    fn program(&self) -> Option<PathBuf> {
        let configured = self.configured.as_ref().map(|it| it.now());
        let chosen = configured
            .as_ref()
            .map(|it| it.settings.claude.program.trim());
        let chosen = chosen.filter(|it| !it.is_empty()).map(PathBuf::from);
        chosen.or_else(|| self.settings.program.clone())
    }

    fn forget(&self, number: u64) {
        let mut running = self.running.lock();
        if running.0 == number {
            tracing::warn!(number, "Claude has ended, the next use starts it again");
            running.1 = None;
        }
    }
}

/// The first start unpacks a program of 75 MB.
const START: Duration = Duration::from_secs(30);

/// Waits for the answer, not longer than `limit`.
pub(crate) fn within<T: Send + 'static>(
    limit: Duration,
    answer: impl Future<Output = Result<T, Error>> + Send + 'static,
) -> Result<T, Fault> {
    let (sender, received) = bounded(1);
    thread::Builder::new()
        .name("wait for Claude".into())
        .spawn(move || {
            if sender.send(block_on(answer)).is_err() {
                tracing::warn!("Claude has answered after the time limit");
            }
        })
        .map_err(Error::Start)?;
    match received.recv_timeout(limit) {
        Ok(answer) => Ok(answer?),
        Err(RecvTimeoutError::Timeout) => Err(Fault::Late(limit)),
        // The thread has panicked, which is in the journal.
        Err(RecvTimeoutError::Disconnected) => Err(Error::Ended.into()),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn an_error_says_what_to_do() {
        let refused = |text: &str| Fault::Claude(Error::Refused(text.into()));
        for (fault, expected) in [
            (
                Fault::Claude(Error::NotInstalled),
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
            (Fault::Claude(Error::Ended), "try again"),
            (Fault::Late(Duration::from_secs(3)), "does not answer"),
        ] {
            let error = fault.told("It failed");
            assert!(error.message.contains(expected), "{error}");
        }
        let error = refused("the disk is full").told("It failed");
        assert_eq!(error.causes(), ["the disk is full"]);
    }

    #[test]
    fn nobody_waits_for_ever() {
        let started = Instant::now();
        let limit = Duration::from_millis(50);
        let never = within::<()>(limit, futures::future::pending());
        assert!(matches!(never, Err(Fault::Late(_))));
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn nothing_starts_before_the_environment_is_known() {
        let environment = Arc::new(OnceLock::new());
        let account = Arc::new(Account::new(
            ClaudeSettings {
                env: vec![(CONFIG_DIR.into(), "/somewhere/claude".into())],
                environment: environment.clone(),
                ..ClaudeSettings::default()
            },
            None,
        ));
        let (sender, told) = bounded(1);
        thread::spawn(move || sender.send(account.profile().name).unwrap());
        assert!(told.recv_timeout(Duration::from_millis(100)).is_err());
        environment.set(()).unwrap();
        let name = told.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(name, "/somewhere/claude");
    }
}

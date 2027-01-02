use std::{ffi::OsString, path::PathBuf, sync::Arc, thread};

use futures::channel::oneshot;
use process::Environment;
use serde_json::json;

use crate::{
    About, Conversations, Error, Events, Options, Result, Session, dropped, program,
    sidecar::Sidecar,
};

/// Claude Code on this computer. One is enough for the whole application: it runs any number of
/// conversations at once, and its clones share one process.
#[derive(Clone)]
pub struct Claude {
    pub(crate) sidecar: Sidecar,
    claude_code: Arc<PathBuf>,
}

/// Which Claude Code to use and how. The defaults are right for one account.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// The program `claude`. Otherwise it is looked for in `PATH` and where installers put it.
    pub claude_code: Option<PathBuf>,
    /// What Claude Code gets, and where it is looked for.
    pub environment: Environment,
    /// Added to the environment. Another account is another [`Claude`] with its own
    /// `CLAUDE_CONFIG_DIR`.
    pub env: Vec<(OsString, OsString)>,
    /// Taken out of the environment.
    pub unset: Vec<OsString>,
}

impl Claude {
    /// Starts the process with the SDK, which takes some milliseconds. Claude Code itself starts
    /// with each conversation.
    ///
    /// # Errors
    ///
    /// [`Error::NotInstalled`](crate::Error::NotInstalled) without Claude Code,
    /// [`Error::Start`](crate::Error::Start) when the program with the SDK cannot be unpacked or
    /// started, and [`Error::Version`](crate::Error::Version) when it is of another version.
    pub async fn start(settings: Settings) -> Result<Self> {
        let (sender, prepared) = oneshot::channel();

        // The first start unpacks the sidecar, which would block the thread of the caller.
        thread::spawn(move || {
            dropped::unsent(
                sender.send(prepare(settings)),
                "the start was given up before the sidecar was ready",
            );
        });

        let (command, claude_code) = prepared.await.map_err(|_| Error::Ended)??;

        Ok(Self {
            sidecar: Sidecar::start(command).await?,
            claude_code: Arc::new(claude_code),
        })
    }

    /// Starts Claude Code. Returns the session, its events, and what Claude Code said about itself.
    ///
    /// Claude Code needs a tenth to a half of a second to start. Open the session as soon as the user
    /// opens a panel, not when they send the first message, and the wait disappears.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when Claude Code does not start with these
    /// options. [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn open(
        &self,
        mut options: Options,
    ) -> Result<(Session, Events, About)> {
        options
            .other
            .entry("pathToClaudeCodeExecutable")
            .or_insert_with(|| json!(self.claude_code.to_string_lossy()));

        Session::open(self.sidecar.clone(), options).await
    }

    /// Whether the process with the SDK has ended, so that nothing more can be asked and a new
    /// [`Claude`] has to be started.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        self.sidecar.has_ended()
    }

    /// Conversations stored on this computer: those of one project, or all of them.
    pub fn conversations(
        &self,
        project: impl Into<Option<PathBuf>>,
    ) -> Conversations {
        Conversations::new(self.sidecar.clone(), project.into())
    }
}

fn prepare(settings: Settings) -> Result<(std::process::Command, PathBuf)> {
    let claude_code = settings
        .claude_code
        .or_else(|| program::claude_code(&settings.environment))
        .ok_or(Error::NotInstalled)?;
    let mut command = settings.environment.command(program::sidecar()?);

    command.envs(settings.env);
    for name in settings.unset {
        command.env_remove(name);
    }

    Ok((command, claude_code))
}

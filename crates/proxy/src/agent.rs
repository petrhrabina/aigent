//! The coding agent of the workspace: the proxy owns its process, like the terminals', so it
//! runs where the files are, also for a remote workspace.
//!
//! The Agent panel sends [`AgentRequest`]s; each is handed to a [`LocalBackend`], which runs
//! the agent on its own threads and never blocks the dispatcher. Everything the agent does goes
//! back to the panel as [`AgentEvent`]s, in order.

use std::path::{Path, PathBuf};

use agent::{
    AgentBackend, AgentEvent, AgentRequest, AgentStart, LocalBackend,
    LocalBackendOptions,
};
use rpc::core::CoreRpcHandler;

/// The agent of a workspace and the way its events take to the app.
pub struct AgentHost {
    core_rpc: CoreRpcHandler,
    /// Made by the first request; an app that never opens the panel starts no thread.
    backend: Option<LocalBackend>,
}

impl AgentHost {
    /// An agent host that reports through `core_rpc`. Nothing is started.
    pub fn new(core_rpc: CoreRpcHandler) -> Self {
        Self {
            core_rpc,
            backend: None,
        }
    }

    /// Carries out a request of the panel for the workspace at `workspace`. Returns at once:
    /// the answer comes as events.
    pub fn handle(&mut self, request: AgentRequest, workspace: Option<&Path>) {
        let request = match request {
            AgentRequest::Start(start) => {
                AgentRequest::Start(start_here(start, workspace, home_dir()))
            }
            other => other,
        };
        if let Some(backend) = self.backend() {
            backend.send(request);
            return;
        }
        // The thread of the backend could not be started, so nothing answers.
        match request {
            AgentRequest::Start(_) => {
                self.core_rpc.agent_event(AgentEvent::StartFailed {
                    message: "the editor could not start a thread for the agent"
                        .to_string(),
                })
            }
            other => tracing::warn!("agent: no backend for {other:?}"),
        }
    }

    /// Stops the agent, if one runs: its input is closed, and it is killed with what it started
    /// if it has not left after a grace period. Does not wait for it.
    pub fn shutdown(&mut self) {
        if let Some(backend) = self.backend.take() {
            tracing::info!("agent: stopping the agent, the workspace closes");
            backend.stop();
            // The last handle goes here; the backend's thread ends once the agent has.
        }
    }

    fn backend(&mut self) -> Option<&LocalBackend> {
        if self.backend.is_none() {
            let core_rpc = self.core_rpc.clone();
            let options = LocalBackendOptions {
                client_info: acp::Implementation::new("aigent", meta::VERSION),
                ..LocalBackendOptions::default()
            };
            match LocalBackend::spawn_without_command(options, move |event| {
                core_rpc.agent_event(event)
            }) {
                Ok(backend) => self.backend = Some(backend),
                Err(err) => {
                    tracing::error!(
                        "agent: could not start the backend thread: {err}"
                    )
                }
            }
        }
        self.backend.as_ref()
    }
}

/// The home directory of the user the proxy runs as.
fn home_dir() -> Option<PathBuf> {
    directories::UserDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

/// The start request as this machine runs it: in the workspace's folder (in `home` without a
/// workspace), with `~` in the program's path as `home`.
///
/// The app cannot do either: the folder and the home directory of a remote workspace are the
/// proxy's.
fn start_here(
    mut start: AgentStart,
    workspace: Option<&Path>,
    home: Option<PathBuf>,
) -> AgentStart {
    if let Some(folder) = workspace.or(home.as_deref()) {
        start.cwd = folder.to_path_buf();
    }
    if let Some(command) = &mut start.command {
        command.program = expand_home(&command.program, home.as_deref());
    }
    start
}

/// `~` and `~/rest` as the home directory and a path in it. Any other path stays as it is: a
/// bare name is looked up in `PATH` when the program is started.
fn expand_home(program: &Path, home: Option<&Path>) -> PathBuf {
    let Some(home) = home else {
        return program.to_path_buf();
    };
    match program.strip_prefix("~") {
        Ok(rest) if rest.as_os_str().is_empty() => home.to_path_buf(),
        Ok(rest) => home.join(rest),
        Err(_) => program.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };

    use acp::{AgentCommand, Event};
    use agent::{AgentEvent, AgentRequest, AgentStart};
    use rpc::{
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        proxy::{ProxyHandler, ProxyNotification, ProxyRpcHandler},
    };

    use super::{expand_home, start_here};
    use crate::dispatch::Dispatcher;

    #[test]
    fn a_tilde_in_the_program_is_the_home_directory() {
        let home = Some(Path::new("/home/me"));
        let expanded = |program: &str| expand_home(Path::new(program), home);
        assert_eq!(expanded("~/bin/agent"), PathBuf::from("/home/me/bin/agent"));
        assert_eq!(expanded("~"), PathBuf::from("/home/me"));
        // A name is left for the lookup in `PATH`, and so is all that only looks like home.
        assert_eq!(
            expanded("claude-agent-acp"),
            PathBuf::from("claude-agent-acp")
        );
        assert_eq!(expanded("/opt/agent"), PathBuf::from("/opt/agent"));
        assert_eq!(expanded("~other/agent"), PathBuf::from("~other/agent"));
        assert_eq!(expanded("bin/~/agent"), PathBuf::from("bin/~/agent"));
        assert_eq!(
            expand_home(Path::new("~/agent"), None),
            PathBuf::from("~/agent"),
            "without a home directory the path is tried as written"
        );
    }

    #[test]
    fn the_agent_starts_in_the_workspace_or_at_home() {
        let start = || {
            AgentStart::new("/from/the/app")
                .with_command(AgentCommand::new("~/agent").arg("~/kept"))
        };
        let home = Some(PathBuf::from("/home/me"));

        let here = start_here(start(), Some(Path::new("/work")), home.clone());
        assert_eq!(here.cwd, PathBuf::from("/work"));
        let command = here.command.unwrap();
        assert_eq!(command.program, PathBuf::from("/home/me/agent"));
        assert_eq!(command.args, ["~/kept"], "only the program is a path");
        assert_eq!(
            command.cwd, None,
            "the backend runs it in the folder of the start"
        );

        let at_home = start_here(start(), None, home);
        assert_eq!(at_home.cwd, PathBuf::from("/home/me"));

        let nowhere = start_here(start(), None, None);
        assert_eq!(nowhere.cwd, PathBuf::from("/from/the/app"));
    }

    /// The agent events the app is sent until one is `last`.
    fn events_until(
        core_rpc: &CoreRpcHandler,
        last: impl Fn(&AgentEvent) -> bool,
    ) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        loop {
            let rpc = core_rpc
                .rx()
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|err| panic!("{err} after {events:?}"));
            let CoreRpc::Notification(rpc) = rpc else {
                continue;
            };
            if let CoreNotification::AgentEvent { event } = *rpc {
                let done = last(&event);
                events.push(event);
                if done {
                    return events;
                }
            }
        }
    }

    #[test]
    fn a_program_that_is_not_there_fails_the_start_and_leaves_the_proxy_running() {
        // A proxy with no workspace, so with no plugins and no watcher.
        let core_rpc = CoreRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        let start = AgentStart::new("/elsewhere")
            .with_command(AgentCommand::new("~/no-such-agent-program-xyz"));
        dispatcher.handle_notification(ProxyNotification::AgentRequest {
            request: AgentRequest::Start(start),
        });
        let events = events_until(&core_rpc, |event| {
            matches!(event, AgentEvent::StartFailed { .. })
        });
        let Some(AgentEvent::StartFailed { message }) = events.last() else {
            panic!("{events:?}");
        };
        assert!(
            message.contains("no-such-agent-program-xyz") && !message.contains('~'),
            "the program is named by its expanded path: {message}"
        );

        // A stop with no agent is answered too, and the shutdown has nothing to wait for.
        dispatcher.handle_notification(ProxyNotification::AgentRequest {
            request: AgentRequest::Stop,
        });
        let events = events_until(&core_rpc, |event| {
            matches!(event, AgentEvent::Acp(Event::Exited { .. }))
        });
        assert_eq!(
            events,
            [AgentEvent::Acp(Event::Exited {
                status: None,
                expected: true
            })]
        );
        dispatcher.handle_notification(ProxyNotification::Shutdown {});
    }
}

//! The bridge of the workspace: the proxy owns its process, like the terminals', so it ends
//! with them.
//!
//! The app sends requests; the first one starts the bridge, and so does the first one after it
//! ended. [`bridge::Client`] does that on threads of its own and never blocks the dispatcher.
//! The answers and what the bridge tells go back to the app as [`Event`]s, in order.

use std::path::{Path, PathBuf};

use bridge::{Client, Command, Event, Launch, Program, Request, RpcError};
use rpc::core::CoreRpcHandler;
use serde_json::Value;

/// The bridge of a workspace and the way its events take to the app.
pub(crate) struct BridgeHost {
    core_rpc: CoreRpcHandler,
    /// Made by the first request; an app that needs no bridge starts no thread.
    client: Option<Client>,
}

impl BridgeHost {
    /// A bridge host that reports through `core_rpc`. Nothing is started.
    pub(crate) fn new(core_rpc: CoreRpcHandler) -> Self {
        Self {
            core_rpc,
            client: None,
        }
    }

    /// Sends `request` to the bridge of the workspace at `workspace`, started by `command` when
    /// it does not run. Returns at once: the answer comes as an event.
    pub(crate) fn send(
        &mut self,
        command: Command,
        request: Request,
        workspace: Option<&Path>,
    ) {
        let launch = launch_here(command, workspace, home_dir());
        match self.client() {
            Ok(client) => client.send(launch, request),
            Err(err) => {
                tracing::error!("bridge: could not start its thread: {err}");
                self.core_rpc.bridge_event(Event::Response {
                    id: request.id,
                    result: Err(RpcError::new(
                        RpcError::CONNECTION_CLOSED,
                        "the editor could not start a thread for the bridge",
                    )),
                });
            }
        }
    }

    /// Answers what the bridge asked under `id`.
    pub(crate) fn answer(&self, id: u64, answer: Value) {
        match &self.client {
            Some(client) => client.answer(id, Ok(answer)),
            None => tracing::warn!("bridge: no bridge asked {id}"),
        }
    }

    /// Stops the bridge, if one runs: its input is closed, and it is killed with what it
    /// started if it has not left after a grace period. Does not wait for it.
    pub(crate) fn shutdown(&mut self) {
        if self.client.take().is_some() {
            tracing::info!("bridge: stopping the bridge, the workspace closes");
        }
    }

    fn client(&mut self) -> std::io::Result<&Client> {
        let client = match self.client.take() {
            Some(client) => client,
            None => {
                let core_rpc = self.core_rpc.clone();
                let program = Program {
                    name: "Aigent".to_string(),
                    version: meta::VERSION.to_string(),
                };
                Client::new(program, move |event| core_rpc.bridge_event(event))?
            }
        };
        Ok(self.client.insert(client))
    }
}

/// How this machine starts the bridge: in the workspace's folder (in `home` without a
/// workspace), with `~` in the program's path and at the start of an argument as `home`.
///
/// The app does not do it, because the open folder is the proxy's.
fn launch_here(
    mut command: Command,
    workspace: Option<&Path>,
    home: Option<PathBuf>,
) -> Launch {
    let home = home.as_deref();
    command.program = expand_home(&command.program, home);
    for arg in &mut command.args {
        if arg.starts_with('~') {
            *arg = expand_home(Path::new(arg), home).display().to_string();
        }
    }
    let workspace = workspace.or(home).unwrap_or(Path::new("/")).to_path_buf();
    command.cwd = Some(workspace.clone());
    Launch { command, workspace }
}

/// The home directory of the user the proxy runs as.
fn home_dir() -> Option<PathBuf> {
    directories::UserDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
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

    use bridge::{Command, Event, Request, agent::Profiles};
    use rpc::{
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        proxy::{ProxyHandler, ProxyNotification, ProxyRpcHandler},
    };

    use super::{expand_home, launch_here};
    use crate::dispatch::Dispatcher;

    #[test]
    fn a_tilde_in_the_program_is_the_home_directory() {
        let home = Some(Path::new("/home/me"));
        let expanded = |program: &str| expand_home(Path::new(program), home);
        assert_eq!(expanded("~/bin/bun"), PathBuf::from("/home/me/bin/bun"));
        assert_eq!(expanded("~"), PathBuf::from("/home/me"));
        // A name is left for the lookup in `PATH`, and so is all that only looks like home.
        assert_eq!(expanded("bun"), PathBuf::from("bun"));
        assert_eq!(expanded("/opt/bun"), PathBuf::from("/opt/bun"));
        assert_eq!(expanded("~other/bun"), PathBuf::from("~other/bun"));
        assert_eq!(expanded("bin/~/bun"), PathBuf::from("bin/~/bun"));
        assert_eq!(
            expand_home(Path::new("~/bun"), None),
            PathBuf::from("~/bun"),
            "without a home directory the path is tried as written"
        );
    }

    #[test]
    fn the_bridge_starts_in_the_workspace_or_at_home() {
        let command = || {
            Command::new("~/bin/bun").args([
                "~/main.ts",
                "--x=~/kept",
                "~other",
                "~",
            ])
        };
        let home = Some(PathBuf::from("/home/me"));

        let here = launch_here(command(), Some(Path::new("/work")), home.clone());
        assert_eq!(here.workspace, PathBuf::from("/work"));
        assert_eq!(here.command.cwd, Some(PathBuf::from("/work")));
        assert_eq!(here.command.program, PathBuf::from("/home/me/bin/bun"));
        assert_eq!(
            here.command.args,
            ["/home/me/main.ts", "--x=~/kept", "~other", "/home/me"]
        );

        let at_home = launch_here(command(), None, home);
        assert_eq!(at_home.workspace, PathBuf::from("/home/me"));
        assert_eq!(at_home.command.cwd, Some(PathBuf::from("/home/me")));
    }

    #[test]
    fn a_program_that_is_not_there_refuses_the_request_and_leaves_the_proxy_running()
    {
        // A proxy with no workspace, so with no plugins and no watcher.
        let core_rpc = CoreRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        for id in [1, 2] {
            dispatcher.handle_notification(ProxyNotification::BridgeRequest {
                command: Command::new("~/no-such-bridge-program-xyz"),
                request: Request::new(id, &Profiles {}).unwrap(),
            });
            let event = loop {
                let rpc = core_rpc.rx().recv_timeout(Duration::from_secs(30));
                if let CoreRpc::Notification(rpc) = rpc.unwrap()
                    && let CoreNotification::BridgeEvent { event } = *rpc
                {
                    break event;
                }
            };
            let Event::Response { id: of, result } = event else {
                panic!("{event:?}");
            };
            assert_eq!(of, id);
            let message = result.unwrap_err().message;
            assert!(
                message.contains("no-such-bridge-program-xyz")
                    && !message.contains('~'),
                "the program is named by its expanded path: {message}"
            );
        }
        dispatcher.handle_notification(ProxyNotification::Shutdown {});
    }
}

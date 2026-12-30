//! The program of a terminal: the shell of the user with the environment that Ghostty gives it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{env, thread};

use crossbeam_channel::Receiver;
use pty::{Message, TerminalSender};
use rpc::core::{CoreNotification, CoreRpc, CoreRpcHandler};
use rpc::terminal::{TermId, TerminalProfile};

use crate::config::{self, Config};
use crate::error::Error;

/// What comes from the program.
pub(crate) enum Output {
    Bytes(Vec<u8>),
    /// With the exit code, `None` after a signal.
    Ended(Option<i32>),
}

/// How many cells there are and how big one is, in the pixels of the display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Size {
    pub columns: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

/// A running program. It ends when this is dropped.
pub(crate) struct Shell {
    sender: TerminalSender,
    messages: Receiver<CoreRpc>,
    pid: u32,
}

impl Shell {
    pub fn start(config: &Config, folder: &Path, size: Size) -> Result<Self, Error> {
        let program = Program::of(config);
        let profile = TerminalProfile {
            name: String::new(),
            environment: Some(environment(config, &program, config::resources())),
            command: Some(program.path),
            arguments: Some(program.arguments),
            workdir: url::Url::from_file_path(folder).ok(),
        };
        let (columns, rows) = (size.columns.into(), size.rows.into());
        let terminal = pty::Terminal::new(TermId::next(), profile, columns, rows)
            .map_err(Error::Shell)?;
        let core = CoreRpcHandler::new();
        let shell = Self {
            sender: terminal.sender(),
            messages: core.rx().clone(),
            pid: terminal.process_id(),
        };
        // The first size has no pixels.
        shell.resize(size);
        thread::Builder::new()
            .name("ghostty-pty".into())
            .spawn(move || terminal.run(&core))
            .map_err(Error::Thread)?;
        Ok(shell)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// What it says, to be read by [`Shell::output`].
    pub fn messages(&self) -> &Receiver<CoreRpc> {
        &self.messages
    }

    pub fn output(message: CoreRpc) -> Option<Output> {
        let CoreRpc::Notification(message) = message else {
            return None;
        };
        match *message {
            CoreNotification::UpdateTerminal { content, .. } => {
                Some(Output::Bytes(content))
            }
            CoreNotification::TerminalProcessStopped { exit_code, .. } => {
                Some(Output::Ended(exit_code))
            }
            _ => None,
        }
    }

    pub fn write(&self, bytes: Vec<u8>) {
        self.sender.send(Message::Input(bytes));
    }

    /// That much of its output is done with, so it can print more.
    pub fn took(&self, bytes: usize) {
        self.sender.send(Message::Took(bytes));
    }

    pub fn resize(&self, size: Size) {
        self.sender.send(Message::Resize {
            width: size.columns.into(),
            height: size.rows.into(),
            cell: (size.cell_width, size.cell_height),
        });
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.sender.send(Message::Close);
    }
}

#[derive(Debug, PartialEq)]
struct Program {
    path: String,
    arguments: Vec<String>,
    /// The first word of the command, which can be a shell run by another one.
    name: String,
}

impl Program {
    fn of(config: &Config) -> Self {
        let own = |path: String| Self {
            name: path.clone(),
            path,
            // As the terminals of macOS do, the shell reads the files for a login.
            arguments: vec!["-l".to_string()],
        };
        match &config.command {
            Some(command) if command.contains(' ') => Self {
                name: command.split(' ').next().unwrap_or_default().to_string(),
                path: "/bin/sh".to_string(),
                arguments: vec!["-c".to_string(), format!("exec {command}")],
            },
            Some(command) => own(command.clone()),
            None => own(env::var("SHELL").unwrap_or_else(|error| {
                tracing::warn!("SHELL cannot be used, it is zsh: {error}");
                "/bin/zsh".to_string()
            })),
        }
    }
}

/// `resources` are those of the installed application. Without them the terminal calls itself by a name
/// that every system knows, and the shell is not integrated.
fn environment(
    config: &Config,
    program: &Program,
    resources: Option<PathBuf>,
) -> HashMap<String, String> {
    let mut environment = HashMap::from([
        ("TERM_PROGRAM".to_string(), "ghostty".to_string()),
        (
            "TERM_PROGRAM_VERSION".into(),
            env!("CARGO_PKG_VERSION").into(),
        ),
    ]);
    if let Some(resources) = resources {
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let own = resources.join("ghostty");
        let programs = resources.with_file_name("MacOS");
        let mut add = |name: &str, value: String| {
            environment.insert(name.to_string(), value);
        };
        add("TERM", "xterm-ghostty".into());
        add("TERMINFO", text(resources.join("terminfo")));
        add("GHOSTTY_RESOURCES_DIR", text(own.clone()));
        add("GHOSTTY_BIN_DIR", text(programs));
        if config.is_shell_integrated {
            let does_blink = config.cursor_blink.unwrap_or(true);
            add(
                "GHOSTTY_SHELL_FEATURES",
                config.shell_features.list(does_blink),
            );
            // Zsh reads its first file from there. That one starts the integration and then reads the
            // files of the user.
            if Path::new(&program.name).file_name() == Some("zsh".as_ref()) {
                if let Ok(folder) = env::var("ZDOTDIR") {
                    add("GHOSTTY_ZSH_ZDOTDIR", folder);
                }
                add("ZDOTDIR", text(own.join("shell-integration/zsh")));
            }
        }
    }
    environment.extend(config.environment.iter().cloned());
    environment
}

/// What runs in the shell, `None` while it waits for a command.
pub(crate) fn running_in(pid: u32) -> Option<String> {
    pty::running_in(pid)
}

/// The folder that the shell is in.
pub(crate) fn folder_of(pid: u32) -> Option<PathBuf> {
    pty::folder_of(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(command: &str) -> Config {
        Config {
            command: Some(command.to_string()),
            environment: vec![("A".to_string(), "1".to_string())],
            ..Config::default()
        }
    }

    #[test]
    fn a_command_with_arguments_is_run_by_a_shell() {
        let program = |command| {
            let program = Program::of(&config(command));
            (program.path, program.arguments.join(" "))
        };
        assert_eq!(
            program("/bin/zsh"),
            ("/bin/zsh".to_string(), "-l".to_string())
        );
        assert_eq!(
            program("fish -N"),
            ("/bin/sh".to_string(), "-c exec fish -N".to_string())
        );
    }

    #[test]
    fn zsh_starts_with_the_integration_and_others_without_it() {
        let environment = |command, resources: Option<&str>| {
            let config = config(command);
            let resources = resources.map(PathBuf::from);
            environment(&config, &Program::of(&config), resources)
        };
        let resources = "/Applications/Ghostty.app/Contents/Resources";
        let zsh = environment("/bin/zsh", Some(resources));
        assert_eq!(zsh["TERM"], "xterm-ghostty");
        assert_eq!(
            zsh["ZDOTDIR"],
            format!("{resources}/ghostty/shell-integration/zsh")
        );
        assert_eq!(
            zsh["GHOSTTY_BIN_DIR"],
            "/Applications/Ghostty.app/Contents/MacOS"
        );
        assert_eq!(zsh["A"], "1");
        assert!(environment("/bin/zsh -l", Some(resources)).contains_key("ZDOTDIR"));
        assert!(!environment("/bin/bash", Some(resources)).contains_key("ZDOTDIR"));
        assert!(!environment("/bin/zsh", None).contains_key("TERM"));
    }
}

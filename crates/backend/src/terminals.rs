//! Terminals: each is a shell or a task whose thread is in the proxy of its folder.
//!
//! ```text
//! TerminalProcess ── notification ──▶ the proxy ──▶ the thread of the terminal
//!                                                        │
//! TerminalOutput  ◀── the reader of the proxy ◀──────────┘
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::{env, io};

use domain::{
    BackendError, Listing, NewTerminal, OpenedTerminal, Result, TaskInfo,
    TerminalProcess, TerminalSize,
};
use futures::channel::mpsc::unbounded;
use root::{Line, Use};
use rpc::proxy::ProxyNotification;
use rpc::terminal::{TermId, TerminalProfile};
use serde::Deserialize;
use settings::TerminalSettings;

use crate::terminal_output::{Running, Shell, Terminals};

/// The files that the program `task` looks for, in its order.
const TASKFILES: [&str; 8] = [
    "Taskfile.yml",
    "taskfile.yml",
    "Taskfile.yaml",
    "taskfile.yaml",
    "Taskfile.dist.yml",
    "taskfile.dist.yml",
    "Taskfile.dist.yaml",
    "taskfile.dist.yaml",
];

/// What runs in the terminals.
#[derive(Clone, Debug)]
pub struct ShellSettings {
    pub program: String,
    pub arguments: Vec<String>,
    /// Added to the environment of Aigent, for the tasks too.
    pub environment: HashMap<String, String>,
    /// The program that runs the tasks of a Taskfile.
    pub task: String,
}

impl ShellSettings {
    /// The login shell of the user, as their own terminal starts it.
    #[must_use]
    pub fn of_user() -> Self {
        let program = env::var("SHELL").unwrap_or_else(|error| {
            tracing::warn!("SHELL cannot be used, the terminals have zsh: {error}");
            "/bin/zsh".to_string()
        });
        Self {
            program,
            arguments: vec!["-l".to_string()],
            environment: HashMap::new(),
            task: "task".to_string(),
        }
    }

    /// What is to run. The shell that the user has chosen in the settings goes before their login shell.
    pub(crate) fn profile(
        &self,
        terminal: &NewTerminal,
        chosen: &TerminalSettings,
    ) -> TerminalProfile {
        let (program, arguments, folder) = if let Some(task) = &terminal.task {
            (&self.task, vec![task.clone()], terminal.cwd.as_path())
        } else {
            let folder = if terminal.folder.is_dir() {
                &terminal.folder
            } else {
                tracing::debug!("the folder of a terminal is gone");
                &terminal.cwd
            };
            let (program, arguments) = match chosen.shell.trim() {
                "" => (&self.program, &self.arguments),
                _ => (&chosen.shell, &chosen.shell_arguments),
            };
            (program, arguments.clone(), folder.as_path())
        };
        TerminalProfile {
            name: String::new(),
            command: Some(program.clone()),
            arguments: Some(arguments),
            // Only a path that is not absolute has no address, then it is the home folder.
            workdir: url::Url::from_file_path(folder).ok(),
            environment: Some(self.environment.clone()),
        }
    }

    /// The tasks with a description, those of the included files too. The program reads the files, and
    /// it runs nothing of them for it.
    pub(crate) fn tasks(&self, cwd: &Path) -> Result<Listing<TaskInfo>> {
        if !TASKFILES.iter().any(|name| cwd.join(name).is_file()) {
            return Ok(Listing::default());
        }
        let what = "The tasks of the Taskfile cannot be read";
        let output = Command::new(&self.task)
            .args(["--list", "--json", "--no-status"])
            .current_dir(cwd)
            .envs(&self.environment)
            .stdin(Stdio::null())
            .output();
        let output = match output {
            Ok(output) => output,
            // The rest of the window works without it, and it is told once.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let message = "The tasks of the Taskfile need the program `task` (taskfile.dev)";
                return Ok(Listing {
                    items: Vec::new(),
                    problems: vec![BackendError::failed(message, error)],
                });
            }
            Err(error) => return Err(BackendError::failed(what, error)),
        };
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let error = io::Error::other(said.trim().to_string());
            return Err(BackendError::failed(what, error));
        }
        let listed: Listed = serde_json::from_slice(&output.stdout)
            .map_err(|error| BackendError::failed(what, error))?;
        let tasks = listed.tasks.into_iter().map(|task| TaskInfo {
            name: task.name,
            description: task.desc,
        });
        Ok(tasks.collect::<Vec<_>>().into())
    }
}

#[derive(Deserialize)]
struct Listed {
    tasks: Vec<ListedTask>,
}

#[derive(Deserialize)]
struct ListedTask {
    name: String,
    desc: String,
}

/// Starts the terminal over the proxy. That it has not started comes with its output.
pub(crate) fn open(
    held: Use,
    line: Line,
    terminals: &Terminals,
    profile: TerminalProfile,
    task: Option<&str>,
    size: TerminalSize,
) -> OpenedTerminal {
    let term_id = TermId::next();
    let shell = Arc::new(Shell::default());
    let (sender, output) = unbounded();
    let running = Running::new(sender, shell.clone(), line.clone());
    // Before the start, so that no output is without a reader.
    terminals.lock().insert(term_id, running);
    if line.has_ended() {
        // Who would have told its end can be gone already.
        terminals.lock().remove(&term_id);
    }
    line.tell(ProxyNotification::NewTerminal {
        term_id,
        profile,
        width: size.columns,
        height: size.lines,
    });
    OpenedTerminal {
        process: Arc::new(Process {
            _use: held,
            term_id,
            line,
            terminals: terminals.clone(),
            shell,
            task: task.map(|task| format!("task {task}")),
        }),
        output,
    }
}

struct Process {
    _use: Use,
    term_id: TermId,
    line: Line,
    terminals: Terminals,
    shell: Arc<Shell>,
    /// The name of the task that runs instead of a shell.
    task: Option<String>,
}

impl TerminalProcess for Process {
    fn write(&self, text: String) {
        self.line.tell(ProxyNotification::TerminalWrite {
            term_id: self.term_id,
            content: text,
        });
    }

    fn resize(&self, size: TerminalSize) {
        self.line.tell(ProxyNotification::TerminalResize {
            term_id: self.term_id,
            width: size.columns,
            height: size.lines,
        });
    }

    fn took(&self, bytes: usize) {
        self.line.tell(ProxyNotification::TerminalTook {
            term_id: self.term_id,
            bytes,
        });
    }

    fn running(&self) -> Option<String> {
        let pid = self.shell.pid()?;
        match &self.task {
            Some(task) => Some(task.clone()),
            None => pty::running_in(pid),
        }
    }

    fn folder(&self) -> Option<PathBuf> {
        pty::folder_of(self.shell.pid()?)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // The reader forgets it with its end, which somebody can still wait for.
        if self.shell.has_ended() {
            self.terminals.lock().remove(&self.term_id);
        }
        self.line.tell(ProxyNotification::TerminalClose {
            term_id: self.term_id,
        });
    }
}

//! Terminals whose threads are in the proxies of their folders.
//!
//! ```text
//! Process ── notification ──▶ the proxy ──▶ the thread of the terminal
//!                                                │
//! Output  ◀── the reader of the proxy ◀──────────┘
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, io};

use futures::channel::mpsc::unbounded;
use process::Environment;
use root::{Line, Root, Roots, Use};
use rpc::proxy::ProxyNotification;
use rpc::terminal::{TermId, TerminalProfile};

use crate::output::{Hears, Running, Shell, Terminals};
use crate::{Error, Opened, Process, Program, Shells, Size, Start};

/// What runs in the terminals.
#[derive(Clone, Debug)]
pub struct Programs {
    /// The login shell of the user.
    pub shell: Program,
    /// The program that runs the tasks of a Taskfile.
    pub task: String,
}

impl Programs {
    /// The login shell of the user, as their own terminal starts it.
    #[must_use]
    pub fn of_user() -> Self {
        let path = env::var("SHELL").unwrap_or_else(|error| {
            tracing::warn!("SHELL cannot be used, the terminals have zsh: {error}");
            "/bin/zsh".to_string()
        });
        Self {
            shell: Program {
                path,
                arguments: vec!["-l".to_string()],
            },
            task: "task".to_string(),
        }
    }

    /// What is to run. The shell that the user has chosen goes before their login shell.
    fn profile(&self, start: &Start, environment: &Environment) -> TerminalProfile {
        let (program, folder) = if let Some(task) = &start.task {
            let program = Program {
                path: self.task.clone(),
                arguments: vec![task.clone()],
            };
            (program, start.cwd.as_path())
        } else {
            let folder = if start.folder.is_dir() {
                &start.folder
            } else {
                tracing::debug!("the folder of a terminal is gone");
                &start.cwd
            };
            let shell = start.shell.as_ref().unwrap_or(&self.shell);
            (shell.clone(), folder.as_path())
        };
        TerminalProfile {
            name: String::new(),
            command: Some(program.path),
            arguments: Some(program.arguments),
            // Only a path that is not absolute has no address, then it is the home folder.
            workdir: url::Url::from_file_path(folder).ok(),
            environment: Some(texts(environment)),
        }
    }
}

/// What is known of the environment now. A name or a value that is no text cannot be handed on.
fn texts(environment: &Environment) -> HashMap<String, String> {
    let variables = environment.variables_now().into_iter().flatten();
    let texts = variables.filter_map(|(name, value)| {
        let text = name.to_str().zip(value.to_str());
        if text.is_none() {
            tracing::warn!("a variable of the environment is not a text");
        }
        text.map(|(name, value)| (name.to_string(), value.to_string()))
    });
    texts.collect()
}

/// The shells and the tasks of the user.
pub struct LocalShells {
    roots: Roots,
    terminals: Terminals,
    programs: Programs,
}

impl LocalShells {
    /// All that runs has the environment of `roots`. A task waits until it is known, as by it its programs
    /// are found.
    #[must_use]
    pub fn new(roots: Roots, programs: Programs) -> Self {
        let terminals = Terminals::default();
        let heard = terminals.clone();
        roots.listen(move |_, line| Hears {
            terminals: heard.clone(),
            line: line.clone(),
        });
        Self {
            roots,
            terminals,
            programs,
        }
    }

    /// Starts the terminal over the proxy. That it has not started comes with its output.
    fn start(&self, root: &Root, start: &Start) -> Result<Opened, root::Error> {
        let line = root.line();
        let term_id = TermId::next();
        let shell = Arc::new(Shell::default());
        let (sender, output) = unbounded();
        let running = Running::new(sender, shell.clone(), line.clone());
        // Before the start, so that no output is without a reader.
        self.terminals.lock().insert(term_id, running);
        if line.has_ended() {
            // Who would have told its end can be gone already.
            self.terminals.lock().remove(&term_id);
            return Err(root::Error::Ended);
        }
        line.tell(ProxyNotification::NewTerminal {
            term_id,
            profile: self.programs.profile(start, self.roots.environment()),
            width: start.size.columns,
            height: start.size.lines,
        });
        let task = start.task.as_ref();
        Ok(Opened {
            process: Arc::new(LocalProcess {
                _use: root.a_use(),
                term_id,
                line,
                terminals: self.terminals.clone(),
                shell,
                task: task.map(|task| format!("task {task}")),
            }),
            output,
        })
    }
}

impl Shells for LocalShells {
    fn open(&self, start: &Start) -> Result<Opened, Error> {
        // A login shell makes its own.
        if start.task.is_some() {
            self.roots.environment().wait();
        }
        let opened = self.roots.ask(&start.cwd, |root| self.start(root, start));
        opened.map_err(|error| match error {
            root::Error::Folder { cwd, source }
                if source.kind() == io::ErrorKind::NotFound =>
            {
                Error::NoFolder(cwd)
            }
            error => Error::NotOpened(error),
        })
    }
}

struct LocalProcess {
    _use: Use,
    term_id: TermId,
    line: Line,
    terminals: Terminals,
    shell: Arc<Shell>,
    /// The name of the task that runs instead of a shell.
    task: Option<String>,
}

impl Process for LocalProcess {
    fn write(&self, text: String) {
        self.line.tell(ProxyNotification::TerminalWrite {
            term_id: self.term_id,
            content: text,
        });
    }

    fn resize(&self, size: Size) {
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

impl Drop for LocalProcess {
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

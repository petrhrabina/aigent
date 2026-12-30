//! Terminals over the system. A program has its threads in `pty`, and what it says comes right to the
//! emulator.

use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Sender, unbounded};
use process::{Environment, Variables};

use crate::{
    Error, Opened, Output, Process, Program, Shells, Size, Start, integration,
};

/// What runs in the terminals.
#[derive(Clone, Debug)]
pub struct Programs {
    /// The login shell of the user.
    pub shell: Program,
    /// The program that runs the tasks of a Taskfile.
    pub task: String,
    /// The files of the installed application Ghostty, by which a shell is integrated with the terminal.
    pub ghostty: Option<PathBuf>,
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
            ghostty: integration::resources(),
        }
    }

    /// What is to run. The shell that the user has chosen goes before their login shell.
    fn program(&self, start: &Start, environment: &Environment) -> pty::Program {
        let (program, folder) = if let Some(task) = &start.task {
            let program = Program {
                path: self.task.clone(),
                arguments: vec![task.clone()],
            };
            (program, &start.cwd)
        } else {
            let folder = if start.folder.is_dir() {
                &start.folder
            } else {
                tracing::debug!("the folder of a terminal is gone");
                &start.cwd
            };
            (start.shell.as_ref().unwrap_or(&self.shell).clone(), folder)
        };
        // Only what is known now, a login shell makes its own.
        let mut variables: Variables =
            environment.variables_now().cloned().unwrap_or_default();
        let own = integration::variables(
            &program,
            self.ghostty.as_deref(),
            start.does_cursor_blink,
            |name| {
                let known = variables.get(&std::ffi::OsString::from(name));
                known.cloned().or_else(|| env::var_os(name))
            },
        );
        variables.extend(own);
        pty::Program {
            path: program.path,
            arguments: program.arguments,
            folder: folder.clone(),
            environment: variables,
        }
    }
}

/// The shells and the tasks of the user.
pub struct LocalShells {
    environment: Environment,
    programs: Programs,
}

impl LocalShells {
    /// All that runs has the environment. A task waits until it is known, as by it its programs are found.
    #[must_use]
    pub fn new(environment: Environment, programs: Programs) -> Self {
        Self {
            environment,
            programs,
        }
    }
}

impl Shells for LocalShells {
    fn open(&self, start: &Start) -> Result<Opened, Error> {
        if !start.cwd.is_dir() {
            return Err(Error::NoFolder(start.cwd.clone()));
        }
        if start.task.is_some() {
            self.environment.wait();
        }
        let program = self.programs.program(start, &self.environment);
        let (sender, output) = unbounded();
        let teller = sender.clone();
        let started = pty::Terminal::start(&program, start.size, move |said| {
            tell(
                &teller,
                match said {
                    pty::Output::Bytes(bytes) => Output::Bytes(bytes),
                    pty::Output::Ended(code) => Output::Ended(code),
                },
            );
        });
        let terminal = match started {
            Ok(terminal) => Some(terminal),
            Err(error) => {
                tell(&sender, Output::Failed(format!("{error:#}")));
                None
            }
        };
        let task = start.task.as_ref();
        Ok(Opened {
            process: Arc::new(LocalProcess {
                terminal,
                task: task.map(|task| format!("task {task}")),
            }),
            output,
        })
    }
}

fn tell(output: &Sender<Output>, said: Output) {
    if output.send(said).is_err() {
        tracing::trace!("the output of a closed terminal is dropped");
    }
}

struct LocalProcess {
    /// `None` when it has not started.
    terminal: Option<pty::Terminal>,
    /// The name of the task that runs instead of a shell.
    task: Option<String>,
}

impl LocalProcess {
    fn id(&self) -> Option<u32> {
        self.terminal.as_ref()?.process_id()
    }
}

impl Process for LocalProcess {
    fn write(&self, bytes: Vec<u8>) {
        if let Some(terminal) = &self.terminal {
            terminal.write(bytes);
        }
    }

    fn resize(&self, size: Size) {
        if let Some(terminal) = &self.terminal {
            terminal.resize(size);
        }
    }

    fn took(&self, bytes: usize) {
        if let Some(terminal) = &self.terminal {
            terminal.took(bytes);
        }
    }

    fn running(&self) -> Option<String> {
        let id = self.id()?;
        match &self.task {
            Some(task) => Some(task.clone()),
            None => pty::running_in(id),
        }
    }

    fn folder(&self) -> Option<PathBuf> {
        pty::folder_of(self.id()?)
    }
}

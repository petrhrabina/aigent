//! The tasks as the program `task` lists them.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::Stdio;

use loadable::Listing;
use process::Environment;
use serde::Deserialize;

use crate::{Error, Task, Tasks};

/// The files that the program looks for, in its order.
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

/// Those that the program of the user lists.
pub struct LocalTasks {
    program: OsString,
    environment: Environment,
}

impl LocalTasks {
    /// `program` is a path, or a name to look for in the environment.
    #[must_use]
    pub fn new(program: impl Into<OsString>, environment: Environment) -> Self {
        Self {
            program: program.into(),
            environment,
        }
    }
}

impl Tasks for LocalTasks {
    /// The program reads the files, and it runs nothing of them for it.
    fn tasks(&self, cwd: &Path) -> Result<Listing<Task, Error>, Error> {
        if !TASKFILES.iter().any(|name| cwd.join(name).is_file()) {
            return Ok(Listing::default());
        }
        let output = self
            .environment
            .command(&self.program)
            .args(["--list", "--json", "--no-status"])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .output();
        let output = match output {
            Ok(output) => output,
            // The rest of the window works without it, and it is told once.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Listing {
                    items: Vec::new(),
                    problems: vec![Error::NoProgram],
                });
            }
            Err(error) => return Err(error.into()),
        };
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(io::Error::other(said.trim().to_string()).into());
        }
        let listed: Listed =
            serde_json::from_slice(&output.stdout).map_err(io::Error::from)?;
        let tasks = listed.tasks.into_iter().map(|task| Task {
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

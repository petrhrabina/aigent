//! The tasks of a Taskfile, as the program `task` lists them.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use domain::{BackendError, Listing, Result, TaskInfo};
use serde::Deserialize;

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

/// The program that runs the tasks of a Taskfile.
#[derive(Clone, Debug)]
pub struct TaskProgram {
    pub path: String,
    /// Added to the environment of Aigent.
    pub environment: HashMap<String, String>,
}

impl TaskProgram {
    /// The tasks with a description, those of the included files too. The program reads the files, and
    /// it runs nothing of them for it.
    pub(crate) fn tasks(&self, cwd: &Path) -> Result<Listing<TaskInfo>> {
        if !TASKFILES.iter().any(|name| cwd.join(name).is_file()) {
            return Ok(Listing::default());
        }
        let what = "The tasks of the Taskfile cannot be read";
        let output = Command::new(&self.path)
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

//! The tasks of the workspace's `Taskfile.yml`, as [Task](https://taskfile.dev) lists them. Task
//! reads the file itself, so included files, namespaces and templates are as on the command line.

use std::{io::ErrorKind, path::Path, process::Command};

use rpc::dap_types::RunDebugConfig;
use serde::Deserialize;

const PROGRAM: &str = "task";

/// What Task ends with when it finds no Taskfile.
const NO_TASKFILE: i32 = 100;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct Task {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) desc: String,
}

impl Task {
    /// The process that runs the task.
    pub(crate) fn run_config(name: &str) -> RunDebugConfig {
        RunDebugConfig {
            ty: None,
            name: name.to_string(),
            program: PROGRAM.to_string(),
            args: Some(vec![name.to_string()]),
            cwd: None,
            env: None,
            prelaunch: None,
            debug_command: None,
            dap_id: Default::default(),
            tracing_output: false,
        }
    }
}

/// The tasks that can be run in `folder`, or why there are none. It waits for Task.
pub(crate) fn list(folder: &Path) -> Result<Vec<Task>, String> {
    // Without the status, for which Task would run commands of the file.
    let output = Command::new(PROGRAM)
        .args(["--list-all", "--json", "--no-status"])
        .env("NO_COLOR", "1")
        .current_dir(folder)
        .output()
        .map_err(|err| match err.kind() {
            ErrorKind::NotFound => {
                "The program task is not installed, or not in PATH. \
                 See https://taskfile.dev/installation"
                    .to_string()
            }
            _ => format!("Can't start the program task: {err}"),
        })?;
    if output.status.code() == Some(NO_TASKFILE) {
        return Err(format!(
            "There is no Taskfile.yml in {} or in a folder above it",
            folder.display()
        ));
    }
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    parse(&output.stdout)
}

fn parse(listed: &[u8]) -> Result<Vec<Task>, String> {
    #[derive(Deserialize)]
    struct Listed {
        tasks: Vec<Task>,
    }
    let Listed { mut tasks } = serde_json::from_slice(listed)
        .map_err(|err| format!("The list of tasks is not understood: {err}"))?;
    // `logs:*` runs only with something in the place of the star.
    tasks.retain(|task| !task.name.contains('*'));
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use super::{Task, parse};

    #[test]
    fn the_tasks_are_listed_without_those_that_need_a_name() {
        // As Task 3.55 writes it.
        let listed = br#"{"tasks": [
            {"name": "build", "task": "build", "desc": "Builds it", "summary": "",
             "aliases": [], "location": {"line": 3, "column": 3, "taskfile": "/w/Taskfile.yml"}},
            {"name": "logs:*", "task": "logs:*", "desc": "", "summary": "", "aliases": []},
            {"name": "api:test", "task": "api:test", "desc": "", "summary": "", "aliases": []}
        ], "location": "/w/Taskfile.yml"}"#;
        let task = |name: &str, desc: &str| Task {
            name: name.to_string(),
            desc: desc.to_string(),
        };
        assert_eq!(
            parse(listed).unwrap(),
            [task("build", "Builds it"), task("api:test", "")]
        );
        assert!(parse(b"task: help").unwrap_err().contains("not understood"));
    }
}

//! The Taskfile of the made-up folders, without the program `task`.

use std::path::Path;

use loadable::Listing;
use taskfile::{Error, Task, Tasks};

use crate::MockBackend;

impl Tasks for MockBackend {
    fn tasks(&self, cwd: &Path) -> Result<Listing<Task, Error>, Error> {
        let data = self.answer();
        let files = data.files_in(cwd).map_err(std::io::Error::other)?;
        match files.text("Taskfile.yml") {
            Ok(text) => Ok(parse(&text).into()),
            // Without a Taskfile there are no tasks, it is no error.
            Err(error) if error.kind == domain::ErrorKind::NotFound => {
                Ok(Listing::default())
            }
            Err(error) => Err(std::io::Error::other(error).into()),
        }
    }
}

/// The tasks with a description, as `task --list` prints them. It reads one file only and does not
/// open the included ones (`includes`).
fn parse(text: &str) -> Vec<Task> {
    let mut tasks: Vec<Task> = Vec::new();
    let mut name: Option<String> = None;
    let lines = text.lines().skip_while(|line| line.trim_end() != "tasks:");
    for line in lines.skip(1) {
        let indent = line.len() - line.trim_start().len();
        let content = line.trim();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        match indent {
            // Another section on the level of `tasks:`.
            0 => break,
            2 => {
                let key = content.split(':').next().unwrap_or_default();
                // A name with a colon is in quotes: 'logs:*'.
                let quoted = content.strip_prefix(['\'', '"']);
                let quoted = quoted.and_then(|rest| rest.split(['\'', '"']).next());
                name = Some(quoted.unwrap_or(key).to_string());
            }
            4 => {
                if let (Some(task), Some(desc)) =
                    (&name, content.strip_prefix("desc:"))
                {
                    tasks.push(Task {
                        name: task.clone(),
                        description: desc
                            .trim()
                            .trim_matches(['\'', '"'])
                            .to_string(),
                    });
                }
            }
            _ => {}
        }
    }
    tasks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_with_a_description_are_read_from_the_taskfile() {
        let text = "version: '3'\n\ntasks:\n  default:\n    cmd: task --list\n\n  build:\n    desc: Check and compile\n    cmds:\n      - cargo build\n\n  'logs:*':\n    desc: \"Follow the logs\"\n\n  fmt: cargo fmt\n";
        let tasks = parse(text);
        let names: Vec<_> = tasks.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["build", "logs:*"]);
        assert_eq!(tasks[1].description, "Follow the logs");
    }
}

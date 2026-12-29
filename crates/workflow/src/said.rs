//! What a step has said, `<run>/<step>.jsonl`: a message of the Claude Agent SDK on each line, as it
//! came, only with the time when that is not in it.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

use claude_agent::Message;
use parking_lot::Mutex;
use serde_json::{Value, json};

pub(crate) struct Said {
    path: PathBuf,
    /// Opened by the first line, `None` before it and after an error.
    file: Mutex<Option<File>>,
}

/// The file of a step. Its name is safe, the id of a step has only letters, digits, `_` and `-`.
fn path(folder: &Path, step: &str) -> PathBuf {
    folder.join(format!("{step}.jsonl"))
}

impl Said {
    pub(crate) fn new(folder: &Path, step: &str) -> Self {
        Self {
            path: path(folder, step),
            file: Mutex::new(None),
        }
    }

    /// Writes one line. What cannot be written does not end the step, which may be paid for.
    pub(crate) fn write(&self, message: &Value) {
        let mut line = message.clone();
        if let Some(fields) = line.as_object_mut() {
            let now = || json!(jiff::Timestamp::now().to_string());
            fields.entry("timestamp").or_insert_with(now);
        }
        let mut file = self.file.lock();
        if let Err(error) = append(&self.path, &mut file, &line) {
            *file = None;
            let path = self.path.display();
            tracing::warn!(%path, %error, "a message of a step is not kept");
        }
    }
}

fn append(path: &Path, file: &mut Option<File>, line: &Value) -> io::Result<()> {
    let file = match file {
        Some(file) => file,
        None => {
            let opened = OpenOptions::new().create(true).append(true).open(path)?;
            file.insert(opened)
        }
    };
    file.write_all(format!("{line}\n").as_bytes())
}

/// The messages of a step, none when it has said nothing or its file is gone by now. A line that broke
/// off, as when the application was killed, is left out.
pub(crate) fn read(folder: &Path, step: &str) -> io::Result<Vec<Message>> {
    let path = path(folder, step);
    if !fs::exists(&path)? {
        return Ok(Vec::new());
    }
    let mut messages = Vec::new();
    for line in BufReader::new(File::open(&path)?).split(b'\n') {
        match serde_json::from_slice(&line?) {
            Ok(message) => messages.push(message),
            Err(error) => {
                // Not the error itself, it could have a piece of the text.
                let (path, column) = (path.display(), error.column());
                tracing::warn!(%path, column, "a line of a step cannot be read");
            }
        }
    }
    Ok(messages)
}

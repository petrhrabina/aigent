//! A terminal that runs no process. It answers to the keys as a shell would, with a made-up output,
//! and a test can print into it whatever it needs.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use domain::{
    Change, ChangeKind, NewTerminal, OpenedTerminal, TerminalOutput,
    TerminalProcess, TerminalSize,
};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// The other end of a terminal of the window, for tests. Copies are the same one.
#[derive(Clone)]
pub struct MockTerminal(Arc<Mutex<Shell>>);

struct Shell {
    /// `None` after the end.
    output: Option<UnboundedSender<TerminalOutput>>,
    folder: PathBuf,
    branch: String,
    changes: Vec<Change>,
    size: TerminalSize,
    /// The command being typed.
    line: String,
    running: Option<String>,
    /// All that the window has written.
    written: String,
    /// How much of the output nobody has taken yet.
    waiting: usize,
    is_closed: bool,
}

impl MockTerminal {
    pub(crate) fn open(
        new: &NewTerminal,
        branch: String,
        changes: Vec<Change>,
    ) -> (Self, UnboundedReceiver<TerminalOutput>) {
        let (sender, output) = unbounded();
        let folder = match new.task {
            Some(_) => &new.cwd,
            None => &new.folder,
        };
        let mut shell = Shell {
            output: Some(sender),
            folder: folder.clone(),
            branch,
            changes,
            size: new.size,
            line: String::new(),
            running: None,
            written: String::new(),
            waiting: 0,
            is_closed: false,
        };
        match &new.task {
            Some(task) => {
                shell.print(&task_output(task));
                shell.end(Some(0));
            }
            None => shell.prompt(),
        }
        (Self(Arc::new(Mutex::new(shell))), output)
    }

    pub(crate) fn opened(
        self,
        output: UnboundedReceiver<TerminalOutput>,
    ) -> OpenedTerminal {
        OpenedTerminal {
            process: Arc::new(Process(self)),
            output,
        }
    }

    fn shell(&self) -> MutexGuard<'_, Shell> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Prints what a program would.
    pub fn print(&self, text: &str) {
        self.shell().print(text);
    }

    /// Ends the program with the code, `None` is by a signal.
    pub fn end(&self, code: Option<i32>) {
        self.shell().end(code);
    }

    /// Takes all that the window has written since the last call.
    #[must_use]
    pub fn take_written(&self) -> String {
        std::mem::take(&mut self.shell().written)
    }

    #[must_use]
    pub fn size(&self) -> TerminalSize {
        self.shell().size
    }

    /// The folder where the shell begins.
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        self.shell().folder.clone()
    }

    /// How many bytes of the output the window has not taken.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.shell().waiting
    }

    /// Whether the window is done with it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.shell().is_closed
    }
}

struct Process(MockTerminal);

impl TerminalProcess for Process {
    fn write(&self, text: String) {
        self.0.shell().take(&text);
    }

    fn resize(&self, size: TerminalSize) {
        self.0.shell().size = size;
    }

    fn took(&self, bytes: usize) {
        let mut shell = self.0.shell();
        shell.waiting = shell.waiting.saturating_sub(bytes);
    }

    fn running(&self) -> Option<String> {
        self.0.shell().running.clone()
    }

    fn folder(&self) -> Option<PathBuf> {
        let shell = self.0.shell();
        shell.output.is_some().then(|| shell.folder.clone())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let mut shell = self.0.shell();
        shell.is_closed = true;
        shell.end(None);
    }
}

impl Shell {
    fn say(&self, output: TerminalOutput) {
        // A window that does not listen has closed the terminal.
        let output = self.output.as_ref().map(|it| it.unbounded_send(output));
        drop(output);
    }

    fn print(&mut self, text: &str) {
        if self.output.is_some() {
            self.waiting += text.len();
            self.say(TerminalOutput::Bytes(text.as_bytes().to_vec()));
        }
    }

    fn end(&mut self, code: Option<i32>) {
        self.say(TerminalOutput::Ended(code));
        self.output = None;
        self.running = None;
    }

    /// The folder and the branch, and below them the line for a command.
    fn prompt(&mut self) {
        let prompt = format!("{}\r\n{} ", place(&self.folder, &self.branch), "$");
        self.print(&prompt);
    }

    fn take(&mut self, text: &str) {
        self.written.push_str(text);
        for key in text.chars() {
            match key {
                '\x03' => {
                    self.running = None;
                    self.line.clear();
                    self.print("^C\r\n");
                    self.prompt();
                }
                // It goes to the program, which does not read.
                _ if self.running.is_some() => {}
                '\r' => {
                    self.print("\r\n");
                    let line = std::mem::take(&mut self.line);
                    self.run(line.trim());
                }
                '\x7f' => {
                    if self.line.pop().is_some() {
                        self.print("\x08 \x08");
                    }
                }
                key if !key.is_control() => {
                    self.line.push(key);
                    self.print(&key.to_string());
                }
                _ => {}
            }
        }
    }

    /// Prints the made-up output of a command. Nothing is run.
    fn run(&mut self, command: &str) {
        let mut words = command.split_whitespace();
        match (words.next(), words.next()) {
            (None, _) => {}
            (Some("clear"), _) => self.print("\x1b[H\x1b[2J"),
            (Some("exit"), code) => {
                let code = code.and_then(|code| code.parse().ok());
                return self.end(Some(code.unwrap_or(0)));
            }
            // It runs until ctrl-c.
            (Some("sleep"), _) => {
                self.running = Some("sleep".to_string());
                return;
            }
            (Some("git"), Some("status")) => {
                let status = git_status(&self.branch, &self.changes);
                self.print(&status);
            }
            (Some("task"), Some(task)) => {
                let output = task_output(task);
                self.print(&output);
            }
            (Some(program), _) => self.print(&format!(
                "\x1b[90msimulated: `{program}` was not run, the mock world runs no \
                 processes\x1b[0m\r\n"
            )),
        }
        self.prompt();
    }
}

fn place(folder: &Path, branch: &str) -> String {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let parent = folder.parent().map(|it| it.display().to_string());
    let parent = parent.unwrap_or_default();
    let parent = match parent.split_once("/code") {
        Some((_, rest)) => format!("~/code{rest}/"),
        None => format!("{parent}/"),
    };
    format!("\x1b[90m{parent}\x1b[0;1m{name}\x1b[35m {branch}\x1b[0m")
}

fn task_output(task: &str) -> String {
    format!(
        "\x1b[32mtask: [{task}] …\x1b[0m\r\n\
         \x1b[90msimulated: the mock world runs no processes\x1b[0m\r\n\
         \x1b[1;32m✓ done in 0.0s\x1b[0m\r\n"
    )
}

fn git_status(branch: &str, changes: &[Change]) -> String {
    let mut text = format!("On branch {branch}\r\n");
    if changes.is_empty() {
        text += "nothing to commit, working tree clean\r\n";
    }
    for change in changes {
        let color = if change.is_staged() { 32 } else { 31 };
        let word = match change.kind {
            ChangeKind::Modified => "modified:   ",
            ChangeKind::Added if change.is_staged() => "new file:   ",
            ChangeKind::Added => "untracked:  ",
            ChangeKind::Deleted => "deleted:    ",
            ChangeKind::Renamed => "renamed:    ",
            ChangeKind::Conflicted => "both modified:   ",
        };
        let path = &change.path;
        text = format!("{text}        \x1b[{color}m{word}{path}\x1b[0m\r\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_echoed_and_ends_with_a_new_prompt() {
        let cwd = PathBuf::from("/Users/me/code/ade/aigent");
        let new = NewTerminal {
            cwd: cwd.clone(),
            folder: cwd,
            task: None,
            size: TerminalSize {
                columns: 80,
                lines: 24,
            },
        };
        let (shell, mut output) =
            MockTerminal::open(&new, "main".into(), Vec::new());
        let mut printed = || {
            let mut text = String::new();
            while let Ok(TerminalOutput::Bytes(bytes)) = output.try_recv() {
                text += &String::from_utf8(bytes).unwrap();
            }
            text
        };
        let prompt = printed();
        assert!(prompt.ends_with("\x1b[35m main\x1b[0m\r\n$ "), "{prompt:?}");
        let process = Process(shell.clone());
        process.write("git statuz\x7fs\r".into());
        let status = "On branch main\r\nnothing to commit, working tree clean\r\n";
        let echo = "git statuz\x08 \x08s\r\n";
        assert_eq!(printed(), format!("{echo}{status}{prompt}"));

        process.write("sleep 5\r".into());
        assert_eq!(process.running().as_deref(), Some("sleep"));
        process.write("\x03".into());
        assert_eq!(process.running(), None);
        process.write("exit 3\r".into());
        drop(process);
        assert!(shell.is_closed());
        let rest: Vec<_> = std::iter::from_fn(|| output.try_recv().ok()).collect();
        assert_eq!(rest.last(), Some(&TerminalOutput::Ended(Some(3))));
    }
}

//! Terminals whose shells run nothing.

use git::{Change, ChangeKind};
use terminal::{Error, FakeShell, Opened, Shells, Start};

use crate::FakeWorld;

impl FakeWorld {
    /// The terminals in the order they were opened, the closed ones too.
    pub fn terminals(&self) -> Vec<FakeShell> {
        self.data().terminals.clone()
    }
}

/// Its shells run nothing, see [`FakeShell`].
impl Shells for FakeWorld {
    fn open(&self, start: &Start) -> Result<Opened, Error> {
        let mut data = self.answer();
        if data.check_folder(&start.cwd).is_err() {
            return Err(Error::NoFolder(start.cwd.clone()));
        }
        let branch = data.branch(&start.cwd);
        let status = git_status(&branch, &self.documents.changes(&start.cwd));
        let (shell, opened) = FakeShell::open(start, branch, status);
        data.terminals.push(shell);
        Ok(opened)
    }
}

/// What `git status` prints in a terminal.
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

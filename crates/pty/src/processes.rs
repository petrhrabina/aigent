//! What the system says about the processes of a terminal.

#[cfg(target_os = "linux")]
#[path = "processes/linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "processes/macos.rs"]
mod system;

use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use rustix::{
    io::Errno,
    process::{Pid, Signal, kill_process},
};

/// How long the processes have for their own end, such as a shell for its history. The end of the
/// application waits for 200 ms in all.
const GRACE: Duration = Duration::from_millis(120);

/// What the system says about a process.
struct About {
    group: u32,
    /// The group that has the terminal now.
    foreground: Option<u32>,
    terminal: Option<u32>,
    /// Tells the process from a later one with the same number, in units of the system.
    started: (u64, u64),
    /// It has ended and only waits for its parent.
    has_ended: bool,
}

/// The program that has the terminal of the shell `pid` now, `None` when it is the shell itself.
#[must_use]
pub fn running_in(pid: u32) -> Option<String> {
    let shell = system::about(pid)?;
    let foreground = shell.foreground.filter(|group| *group != shell.group)?;
    // The first of a group can have ended before the others.
    Some(system::name_of(foreground).unwrap_or_else(|| "a program".into()))
}

/// The folder the process is in now.
#[must_use]
pub fn folder_of(pid: u32) -> Option<PathBuf> {
    system::folder_of(pid)
}

/// A process by its number, and by its start: the number can belong to another one later.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Process {
    pid: u32,
    started: (u64, u64),
}

impl Process {
    fn of(pid: u32) -> Option<Self> {
        let about = system::about(pid)?;
        (!about.has_ended).then_some(Self {
            pid,
            started: about.started,
        })
    }

    fn is_alive(self) -> bool {
        Self::of(self.pid) == Some(self)
    }

    fn signal(self, signal: Signal) {
        let Some(pid) = i32::try_from(self.pid).ok().and_then(Pid::from_raw) else {
            return;
        };
        match kill_process(pid, signal) {
            // One that ended in the meantime is no news, one of another user (`sudo`) is.
            Ok(()) | Err(Errno::SRCH) => {}
            Err(error) => tracing::warn!(
                pid = self.pid,
                ?signal,
                "a process of a terminal stays: {error}"
            ),
        }
    }
}

/// Ends the shell and all that runs in its terminal, in the background too. They are told first, and
/// what is still there after [`GRACE`] is killed.
pub(crate) fn end_all(shell: u32) {
    // The system forgets which terminal it was once the shell is gone, so they are listed before.
    let mut processes: Vec<_> = Process::of(shell).into_iter().collect();
    // Never the terminal that Aigent itself was started from.
    let own = system::about(std::process::id()).and_then(|about| about.terminal);
    let terminal = system::about(shell).and_then(|about| about.terminal);
    if let Some(terminal) = terminal.filter(|it| Some(*it) != own) {
        let others = system::with_terminal(terminal);
        let others = others.into_iter().filter(|pid| *pid != shell);
        processes.extend(others.filter_map(Process::of));
    }
    for process in &processes {
        process.signal(Signal::HUP);
        // A stopped one could not take it.
        process.signal(Signal::CONT);
    }
    let started = Instant::now();
    while started.elapsed() < GRACE {
        processes.retain(|process| process.is_alive());
        if processes.is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    processes.retain(|process| process.is_alive());
    tracing::debug!(
        count = processes.len(),
        "processes of a terminal are killed"
    );
    for process in processes {
        process.signal(Signal::KILL);
    }
}

//! What the system says about the processes of a terminal.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use libproc::{
    bsd_info::BSDInfo,
    proc_pid::{self, PIDInfo, PidInfoFlavor},
    processes::{self, ProcFilter},
};
use rustix::{
    io::Errno,
    process::{Pid, Signal, kill_process},
};

/// How long the processes have for their own end, such as a shell for its history. The end of the
/// application waits for 200 ms in all.
const GRACE: Duration = Duration::from_millis(120);

/// The program that has the terminal of the shell `pid` now, `None` when it is the shell itself.
#[must_use]
pub fn running_in(pid: u32) -> Option<String> {
    let shell = about(pid)?;
    let foreground = shell.e_tpgid;
    // Zero is a terminal that nobody has.
    if foreground == 0 || foreground == shell.pbi_pgid {
        return None;
    }
    // The first of a group can have ended before the others.
    Some(name_of(foreground).unwrap_or_else(|| "a program".into()))
}

/// The folder the process is in now.
#[must_use]
pub fn folder_of(pid: u32) -> Option<PathBuf> {
    let Folders(info) = proc_pid::pidinfo(i32::try_from(pid).ok()?, 0).ok()?;
    let path = info.pvi_cdir.vip_path.as_flattened();
    let path = path.iter().map(|byte| byte.cast_unsigned());
    let path: Vec<u8> = path.take_while(|byte| *byte != 0).collect();
    (!path.is_empty()).then(|| PathBuf::from(OsString::from_vec(path)))
}

/// The folders of a process as the system gives them. `libproc` has no type for this answer.
struct Folders(libc::proc_vnodepathinfo);

impl PIDInfo for Folders {
    fn flavor() -> PidInfoFlavor {
        PidInfoFlavor::VNodePathInfo
    }
}

/// A process by its number, and by its start: the number can belong to another one later.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Process {
    pid: u32,
    started: (u64, u64),
}

impl Process {
    fn of(pid: u32) -> Option<Self> {
        let about = about(pid)?;
        // What has ended and only waits for its parent is no longer a process.
        (about.pbi_status != libc::SZOMB).then_some(Self {
            pid,
            started: (about.pbi_start_tvsec, about.pbi_start_tvusec),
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
    let own = about(std::process::id()).map(|about| about.e_tdev);
    if let Some(about) = about(shell).filter(|it| Some(it.e_tdev) != own) {
        let others = with_terminal(about.e_tdev);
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

/// The processes that have this terminal.
fn with_terminal(device: u32) -> Vec<u32> {
    let listed = processes::pids_by_type(ProcFilter::ByTTY { tty: device });
    listed.unwrap_or_else(|error| {
        tracing::warn!("the processes of a terminal are not known: {error}");
        Vec::new()
    })
}

/// `None` when the process is gone.
fn about(pid: u32) -> Option<BSDInfo> {
    proc_pid::pidinfo(i32::try_from(pid).ok()?, 0).ok()
}

fn name_of(pid: u32) -> Option<String> {
    proc_pid::name(i32::try_from(pid).ok()?).ok()
}

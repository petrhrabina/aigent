//! What the system says about the processes of a terminal.

use std::{
    ffi::OsStr,
    io,
    mem::{self, MaybeUninit},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr, thread,
    time::{Duration, Instant},
};

/// The kind of a question to `proc_listpids`, from `sys/proc_info.h`: those with this terminal.
const PROC_TTY_ONLY: u32 = 3;

/// How long the processes have for their own end, such as a shell for its history. The end of the
/// application waits for 200 ms in all.
const GRACE: Duration = Duration::from_millis(120);

/// The program that has the terminal of the shell `pid` now, `None` when it is the shell itself.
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
pub fn folder_of(pid: u32) -> Option<PathBuf> {
    let info: libc::proc_vnodepathinfo = ask(pid, libc::PROC_PIDVNODEPATHINFO)?;
    let path = &info.pvi_cdir.vip_path;
    // SAFETY: it is an array of arrays of bytes with nothing between them.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            path.as_ptr().cast::<u8>(),
            mem::size_of_val(path),
        )
    };
    let end = bytes.iter().position(|byte| *byte == 0)?;
    (end > 0).then(|| PathBuf::from(OsStr::from_bytes(&bytes[..end])))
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

    fn signal(self, signal: libc::c_int) {
        let Ok(pid) = libc::pid_t::try_from(self.pid) else {
            return;
        };
        // SAFETY: it takes numbers and touches no memory.
        if unsafe { libc::kill(pid, signal) } != 0 {
            let error = io::Error::last_os_error();
            // One that ended in the meantime is no news, one of another user (`sudo`) is.
            if error.raw_os_error() != Some(libc::ESRCH) {
                tracing::warn!(
                    pid,
                    signal,
                    "a process of a terminal stays: {error}"
                );
            }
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
        process.signal(libc::SIGHUP);
        // A stopped one could not take it.
        process.signal(libc::SIGCONT);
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
        process.signal(libc::SIGKILL);
    }
}

/// The processes that have this terminal.
fn with_terminal(device: u32) -> Vec<u32> {
    // Far more than a terminal has. A longer list is cut.
    let mut pids = vec![0u32; 1024];
    let size = libc::c_int::try_from(mem::size_of_val(pids.as_slice()));
    let size = size.unwrap_or(libc::c_int::MAX);
    // SAFETY: it writes at most `size` bytes, which is the length of the list.
    let written = unsafe {
        libc::proc_listpids(PROC_TTY_ONLY, device, pids.as_mut_ptr().cast(), size)
    };
    let written = usize::try_from(written).unwrap_or(0);
    pids.truncate(written / mem::size_of::<u32>());
    pids.retain(|pid| *pid != 0);
    pids
}

fn about(pid: u32) -> Option<libc::proc_bsdinfo> {
    ask(pid, libc::PROC_PIDTBSDINFO)
}

/// Asks the system for a structure about the process. `None` when it is gone. `T` has to be the one
/// that belongs to `question`.
fn ask<T>(pid: u32, question: libc::c_int) -> Option<T> {
    let mut answer = MaybeUninit::<T>::zeroed();
    let size = libc::c_int::try_from(mem::size_of::<T>()).ok()?;
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: it writes at most `size` bytes, which is the size of the structure.
    let written = unsafe {
        libc::proc_pidinfo(pid, question, 0, answer.as_mut_ptr().cast(), size)
    };
    // SAFETY: the whole of it was written, both structures are of plain numbers.
    (written == size).then(|| unsafe { answer.assume_init() })
}

fn name_of(pid: u32) -> Option<String> {
    let mut name = [0u8; 256];
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: it writes at most the length of the buffer.
    let length = unsafe {
        libc::proc_name(pid, ptr::from_mut(&mut name).cast(), name.len() as u32)
    };
    let length = usize::try_from(length).ok().filter(|length| *length > 0)?;
    Some(String::from_utf8_lossy(&name[..length]).into_owned())
}

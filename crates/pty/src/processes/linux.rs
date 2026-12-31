//! The questions about processes as Linux answers them. Only the tests run there, on GitHub.

use std::path::PathBuf;

use procfs::process::{self, ProcState, Process, Stat};

use super::About;

pub(super) fn folder_of(pid: u32) -> Option<PathBuf> {
    let process = Process::new(i32::try_from(pid).ok()?).ok()?;
    process.cwd().ok()
}

pub(super) fn with_terminal(terminal: u32) -> Vec<u32> {
    let listed = match process::all_processes() {
        Ok(listed) => listed,
        Err(error) => {
            tracing::warn!("the processes of a terminal are not known: {error}");
            return Vec::new();
        }
    };
    // One that cannot be read has ended in the meantime.
    let all = listed.filter_map(|process| process.and_then(|it| it.stat()).ok());
    all.filter(|stat| terminal_of(stat) == Some(terminal))
        .filter_map(|stat| u32::try_from(stat.pid).ok())
        .collect()
}

pub(super) fn about(pid: u32) -> Option<About> {
    let stat = stat_of(pid)?;
    Some(About {
        group: u32::try_from(stat.pgrp).ok()?,
        // It is negative where there is no terminal.
        foreground: u32::try_from(stat.tpgid).ok().filter(|group| *group != 0),
        terminal: terminal_of(&stat),
        started: (stat.starttime, 0),
        has_ended: matches!(stat.state(), Ok(ProcState::Zombie | ProcState::Dead)),
    })
}

pub(super) fn name_of(pid: u32) -> Option<String> {
    stat_of(pid).map(|stat| stat.comm)
}

fn stat_of(pid: u32) -> Option<Stat> {
    Process::new(i32::try_from(pid).ok()?).ok()?.stat().ok()
}

/// `None` for a process without a terminal: the system says zero for all of those.
fn terminal_of(stat: &Stat) -> Option<u32> {
    Some(stat.tty_nr.cast_unsigned()).filter(|terminal| *terminal != 0)
}

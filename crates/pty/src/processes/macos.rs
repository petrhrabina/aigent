//! The questions about processes as macOS answers them.

use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};

use libproc::{
    bsd_info::BSDInfo,
    proc_pid::{self, PIDInfo, PidInfoFlavor},
    processes::{self, ProcFilter},
};

use super::About;

/// The folders of a process as the system gives them. `libproc` has no type for this answer.
struct Folders(libc::proc_vnodepathinfo);

impl PIDInfo for Folders {
    fn flavor() -> PidInfoFlavor {
        PidInfoFlavor::VNodePathInfo
    }
}

pub(super) fn folder_of(pid: u32) -> Option<PathBuf> {
    let Folders(info) = proc_pid::pidinfo(i32::try_from(pid).ok()?, 0).ok()?;
    let path = info.pvi_cdir.vip_path.as_flattened();
    let path = path.iter().map(|byte| byte.cast_unsigned());
    let path: Vec<u8> = path.take_while(|byte| *byte != 0).collect();
    (!path.is_empty()).then(|| PathBuf::from(OsString::from_vec(path)))
}

pub(super) fn with_terminal(terminal: u32) -> Vec<u32> {
    let listed = processes::pids_by_type(ProcFilter::ByTTY { tty: terminal });
    listed.unwrap_or_else(|error| {
        tracing::warn!("the processes of a terminal are not known: {error}");
        Vec::new()
    })
}

pub(super) fn about(pid: u32) -> Option<About> {
    let info: BSDInfo = proc_pid::pidinfo(i32::try_from(pid).ok()?, 0).ok()?;
    Some(About {
        group: info.pbi_pgid,
        // Zero is a terminal that nobody has.
        foreground: Some(info.e_tpgid).filter(|group| *group != 0),
        terminal: Some(info.e_tdev),
        started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
        has_ended: info.pbi_status == libc::SZOMB,
    })
}

pub(super) fn name_of(pid: u32) -> Option<String> {
    proc_pid::name(i32::try_from(pid).ok()?).ok()
}

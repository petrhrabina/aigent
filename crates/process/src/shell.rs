//! What a login shell hands to the programs it starts.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Printed after what the profile has printed and before the variables.
const MARK: &str = "--- the environment for Aigent ---";

/// These belong to the shell that was asked, not to the user.
const OF_SHELL: [&str; 4] = ["_", "SHLVL", "PWD", "OLDPWD"];

/// Names with their values.
pub type Variables = HashMap<OsString, OsString>;

/// Runs the login shell and reads its environment.
pub(crate) fn read(mut shell: Command, limit: Duration) -> io::Result<Variables> {
    let mut child = shell
        .args(["-l", "-c", &format!("echo '{MARK}'; exec /usr/bin/env -0")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdout = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    // What the profile has started can hold the output open for ever, so the read is on a thread
    // that can be left.
    let (sender, output) = mpsc::channel();
    thread::Builder::new()
        .name("login shell".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout.read_to_end(&mut bytes).map(|_| bytes);
            if sender.send(result).is_err() {
                tracing::debug!("the login shell ended after its time limit");
            }
        })?;
    let Ok(output) = output.recv_timeout(limit) else {
        child.kill()?;
        child.wait()?;
        let message = format!("it has not ended in {limit:?}");
        return Err(io::Error::new(io::ErrorKind::TimedOut, message));
    };
    let output = output?;
    let status = child.wait()?;
    parse(&output)
        .ok_or_else(|| io::Error::other(format!("it printed none, {status}")))
}

/// The variables after the mark, `None` without it.
fn parse(output: &[u8]) -> Option<Variables> {
    let mark = format!("{MARK}\n").into_bytes();
    let start = output.windows(mark.len()).position(|it| it == mark)?;
    let variables = output[start + mark.len()..].split(|byte| *byte == 0);
    let variables = variables.filter_map(|variable| {
        let equals = variable.iter().position(|byte| *byte == b'=')?;
        let own = |bytes| OsStr::from_bytes(bytes).to_os_string();
        let (name, value): (OsString, _) =
            (own(&variable[..equals]), own(&variable[equals + 1..]));
        let is_of_user = !name.is_empty() && !OF_SHELL.iter().any(|it| name == *it);
        is_of_user.then_some((name, value))
    });
    Some(variables.collect())
}

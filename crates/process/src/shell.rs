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

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use super::*;
    use crate::{Environment, LIMIT};

    /// A shell that does what a profile could, and then what it was asked for.
    pub(crate) fn script(folder: &tempfile::TempDir, profile: &str) -> PathBuf {
        let path = folder.path().join("shell");
        // The arguments are `-l -c <command>`.
        fs::write(&path, format!("#!/bin/sh\n{profile}\neval \"$3\"\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn command(shell: &Path) -> Command {
        Environment::inherited().command(shell)
    }

    #[test]
    fn a_noisy_profile_and_a_value_of_more_lines_do_no_harm() {
        let folder = tempfile::tempdir().unwrap();
        let profile = "echo NOT=THIS; echo oops >&2\n\
                       export PATH=/mine:/usr/bin LINES_OF='a\nB=c'";
        let variables = read(command(&script(&folder, profile)), LIMIT).unwrap();
        let value = |name: &str| variables.get(OsStr::new(name))?.to_str();
        assert_eq!(value("PATH"), Some("/mine:/usr/bin"));
        assert_eq!(value("LINES_OF"), Some("a\nB=c"));
        // What the profile has printed, a line of a value, and what belongs to the shell.
        for name in ["NOT", "B", "SHLVL", "PWD"] {
            assert_eq!(value(name), None, "{name}");
        }
    }

    #[test]
    fn a_broken_profile_is_an_error_and_not_a_hang() {
        let folder = tempfile::tempdir().unwrap();
        let run = |profile: &str, limit| {
            let shell = script(&folder, profile);
            read(command(&shell), limit).unwrap_err().to_string()
        };
        assert_eq!(run("exit 3", LIMIT), "it printed none, exit status: 3");
        let started = Instant::now();
        let waits = run("sleep 60", Duration::from_millis(200));
        assert!(waits.contains("has not ended"), "{waits}");
        assert!(started.elapsed() < Duration::from_secs(30));
        read(command(Path::new("/no/such/shell")), LIMIT).unwrap_err();
    }
}

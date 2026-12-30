//! The environment of the login shell. A program started from the Finder has only that of the system,
//! without the `PATH` of the user, so what it starts would not find its tools.

use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    io::{self, IsTerminal, Read},
    os::unix::ffi::OsStrExt,
    process::{Command, Stdio},
    sync::{Arc, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

use gpui_kit::{App, AppContext};

/// A shell takes 10 ms with an empty profile. One that waits for something is left behind.
const LIMIT: Duration = Duration::from_secs(10);

/// Printed after what the profile has printed and before the variables.
const MARK: &str = "--- the environment for Aigent ---";

/// These belong to the shell that was asked, not to the user.
const OF_SHELL: [&str; 4] = ["_", "SHLVL", "PWD", "OLDPWD"];

type Variables = Vec<(OsString, OsString)>;

/// Is set once the environment is the one for the programs that Aigent starts. Whoever starts one waits
/// for it on a background thread, which takes [`LIMIT`] at most.
pub(crate) type Known = Arc<OnceLock<()>>;

/// Takes the environment over in the background. A start from a terminal has it already. When it
/// cannot be had, the environment stays as it is, and the log says why.
pub(crate) fn load(cx: &mut App) -> Known {
    if io::stdin().is_terminal() {
        return Known::new(OnceLock::from(()));
    }
    let Some(shell) = env::var_os("SHELL") else {
        tracing::warn!("SHELL is not set, the environment stays that of the system");
        return Known::new(OnceLock::from(()));
    };
    load_from(shell, LIMIT, cx)
}

fn load_from(shell: OsString, limit: Duration, cx: &mut App) -> Known {
    let known = Known::default();
    let started = Instant::now();
    let reading = cx.background_spawn(async move { read(&shell, limit) });
    let setting = known.clone();
    cx.spawn(async move |_| {
        take_over(reading.await, started);
        setting.get_or_init(|| ());
    })
    .detach();
    known
}

fn take_over(read: io::Result<Variables>, started: Instant) {
    match read {
        Ok(variables) => {
            let changed = apply(variables);
            let elapsed_ms = started.elapsed().as_millis();
            // Not the values, they can be secrets.
            tracing::debug!(elapsed_ms, "the login shell gave {changed} variables");
        }
        Err(error) => tracing::warn!(
            error = &error as &dyn Error,
            "the login shell gave no environment, it stays that of the system"
        ),
    }
}

/// Runs the login shell and reads what it hands to the programs it starts.
fn read(shell: &OsStr, limit: Duration) -> io::Result<Variables> {
    let mut child = Command::new(shell)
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
        let (name, value) = (&variable[..equals], &variable[equals + 1..]);
        let own = |bytes| OsStr::from_bytes(bytes).to_os_string();
        (!name.is_empty()).then(|| (own(name), own(value)))
    });
    Some(variables.collect())
}

/// Returns how many variables are another now.
fn apply(variables: Variables) -> usize {
    let changed = variables.into_iter().filter(|(name, value)| {
        !OF_SHELL.iter().any(|it| name == it)
            && env::var_os(name).as_ref() != Some(value)
    });
    changed
        .map(|(name, value)| {
            #[expect(
                unsafe_code,
                reason = "for now: std has no safe way to change the environment of its process. It goes \
                          when a crate `process` hands the environment to each program it starts"
            )]
            // SAFETY: other threads run already. Those in Rust read the environment under the lock
            // of `std`, and `getenv` of macOS has a lock too. A C library that kept a pointer to
            // a value from before could read a mix of the old and the new one, none that is here
            // reads any in the first second.
            unsafe { env::set_var(name, value) };
        })
        .count()
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

    use gpui_kit::TestAppContext;

    use super::*;

    /// A shell that does what a profile could, and then what it was asked for.
    fn shell(folder: &tempfile::TempDir, profile: &str) -> PathBuf {
        let path = folder.path().join("shell");
        // The arguments are `-l -c <command>`.
        fs::write(&path, format!("#!/bin/sh\n{profile}\neval \"$3\"\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn value(variables: &Variables, name: &str) -> Option<String> {
        let found = variables.iter().find(|(it, _)| it == name)?;
        Some(found.1.to_str().unwrap().to_string())
    }

    #[test]
    fn a_noisy_profile_and_a_value_of_more_lines_do_no_harm() {
        let folder = tempfile::tempdir().unwrap();
        let profile = "echo NOT=THIS; echo oops >&2\n\
                       export PATH=/mine:/usr/bin LINES_OF='a\nB=c'";
        let variables = read(shell(&folder, profile).as_os_str(), LIMIT).unwrap();
        assert_eq!(value(&variables, "PATH").unwrap(), "/mine:/usr/bin");
        assert_eq!(value(&variables, "LINES_OF").unwrap(), "a\nB=c");
        assert_eq!(value(&variables, "NOT"), None);
        assert_eq!(value(&variables, "B"), None);
    }

    /// A program that waits for the environment starts also when there is none.
    #[gpui_kit::test]
    fn the_environment_is_known_once_the_shell_has_ended(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        for (number, profile) in ["export AIGENT_TEST_SHELL=1", "exit 3"]
            .into_iter()
            .enumerate()
        {
            let shell = shell(&folder, profile).into_os_string();
            let known = cx.update(|cx| load_from(shell, LIMIT, cx));
            assert_eq!(known.get(), None, "{number}");
            cx.run_until_parked();
            assert_eq!(known.get(), Some(&()), "{number}");
        }
        assert_eq!(env::var("AIGENT_TEST_SHELL").unwrap(), "1");
    }

    #[test]
    fn a_broken_profile_is_an_error_and_not_a_hang() {
        let folder = tempfile::tempdir().unwrap();
        let run = |profile: &str, limit| {
            let shell = shell(&folder, profile);
            read(shell.as_os_str(), limit).unwrap_err().to_string()
        };
        assert_eq!(run("exit 3", LIMIT), "it printed none, exit status: 3");
        let started = Instant::now();
        let waits = run("sleep 60", Duration::from_millis(200));
        assert!(waits.contains("has not ended"), "{waits}");
        assert!(started.elapsed() < Duration::from_secs(30));
        read(OsStr::new("/no/such/shell"), LIMIT).unwrap_err();
    }

    #[test]
    fn only_what_is_another_is_changed_and_nothing_of_the_shell_itself() {
        let same = env::vars_os().next().unwrap();
        let of_shell = ("SHLVL".into(), "77".into());
        let new = ("AIGENT_TEST_NEW".into(), "1".into());
        assert_eq!(apply(vec![same, of_shell, new]), 1);
        assert_eq!(env::var("AIGENT_TEST_NEW").unwrap(), "1");
        assert_ne!(env::var("SHLVL").as_deref(), Ok("77"));
    }
}

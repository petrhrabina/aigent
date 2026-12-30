//! Starts the programs that work for the user, in the environment of their login shell.
//!
//! An application that was started from the Finder has only the environment of the system, without the
//! `PATH` of the user, so what it starts would not find its tools. [`Environment`] asks the login shell in
//! the background and hands what it says to each program. The environment of the application itself never
//! changes, as other threads read it.

#![deny(missing_docs)]

mod shell;

use std::env;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub use shell::Variables;

/// How long the login shell may take. It is 10 ms with an empty profile, one that waits for something is
/// left behind.
const LIMIT: Duration = Duration::from_secs(10);

/// The environment for the programs that the application starts. A copy is the same one.
///
/// It can still be on its way. Whoever needs it waits for it, so that belongs to a background thread.
#[derive(Clone, Debug)]
pub struct Environment(Arc<OnceLock<Variables>>);

impl Environment {
    /// That of the application, for a start from a terminal, which has it already, and for a program of the
    /// system to which it is all the same.
    #[must_use]
    pub fn inherited() -> Self {
        Self::with([])
    }

    /// That of the application with other values of these variables.
    #[must_use]
    pub fn with(variables: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        Self(Arc::new(OnceLock::from(
            variables.into_iter().collect::<Variables>(),
        )))
    }

    /// That of the user. A start from a terminal has it already, else their login shell is asked for it in the
    /// background. When it gives none, it is that of the application, and the log says why.
    #[must_use]
    pub fn of_user() -> Self {
        if io::stdin().is_terminal() {
            return Self::inherited();
        }
        let Some(shell) = env::var_os("SHELL") else {
            tracing::warn!(
                "SHELL is not set, the environment stays that of the system"
            );
            return Self::inherited();
        };
        Self::of_login_shell(shell, LIMIT)
    }

    /// `shell` has `limit` to answer.
    fn of_login_shell(shell: OsString, limit: Duration) -> Self {
        let known = Self(Arc::default());
        let setting = known.clone();
        let asking =
            thread::Builder::new()
                .name("environment".into())
                .spawn(move || {
                    let started = Instant::now();
                    let variables =
                        shell::read(Self::inherited().command(shell), limit);
                    setting.0.get_or_init(|| match variables {
                        Ok(variables) => told(variables, started),
                        Err(error) => none_from_shell(&error),
                    });
                });
        if let Err(error) = asking {
            known.0.get_or_init(|| none_from_shell(&error));
        }
        known
    }

    /// One that is on its way until [`Self::tell`], for a test of what waits for it.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn unknown() -> Self {
        Self(Arc::default())
    }

    /// Makes an [`Self::unknown`] one that of the application.
    #[cfg(any(test, feature = "test-support"))]
    pub fn tell(&self) {
        self.0.get_or_init(Variables::new);
    }

    /// Returns once it is known, which takes the limit of the login shell at most.
    pub fn wait(&self) {
        self.0.wait();
    }

    /// What a program gets over the environment of the application. Waits until it is known.
    #[must_use]
    pub fn variables(&self) -> &Variables {
        self.0.wait()
    }

    /// The same when it is known already.
    #[must_use]
    pub fn variables_now(&self) -> Option<&Variables> {
        self.0.get()
    }

    /// The value of a variable, as a program would see it. Waits until it is known.
    #[must_use]
    pub fn variable(&self, name: impl AsRef<OsStr>) -> Option<OsString> {
        let name = name.as_ref();
        let own = self.variables().get(name).cloned();
        own.or_else(|| env::var_os(name))
    }

    /// The same as a text. A value that is no text is as none, and the log says so.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<String> {
        let text = self.variable(name)?.into_string();
        // Not the value, it can be a secret.
        text.inspect_err(|_| tracing::warn!(name, "a variable is not a text"))
            .ok()
    }

    /// A program with this environment, which is looked for by the `PATH` in it. Waits until it is known.
    #[must_use]
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        #[expect(
            clippy::disallowed_methods,
            reason = "this is the one place where programs start"
        )]
        let mut command = Command::new(program);
        command.envs(self.variables());
        command
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self::inherited()
    }
}

/// Keeps those that are others than in the application.
fn told(mut variables: Variables, started: Instant) -> Variables {
    variables.retain(|name, value| env::var_os(name).as_ref() != Some(value));
    let elapsed_ms = started.elapsed().as_millis();
    // Not the values, they can be secrets.
    let count = variables.len();
    tracing::debug!(elapsed_ms, "the login shell gave {count} variables");
    variables
}

fn none_from_shell(error: &io::Error) -> Variables {
    tracing::warn!(
        error = error as &dyn Error,
        "the login shell gave no environment, it stays that of the system"
    );
    Variables::new()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use super::*;

    fn said(mut command: Command) -> String {
        let output = command.output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    /// A program that waits for the environment starts also when there is none.
    #[test]
    fn a_program_gets_what_the_login_shell_says() {
        let folder = tempfile::tempdir().unwrap();
        let profile = "sleep 0.2; export AIGENT_TEST_SHELL='of the shell'";
        let shell = script(&folder, profile).into_os_string();
        let environment = Environment::of_login_shell(shell, LIMIT);
        assert_eq!(environment.variables_now(), None);
        let mut command = environment.command("sh");
        command.args(["-c", "echo $AIGENT_TEST_SHELL"]);
        assert_eq!(said(command), "of the shell");
        assert_eq!(
            environment.text("AIGENT_TEST_SHELL").as_deref(),
            Some("of the shell")
        );
        // What is the same in the application is not handed on, and the application has nothing new.
        assert!(!environment.variables().contains_key(OsStr::new("HOME")));
        assert_eq!(environment.variable("HOME"), env::var_os("HOME"));
        assert_eq!(env::var_os("AIGENT_TEST_SHELL"), None);

        let broken = script(&folder, "exit 3").into_os_string();
        let environment = Environment::of_login_shell(broken, LIMIT);
        assert_eq!(environment.variables(), &Variables::new());
    }

    #[test]
    fn a_program_is_looked_for_by_the_path_of_the_environment() {
        let folder = tempfile::tempdir().unwrap();
        script(&folder, "echo found; exit");
        let path = ("PATH".into(), folder.path().into());
        let command = Environment::with([path]).command("shell");
        assert_eq!(said(command), "found");
        let missing = Environment::inherited().command("shell").output();
        missing.unwrap_err();
    }

    /// A shell that does what a profile could, and then what it was asked for.
    fn script(folder: &tempfile::TempDir, profile: &str) -> PathBuf {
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
        let variables =
            shell::read(command(&script(&folder, profile)), LIMIT).unwrap();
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
            shell::read(command(&shell), limit).unwrap_err().to_string()
        };
        assert_eq!(run("exit 3", LIMIT), "it printed none, exit status: 3");
        let started = Instant::now();
        let waits = run("sleep 60", Duration::from_millis(200));
        assert!(waits.contains("has not ended"), "{waits}");
        assert!(started.elapsed() < Duration::from_secs(30));
        shell::read(command(Path::new("/no/such/shell")), LIMIT).unwrap_err();
    }
}

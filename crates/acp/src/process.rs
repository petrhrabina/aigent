//! Spawning, watching and killing the agent process.
//!
//! On Unix the child is the leader of its own process group, so that killing
//! the group also ends whatever the agent started (the `claude-agent-acp`
//! adapter runs the `claude` CLI as a child). The group is killed whenever the
//! agent exits, for whatever reason, so no grandchild outlives it.

use std::{
    io,
    path::PathBuf,
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

/// The program to run as the agent.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AgentCommand {
    /// Executable to start; looked up in `PATH` when it is not a path.
    pub program: PathBuf,
    /// Arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables added to (or overriding) the inherited ones.
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Working directory of the process; inherited when `None`.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
}

impl AgentCommand {
    /// A command without arguments, extra environment or working directory.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
        }
    }

    /// Adds one argument.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Adds several arguments.
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Sets one environment variable.
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Sets the working directory.
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }
}

/// How the agent process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitStatus {
    /// Exit code, when the process exited by itself.
    pub code: Option<i32>,
    /// Signal number, when a signal ended the process (Unix only).
    pub signal: Option<i32>,
}

impl ExitStatus {
    /// Whether the process exited with code 0.
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

impl std::fmt::Display for ExitStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.code, self.signal) {
            (Some(code), _) => write!(f, "exit code {code}"),
            (None, Some(signal)) => write!(f, "signal {signal}"),
            (None, None) => f.write_str("unknown exit status"),
        }
    }
}

impl From<std::process::ExitStatus> for ExitStatus {
    fn from(status: std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status);
        #[cfg(not(unix))]
        let signal = None;
        Self {
            code: status.code(),
            signal,
        }
    }
}

/// The standard streams of a freshly spawned agent.
pub(crate) struct AgentPipes {
    pub(crate) stdin: ChildStdin,
    pub(crate) stdout: ChildStdout,
    pub(crate) stderr: ChildStderr,
}

struct ProcessState {
    child: Child,
    /// Set once the process was reaped. `Err` keeps the text of a wait error.
    exit: Option<Result<ExitStatus, String>>,
}

/// A running (or finished) agent process.
pub(crate) struct AgentProcess {
    pid: u32,
    state: Mutex<ProcessState>,
    exited: Condvar,
}

impl AgentProcess {
    /// Starts the agent with piped standard streams.
    pub(crate) fn spawn(command: &AgentCommand) -> io::Result<(Self, AgentPipes)> {
        let mut cmd = Command::new(&command.program);
        cmd.args(&command.args);
        cmd.envs(command.env.iter().map(|(k, v)| (k, v)));
        if let Some(cwd) = &command.cwd {
            cmd.current_dir(cwd);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Own process group: lets `kill_tree` reach grandchildren and keeps
            // a Ctrl-C in the editor's terminal from hitting the agent.
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW, as for the language servers in lapce-proxy.
            cmd.creation_flags(0x08000000);
        }

        let mut child = cmd.spawn()?;
        let pipes =
            match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
                (Some(stdin), Some(stdout), Some(stderr)) => AgentPipes {
                    stdin,
                    stdout,
                    stderr,
                },
                _ => {
                    // Cannot happen with `Stdio::piped()`, but never leave a
                    // process behind if it does.
                    if let Err(err) = child.kill() {
                        tracing::warn!(
                            "acp: could not kill agent without pipes: {err}"
                        );
                    }
                    if let Err(err) = child.wait() {
                        tracing::warn!(
                            "acp: could not reap agent without pipes: {err}"
                        );
                    }
                    return Err(io::Error::other(
                        "agent process has no piped stdio",
                    ));
                }
            };
        let process = Self {
            pid: child.id(),
            state: Mutex::new(ProcessState { child, exit: None }),
            exited: Condvar::new(),
        };
        Ok((process, pipes))
    }

    /// Operating system id of the agent process.
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    /// Blocks until the process has exited, reaps it and kills what is left
    /// of its process group. Must be called exactly once, from the thread
    /// that watches the process.
    pub(crate) fn wait(&self) -> Result<ExitStatus, String> {
        #[cfg(unix)]
        {
            // Wait without reaping: while the zombie exists its pid (and thus
            // the process group id) cannot be reused, so the group kill below
            // can never hit an unrelated process.
            if let Err(err) = wait_without_reaping(self.pid) {
                tracing::warn!(
                    "acp: waitid on agent {} failed ({err}), falling back to wait",
                    self.pid
                );
            }
            let mut state = self.state.lock();
            kill_group(self.pid);
            let exit = state
                .child
                .wait()
                .map(ExitStatus::from)
                .map_err(|err| err.to_string());
            state.exit = Some(exit.clone());
            self.exited.notify_all();
            exit
        }
        #[cfg(not(unix))]
        {
            // No blocking wait that can be shared with `kill_tree`, so poll.
            loop {
                {
                    let mut state = self.state.lock();
                    let exit = match state.child.try_wait() {
                        Ok(Some(status)) => Some(Ok(ExitStatus::from(status))),
                        Ok(None) => None,
                        Err(err) => Some(Err(err.to_string())),
                    };
                    if let Some(exit) = exit {
                        state.exit = Some(exit.clone());
                        self.exited.notify_all();
                        return exit;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// Waits up to `timeout` for the process to be reaped by [`Self::wait`].
    /// Returns whether it has exited.
    pub(crate) fn wait_exited(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock();
        while state.exit.is_none() {
            if self.exited.wait_until(&mut state, deadline).timed_out() {
                return state.exit.is_some();
            }
        }
        true
    }

    /// Forcibly ends the process (and, on Unix, its whole process group) if it
    /// is still running. Returns whether a kill was attempted.
    pub(crate) fn kill_tree(&self) -> bool {
        // Holding the lock means `wait` cannot reap concurrently, so the pid
        // still belongs to our child.
        #[cfg_attr(unix, allow(unused_mut))]
        let mut state = self.state.lock();
        if state.exit.is_some() {
            return false;
        }
        #[cfg(unix)]
        kill_group(self.pid);
        #[cfg(not(unix))]
        if let Err(err) = state.child.kill() {
            tracing::warn!("acp: could not kill agent {}: {err}", self.pid);
        }
        true
    }
}

/// Blocks until `pid` is a zombie, leaving it for `Child::wait` to reap.
#[cfg(unix)]
fn wait_without_reaping(pid: u32) -> io::Result<()> {
    loop {
        // SAFETY: `info` is a valid, writable `siginfo_t`; `waitid` only
        // writes into it. The pid is our own unreaped child.
        let result = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

/// Sends SIGKILL to the process group led by `pid`.
#[cfg(unix)]
fn kill_group(pid: u32) {
    // SAFETY: plain syscall without pointers. The caller guarantees that
    // `pid` is our child and has not been reaped, so the group id is ours.
    let result = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
    if result != 0 {
        let err = io::Error::last_os_error();
        // ESRCH: the group is already gone. EPERM: macOS reports it when the
        // only member left is the zombie leader. Both mean nothing to kill.
        match err.raw_os_error() {
            Some(libc::ESRCH) | Some(libc::EPERM) => {}
            _ => tracing::warn!("acp: could not kill process group {pid}: {err}"),
        }
    }
}

//! Lapce's integration tests, each in its own process: see [`driver`] for writing one.
//!
//! ```text
//! cargo test -p lapce --features test-support --test app
//! ```
//!
//! With `--features test-support,automation` and `LAPCE_TEST_BACKEND=window`, the same tests
//! drive the Lapce binary in a real window instead; that needs a display.
//!
//! What needs more than this project runs only when it is asked for, see [`Only`]:
//!
//! | `--only` | Runs | Task |
//! | --- | --- | --- |
//! | `window` | what can drive a real window, with the backend above | `test:system` |
//! | `visual` | what compares pictures of the window, on macOS | `test:visual` |
//! | `integration` | what needs the folder of Builders | `test:integration` |
//! | `e2e` | what needs the real Claude, and spends its quota | `test:e2e` |

mod agent;
mod bridge;
mod builders;
mod caret;
mod colours;
mod diff;
mod driver;
mod e2e;
mod errors;
mod first_line;
mod language_server;
mod layout;
mod line_errors;
mod markdown_more;
mod markdown_preview;
mod pages;
mod pages_more;
mod pictures;
mod projects;
mod projects_more;
mod reach;
mod servers;
mod terminal;
mod tests;
mod threads;
mod threads_ask;
mod threads_input;
mod threads_runs;
mod threads_write;
mod tips;
mod toggles;
mod visual;
mod workflows;
mod workflows_more;
mod wrapped;

use std::{
    io::Read,
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

/// One test: a name, its body, and where it runs.
pub struct Test {
    pub name: &'static str,
    pub body: fn(),
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Runs in both backends.
    Both,
    /// Reads Lapce's own state, so runs headless only.
    HeadlessOnly,
    /// Starts or watches Lapce's process, so runs in the window backend only.
    WindowOnly,
    /// Needs the folder of Builders, so runs only with `--only integration`, headless: see
    /// [`builders`].
    Builders,
    /// Compares a picture of the window with a stored one, so runs only with `--only visual`,
    /// headless: see [`visual`].
    Visual,
    /// Asks the real Claude, so runs only with `--only e2e`, headless: see [`e2e`].
    EndToEnd,
    /// Run only by another test, which checks how it fails; never listed or run on its own.
    Inner,
}

impl Test {
    pub const fn both(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::Both,
        }
    }

    pub const fn headless_only(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::HeadlessOnly,
        }
    }

    pub const fn window_only(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::WindowOnly,
        }
    }

    pub const fn builders(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::Builders,
        }
    }

    pub const fn visual(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::Visual,
        }
    }

    pub const fn e2e(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::EndToEnd,
        }
    }

    pub const fn inner(name: &'static str, body: fn()) -> Test {
        Test {
            name,
            body,
            kind: Kind::Inner,
        }
    }
}

/// The tests that run only when they are asked for by `--only`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Only {
    Window,
    Visual,
    Integration,
    EndToEnd,
}

impl Only {
    const FLAG: &str = "--only";

    fn from_args(args: &[String]) -> Option<Only> {
        let at = args.iter().position(|arg| arg == Self::FLAG)?;
        match args.get(at + 1).map(String::as_str) {
            Some("window") => Some(Only::Window),
            Some("visual") => Some(Only::Visual),
            Some("integration") => Some(Only::Integration),
            Some("e2e") => Some(Only::EndToEnd),
            other => panic!(
                "{} is window, visual, integration or e2e, not {other:?}",
                Self::FLAG
            ),
        }
    }

    /// Whether a test of `kind` runs when `only` is asked for, or nothing in particular.
    fn takes(only: Option<Only>, kind: Kind) -> bool {
        match kind {
            Kind::Both | Kind::WindowOnly => {
                matches!(only, None | Some(Only::Window))
            }
            Kind::HeadlessOnly => only.is_none(),
            Kind::Visual => only == Some(Only::Visual),
            Kind::Builders => only == Some(Only::Integration),
            Kind::EndToEnd => only == Some(Only::EndToEnd),
            Kind::Inner => false,
        }
    }
}

/// Why `backend` cannot run a test of `kind`, if so.
fn ignored(kind: Kind, backend: driver::Backend) -> Option<&'static str> {
    use driver::Backend::{Headless, Window};
    match (kind, backend) {
        (
            Kind::HeadlessOnly | Kind::Visual | Kind::Builders | Kind::EndToEnd,
            Window,
        ) => Some("reads Aigent's state"),
        (Kind::WindowOnly, Headless) => Some("drives the Aigent binary"),
        _ => None,
    }
}

/// How long one test's process may run before it and every process it started are killed.
const PROCESS_BOUND: Duration = Duration::from_secs(180);

/// Set in a test's own process to the test it runs.
const RUN_ONE: &str = "LAPCE_TEST_RUN";

/// Which part of the tests runs, for CI to divide them among machines: `2/4` is the second of
/// four parts, and `0/4` none of them.
const SHARD: &str = "LAPCE_TEST_SHARD";

/// The part and the number of parts [`SHARD`] asks for.
fn shard() -> Option<(usize, usize)> {
    let text = std::env::var(SHARD).ok()?;
    let parsed = text
        .split_once('/')
        .and_then(|(part, parts)| Some((part.parse().ok()?, parts.parse().ok()?)));
    match parsed {
        Some((part, parts)) if part <= parts && parts > 0 => Some((part, parts)),
        _ => panic!("{SHARD}={text}: a part and their number is needed, as 2/4"),
    }
}

fn all() -> impl Iterator<Item = &'static Test> {
    tests::ALL
        .iter()
        .chain(visual::ALL)
        .chain(builders::ALL)
        .chain(e2e::ALL)
}

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(language_server::SERVE) {
        let script = args.next().expect("the script's path");
        language_server::serve(std::path::Path::new(&script));
    }
    if let Ok(name) = std::env::var(RUN_ONE) {
        let test = all()
            .find(|test| test.name == name)
            .unwrap_or_else(|| panic!("no test named {name}"));
        driver::run_in_this_process(test);
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let exact = flag("--exact");
    let nocapture = flag("--nocapture");
    let filters: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            !a.starts_with('-')
                && args.get(i.wrapping_sub(1)).is_none_or(|before| {
                    !["--format", "--test-threads", "--skip", Only::FLAG]
                        .contains(&before.as_str())
                })
        })
        .map(|(_, a)| a)
        .collect();
    let skips: Vec<&str> = args
        .iter()
        .enumerate()
        .filter_map(|(i, a)| match a.strip_prefix("--skip=") {
            Some(value) => Some(value),
            None if a == "--skip" => args.get(i + 1).map(String::as_str),
            None => None,
        })
        .collect();
    let matches = |name: &str, pattern: &str| {
        if exact {
            name == pattern
        } else {
            name.contains(pattern)
        }
    };
    let backend = driver::Backend::from_env();
    let only = Only::from_args(&args);
    let selected: Vec<&Test> = all()
        .filter(|test| Only::takes(only, test.kind))
        .filter(|test| {
            filters.is_empty() || filters.iter().any(|f| matches(test.name, f))
        })
        .filter(|test| !skips.iter().any(|skip| matches(test.name, skip)))
        // Every so many, not a run of them: neighbours are alike, and so is how long they take.
        .enumerate()
        .filter(|(at, _)| shard().is_none_or(|(part, parts)| at % parts + 1 == part))
        .map(|(_, test)| test)
        .collect();

    if flag("--list") {
        // As the standard runner does it, which nextest relies on.
        let all = !flag("--ignored");
        let listed = |test: &&&Test| all || ignored(test.kind, backend).is_some();
        for test in selected.iter().filter(listed) {
            println!("{}: test", test.name);
        }
        return;
    }

    let threads = args
        .iter()
        .position(|a| a == "--test-threads")
        .and_then(|i| args.get(i + 1)?.parse().ok())
        .unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        });
    println!("\nrunning {} tests", selected.len());
    let queue = Mutex::new(selected.into_iter());
    let failed = Mutex::new(Vec::new());
    let (passed, skipped) = (Mutex::new(0), Mutex::new(0));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let Some(test) = queue.lock().unwrap().next() else {
                        return;
                    };
                    if let Some(why) = ignored(test.kind, backend) {
                        println!("test {} ... ignored, {why}", test.name);
                        *skipped.lock().unwrap() += 1;
                        continue;
                    }
                    let outcome = run_in_child(test.name);
                    match outcome {
                        Ok(output) => {
                            if nocapture {
                                print!("{output}");
                            }
                            println!("test {} ... ok", test.name);
                            *passed.lock().unwrap() += 1;
                        }
                        Err(output) => {
                            println!("test {} ... FAILED\n{output}", test.name);
                            failed.lock().unwrap().push(test.name);
                        }
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    let (passed, skipped) =
        (passed.into_inner().unwrap(), skipped.into_inner().unwrap());
    println!(
        "\ntest result: {}. {passed} passed; {} failed; {skipped} ignored",
        if failed.is_empty() { "ok" } else { "FAILED" },
        failed.len()
    );
    if only.is_none() && filters.is_empty() {
        let count = |kind| all().filter(|test| test.kind == kind).count();
        println!(
            "not run here: {} of the looks (task test:visual), {} over Builders \
             (task test:integration), {} with the real Claude (task test:e2e)",
            count(Kind::Visual),
            count(Kind::Builders),
            count(Kind::EndToEnd)
        );
    }
    if !failed.is_empty() {
        println!("failures: {}", failed.join(", "));
        std::process::exit(101);
    }
}

/// Runs `name` in a new process of this binary, in a process group of its own, and kills the
/// group when the test ends or at [`PROCESS_BOUND`]. Returns the process's output.
pub fn run_in_child(name: &str) -> Result<String, String> {
    run_in_child_with(name, &[])
}

/// [`run_in_child`], with `env` set for the test's process.
pub fn run_in_child_with(
    name: &str,
    env: &[(&str, &str)],
) -> Result<String, String> {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .envs(env.iter().copied())
        .env(RUN_ONE, name)
        .env("FLOEM_RUN_TRACES_LABEL", name)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().expect("the test's process starts");
    let output = collect_output(&mut child);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() >= PROCESS_BOUND {
            kill_tree(child.id());
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    kill_group(&mut child);
    let output = output.recv().unwrap_or_default();
    match status {
        Some(status) if status.success() => Ok(output),
        Some(status) => {
            Err(format!("{output}\nthe test's process ended with {status}"))
        }
        None => Err(format!(
            "{output}\nthe test's process was killed at {PROCESS_BOUND:?}"
        )),
    }
}

/// The child's standard output and error, read on threads so neither pipe fills.
fn collect_output(child: &mut std::process::Child) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        let err = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = err.read_to_string(&mut text);
            text
        });
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text.push_str(&err.join().unwrap_or_default());
        let _ = sender.send(text);
    });
    receiver
}

/// The processes descended from `pid`, children first, as `ps` lists them now.
pub fn descendants(pid: u32) -> Vec<u32> {
    let ps = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .stdout(Stdio::piped())
        .spawn()
        .expect("ps runs");
    let ps_pid = ps.id();
    let listed = ps.wait_with_output().expect("ps runs");
    let pairs: Vec<(u32, u32)> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
        })
        .collect();
    let mut found = Vec::new();
    let mut parents = vec![pid];
    while let Some(parent) = parents.pop() {
        for &(child, _) in pairs
            .iter()
            .filter(|(pid, ppid)| *ppid == parent && *pid != ps_pid)
        {
            found.push(child);
            parents.push(child);
        }
    }
    found
}

/// Kills `pid`'s descendants: a terminal's shell starts a session of its own, so it leaves the
/// test's process group, and once the test's process ends it is no longer its descendant.
pub fn kill_tree(pid: u32) {
    for descendant in descendants(pid) {
        // SAFETY: kill only sends a signal, to a pid `ps` listed as a descendant just now.
        unsafe {
            libc::kill(descendant as libc::pid_t, libc::SIGKILL);
        }
    }
}

/// Kills the test's process and every process in its group: the shells and the Lapce binary it
/// started.
fn kill_group(child: &mut std::process::Child) {
    {
        // SAFETY: kill only sends a signal. The group's id is the child's pid, from
        // `process_group(0)`; the system keeps that id from a new process while any process of
        // the group lives, so the id can name another process only once this group is empty.
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

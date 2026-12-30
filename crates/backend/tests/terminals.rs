//! Terminals over the real proxy with `/bin/sh`, in a temporary folder. The shell reads no file of the
//! user and writes its history to the temporary home.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use backend::{LocalBackend, ShellSettings};
use domain::{
    Backend, ErrorKind, Feature, NewTerminal, OpenedTerminal, TerminalOutput,
    TerminalSize,
};
use futures::StreamExt;
use store::Store;

/// Far more than it takes on a busy computer. It is reached only when the thing never comes.
const LIMIT: Duration = Duration::from_secs(20);

const SIZE: TerminalSize = TerminalSize {
    columns: 71,
    lines: 13,
};

struct Test {
    backend: LocalBackend,
    cwd: PathBuf,
    folder: tempfile::TempDir,
}

fn start() -> Test {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("home");
    paths::Directory::set_home(&home).unwrap();
    let cwd = folder.path().canonicalize().unwrap().join("app");
    fs::create_dir(&cwd).unwrap();
    let store = Store::open(&folder.path().join("aigent.db")).unwrap();
    let environment = HashMap::from(
        [("PS1", "ready> "), ("ENV", ""), ("HISTFILE", "")]
            .map(|(name, value)| (name.to_string(), value.to_string())),
    );
    let mut shell = ShellSettings {
        program: "/bin/sh".into(),
        arguments: Vec::new(),
        environment,
        task: folder.path().join("task").display().to_string(),
    };
    let home = home.display().to_string();
    shell.environment.insert("HOME".into(), home);
    Test {
        backend: LocalBackend::new(store).with_shell(shell),
        cwd,
        folder,
    }
}

impl Test {
    fn open(&self, task: Option<&str>) -> Reading {
        let new = NewTerminal {
            cwd: self.cwd.clone(),
            folder: self.cwd.clone(),
            task: task.map(str::to_string),
            size: SIZE,
        };
        Reading::of(self.backend.open_terminal(&new).unwrap())
    }

    /// Puts a script in place of the program `task`.
    fn task_program(&self, script: &str) {
        let path = self.folder.path().join("task");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

struct Reading {
    terminal: OpenedTerminal,
    text: String,
}

impl Reading {
    fn of(terminal: OpenedTerminal) -> Self {
        Self {
            terminal,
            text: String::new(),
        }
    }

    /// The next thing it says, `None` when that is all.
    fn next(&mut self) -> Option<TerminalOutput> {
        let output = &mut self.terminal.output;
        let started = Instant::now();
        loop {
            match output.try_recv() {
                Ok(next) => return Some(next),
                Err(error) if error.is_closed() => return None,
                Err(_) => {}
            }
            assert!(started.elapsed() < LIMIT, "nothing came: {:?}", self.text);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Reads until the output has the text.
    fn until(&mut self, text: &str) {
        while !self.text.contains(text) {
            match self.next() {
                Some(TerminalOutput::Bytes(bytes)) => {
                    self.terminal.process.took(bytes.len());
                    self.text += &String::from_utf8_lossy(&bytes);
                }
                other => panic!("{text} did not come, {other:?}: {:?}", self.text),
            }
        }
    }

    /// Reads the rest and returns the end.
    fn end(&mut self) -> TerminalOutput {
        loop {
            match self.next().expect("the end is told") {
                TerminalOutput::Bytes(bytes) => {
                    self.terminal.process.took(bytes.len());
                    self.text += &String::from_utf8_lossy(&bytes);
                }
                end => return end,
            }
        }
    }

    fn write(&self, text: &str) {
        self.terminal.process.write(text.to_string());
    }
}

/// How many processes have this in their command.
fn count(mark: &str) -> usize {
    let list = Command::new("/bin/ps")
        .args(["-axo", "command"])
        .output()
        .unwrap();
    let list = String::from_utf8_lossy(&list.stdout).into_owned();
    list.lines().filter(|line| line.contains(mark)).count()
}

fn wait_until(what: &str, mut is_so: impl FnMut() -> bool) {
    let started = Instant::now();
    while !is_so() {
        assert!(started.elapsed() < LIMIT, "it never came: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_shell_runs_in_its_folder_with_its_size_and_ends_with_its_code() {
    let test = start();
    let mut shell = test.open(None);
    shell.until("ready> ");
    shell.write("pwd; stty size; echo $TERM $COLORTERM\r");
    shell.until("xterm-256color truecolor");
    let cwd = test.cwd.display().to_string();
    assert!(shell.text.contains(&cwd), "{}", shell.text);
    assert!(shell.text.contains("13 71"), "{}", shell.text);

    let size = TerminalSize {
        columns: 100,
        lines: 40,
    };
    shell.terminal.process.resize(size);
    shell.write("stty size\r");
    shell.until("40 100");

    shell.write("mkdir inner; cd inner; echo mo''ved\r");
    shell.until("moved");
    let folder = shell.terminal.process.folder();
    assert_eq!(folder, Some(test.cwd.join("inner")));

    shell.write("exit 7\r");
    assert_eq!(shell.end(), TerminalOutput::Ended(Some(7)));
    assert_eq!(shell.next(), None, "the end is the last");
    // What is told to it now goes nowhere.
    shell.write("echo late\r");
    assert_eq!(shell.terminal.process.running(), None);
    assert_eq!(shell.terminal.process.folder(), None);
}

#[test]
fn a_shell_begins_in_its_folder_or_in_the_root_when_that_is_gone() {
    let test = start();
    fs::create_dir(test.cwd.join("src")).unwrap();
    for (folder, expected) in [("src", "src"), ("gone", "")] {
        let new = NewTerminal {
            cwd: test.cwd.clone(),
            folder: test.cwd.join(folder),
            task: None,
            size: SIZE,
        };
        let mut shell = Reading::of(test.backend.open_terminal(&new).unwrap());
        shell.until("ready> ");
        let expected = match expected {
            "" => test.cwd.clone(),
            inner => test.cwd.join(inner),
        };
        assert_eq!(shell.terminal.process.folder(), Some(expected));
    }
}

#[test]
fn a_program_in_the_foreground_has_a_name_and_a_waiting_shell_has_none() {
    let test = start();
    let mut shell = test.open(None);
    shell.until("ready> ");
    assert_eq!(shell.terminal.process.running(), None);
    shell.write("sleep 1000\r");
    let running = || shell.terminal.process.running();
    wait_until("the program", || running().as_deref() == Some("sleep"));
    // ctrl-c
    shell.write("\x03");
    wait_until("the shell again", || running().is_none());
}

#[test]
fn a_fast_output_waits_for_its_reader_and_can_be_stopped() {
    let test = start();
    let mut shell = test.open(None);
    shell.until("ready> ");
    shell.write("yes a-long-line-of-a-fast-output\r");

    // Nobody says that the output is read, so only a part of it comes.
    let mut waiting = 0;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(1) {
        if let Ok(TerminalOutput::Bytes(bytes)) = shell.terminal.output.try_recv() {
            waiting += bytes.len();
        }
    }
    assert!(
        (100_000..1_000_000).contains(&waiting),
        "{waiting} bytes came to a reader that does not read"
    );

    // Now it is read, and it goes on.
    shell.terminal.process.took(waiting);
    let mut read = 0;
    while read < 5_000_000 {
        let Some(TerminalOutput::Bytes(bytes)) = shell.next() else {
            panic!("the output has ended");
        };
        shell.terminal.process.took(bytes.len());
        read += bytes.len();
    }

    // ctrl-c is not behind the output.
    shell.write("\x03");
    shell.write("echo sto''pped\r");
    shell.until("stopped");
    assert!(shell.text.len() < 3_000_000, "{} came", shell.text.len());
}

#[test]
fn nothing_stays_after_a_closed_terminal() {
    let test = start();
    let mut shell = test.open(None);
    shell.until("ready> ");
    // One in the background, one that ignores that its terminal is gone, one in the foreground.
    let mark = format!("31{}", std::process::id());
    shell.write(&format!("sleep {mark}1 &\r"));
    shell.write(&format!("(trap '' HUP TERM; sleep {mark}2) &\r"));
    shell.write(&format!("sleep {mark}3\r"));
    let mark = format!("sleep {mark}");
    wait_until("three programs", || count(&mark) >= 3);

    let Reading { terminal, text } = shell;
    let OpenedTerminal { process, output } = terminal;
    drop(process);
    // The end is told even so, for the application to wait for it.
    let started = Instant::now();
    let rest = futures::executor::block_on(output.collect::<Vec<_>>());
    assert!(started.elapsed() < Duration::from_secs(5), "{text}");
    assert_eq!(rest.last(), Some(&TerminalOutput::Ended(None)));
    wait_until("the end of all", || count(&mark) == 0);
}

#[test]
fn nothing_stays_after_the_end_of_the_backend_or_a_removed_workspace() {
    let test = start();
    let workspace = test.backend.add_workspace(&test.cwd).unwrap();
    let mark = format!("32{}", std::process::id());
    let command = format!("sleep {mark}");
    let mut first = test.open(None);
    first.until("ready> ");
    first.write(&format!("{command}\r"));
    wait_until("the program", || count(&command) >= 1);
    test.backend.remove_workspace(&workspace.id).unwrap();
    // Who told of its end is gone too, so the output only stops.
    while first.next().is_some() {}
    wait_until("the end", || count(&command) == 0);

    let mut second = test.open(None);
    second.until("ready> ");
    second.write(&format!("{command}\r"));
    wait_until("the program", || count(&command) >= 1);
    drop(test.backend);
    while second.next().is_some() {}
    wait_until("the end", || count(&command) == 0);
}

#[test]
fn a_task_runs_with_its_name_and_tells_its_code() {
    let test = start();
    test.task_program("echo \"runs $1 in $(pwd)\"; read line; exit 3");
    let mut task = test.open(Some("lint:all"));
    let cwd = test.cwd.display().to_string();
    task.until(&format!("runs lint:all in {cwd}"));
    let running = task.terminal.process.running();
    assert_eq!(running.as_deref(), Some("task lint:all"));
    task.write("go\r");
    assert_eq!(task.end(), TerminalOutput::Ended(Some(3)));
}

#[test]
fn a_program_that_is_not_there_says_so() {
    let test = start();
    let mut task = test.open(Some("build"));
    let TerminalOutput::Failed(reason) = task.end() else {
        panic!("it has started");
    };
    assert!(reason.contains("No such file"), "{reason}");
}

#[test]
fn tasks_are_those_the_program_lists() {
    let test = start();
    let tasks = || test.backend.tasks(&test.cwd);
    // Without a Taskfile the program is not needed.
    assert_eq!(tasks().unwrap(), domain::Listing::default());

    fs::write(test.cwd.join("Taskfile.yml"), "version: '3'\n").unwrap();
    let without = tasks().unwrap();
    assert_eq!(without.items, [] as [domain::TaskInfo; 0]);
    assert_eq!(without.problems.len(), 1, "it says what is missing");

    test.task_program(
        r#"[ "$*" = "--list --json --no-status" ] || exit 9
echo '{"tasks":[{"name":"docs:build","desc":"Build the docs","up_to_date":false}],"location":"x"}'"#,
    );
    let listed = tasks().unwrap();
    assert_eq!(listed.problems, []);
    assert_eq!(listed.items[0].name, "docs:build");
    assert_eq!(listed.items[0].description, "Build the docs");

    test.task_program("echo 'yaml: line 3' >&2; exit 104");
    let broken = tasks().unwrap_err();
    assert_eq!(broken.kind, ErrorKind::Failed);
    assert_eq!(broken.causes(), ["yaml: line 3"]);
}

#[test]
fn without_a_shell_nothing_of_it_is_offered() {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let store = Store::open(&folder.path().join("aigent.db")).unwrap();
    let backend = LocalBackend::new(store);
    assert!(!backend.offers(Feature::Terminals) && !backend.offers(Feature::Tasks));
    let error = backend.tasks(Path::new("/")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotOffered);
}

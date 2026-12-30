//! The record of everything that happens in the application, and the journal of problems.
//!
//! `run-<time>.jsonl` has each event of one run. `problems.jsonl` has each WARN, ERROR and panic of
//! all runs together with what came before them. There is one JSON on each line.
//!
//! It is written at once and synchronously, so that the last lines survive a crash.

mod calls;
mod fields;
mod journal;

use std::backtrace::Backtrace;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{env, io, panic};

use futures::channel::mpsc::UnboundedReceiver;
use serde_json::{Value, json};
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

pub use calls::{Call, Failure, SLOW, note};
use journal::Journal;
pub use journal::Problem;

/// What the user did. The last few actions are added to each problem.
pub const ACTION: &str = "aigent::action";
/// What the application showed to the user.
pub const SHOWN: &str = "aigent::shown";
/// The calls of the backend.
pub const BACKEND: &str = "aigent::backend";

/// Our crates are written from DEBUG on, libraries from WARN on. `aigent` is the binary and the
/// targets above.
const OWN_CRATES: &[&str] = &[
    "aigent",
    "app",
    "app_state",
    "app_types",
    "backend",
    "buffer",
    "claude_agent",
    "db",
    "diagnostics",
    "diff_view",
    "document",
    "domain",
    "encoding",
    "events",
    "explorer",
    "file_view",
    "fs",
    "fuzzy",
    "git",
    "git_view",
    "grammars",
    "http_client",
    "keeper",
    "language",
    "loadable",
    "math",
    "mermaid",
    "meta",
    "mock_backend",
    "overview",
    "page",
    "page_view",
    "paths",
    "plugin_host",
    "problems_view",
    "process",
    "project",
    "project_view",
    "proxy",
    "pty",
    "record",
    "release_channel",
    "root",
    "rpc",
    "search",
    "search_view",
    "settings",
    "settings_view",
    "sidebar",
    "taskfile",
    "terminal",
    "terminal_view",
    "thread",
    "thread_view",
    "transcript",
    "ui",
    "workbench",
    "workflow",
    "workflow_view",
    "workspace",
    "worktree",
];

/// The access to the records. Copies point to the same journal.
#[derive(Clone)]
pub struct Diagnostics {
    journal: Arc<Journal>,
}

impl Diagnostics {
    /// Makes the files in `folder`. It captures nothing by itself, that is what `init` and
    /// `capture` do.
    fn create(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        Ok(Self {
            journal: Arc::new(Journal::create(folder)?),
        })
    }

    /// A snapshot of the state of the application, it is added to the problems to come.
    pub fn set_state(&self, state: Value) {
        self.journal.set_state(state);
    }

    /// The problems of this run, the oldest first.
    #[must_use]
    pub fn problems(&self) -> Vec<Arc<Problem>> {
        self.journal.problems()
    }

    /// Speaks up after each problem, one from another thread too.
    #[must_use]
    pub fn watch(&self) -> UnboundedReceiver<()> {
        self.journal.watch()
    }

    #[must_use]
    pub fn run_file(&self) -> &Path {
        self.journal.run_file()
    }

    /// A clean end. When the file of the run does not have it, the application crashed.
    pub fn finish(&self) {
        self.journal.finish();
    }

    fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync + use<> {
        let filter = Targets::new()
            .with_default(LevelFilter::WARN)
            .with_targets(OWN_CRATES.iter().map(|name| (*name, LevelFilter::DEBUG)));
        tracing_subscriber::registry()
            .with(filter)
            .with(journal::JournalLayer(self.journal.clone()))
    }

    /// Writes a panic down and then lets the original hook print it to the terminal.
    pub fn install_panic_hook(&self) {
        let journal = self.journal.clone();
        let original = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let message = info
                .payload_as_str()
                .unwrap_or("panic without a text message");
            let location = info.location().map(ToString::to_string);
            journal.panic(message, location.as_deref(), &Backtrace::force_capture());
            original(info);
        }));
    }
}

/// Turns the record on for the whole application. `environment` describes the run on its first
/// line.
///
/// # Errors
///
/// Fails when the files of the log cannot be made, or when the record is on already.
pub fn init(folder: &Path, environment: Value) -> io::Result<Diagnostics> {
    let diagnostics = Diagnostics::create(folder)?;
    diagnostics
        .subscriber()
        .try_init()
        .map_err(io::Error::other)?;
    diagnostics.install_panic_hook();
    diagnostics.journal.start(environment);
    Ok(diagnostics)
}

/// A record for one test. It captures while it lives.
pub struct Capture {
    pub diagnostics: Diagnostics,
    folder: PathBuf,
    /// `None` when it captures all threads, that has no end.
    /// Held for its drop, which ends the capture.
    guard: Option<tracing::subscriber::DefaultGuard>,
}

/// Captures only what the thread of the test writes.
#[must_use]
pub fn capture(name: &str) -> Capture {
    let mut capture = Capture::create(name);
    let subscriber = capture.diagnostics.subscriber();
    capture.guard = Some(tracing::subscriber::set_default(subscriber));
    capture
}

/// Captures what all threads of the process write, those of a real backend too. It can be called
/// once in a process, and nextest gives each test a process of its own.
///
/// # Panics
///
/// Panics when the process captures already.
#[must_use]
pub fn capture_all_threads(name: &str) -> Capture {
    let capture = Capture::create(name);
    tracing::subscriber::set_global_default(capture.diagnostics.subscriber())
        .expect("the test has a process of its own, as nextest runs it");
    capture
}

impl Capture {
    fn create(name: &str) -> Self {
        let folder =
            env::temp_dir().join(format!("aigent-{name}-{}", std::process::id()));
        let diagnostics =
            Diagnostics::create(&folder).expect("the test folder can be written");
        diagnostics.journal.start(json!({ "test": name }));
        Self {
            guard: None,
            diagnostics,
            folder,
        }
    }

    /// The test fails when an error was written that it did not expect. A part of the message is
    /// compared.
    ///
    /// # Panics
    ///
    /// Panics when there was another error than the expected ones, or when one of those is missing.
    pub fn expect_errors(&self, expected: &[&str]) {
        let errors: Vec<_> = self
            .diagnostics
            .problems()
            .iter()
            .filter(|problem| problem.level() != "WARN")
            .map(|problem| problem.summary())
            .collect();
        let is_expected =
            |error: &String| expected.iter().any(|part| error.contains(part));
        assert!(
            errors.iter().all(is_expected),
            "unexpected errors: {errors:#?}"
        );
        for part in expected {
            assert!(
                errors.iter().any(|error| error.contains(part)),
                "missing error {part:?} in {errors:#?}"
            );
        }
    }

    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // When the test fails, the folder stays, so that the reason can be found.
        if !std::thread::panicking()
            && let Err(error) = fs::remove_dir_all(&self.folder)
        {
            eprintln!("cannot remove {}: {error}", self.folder.display());
        }
    }
}

#[cfg(test)]
mod tests {

    use super::OWN_CRATES;

    /// One that is missing would be written from WARN on, as if it was a library.
    #[test]
    fn every_crate_of_the_workspace_is_our_own() {
        let crates = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let folders = fs::read_dir(crates).unwrap().map(|entry| entry.unwrap());
        let mut names: Vec<String> = folders
            .filter(|folder| folder.path().join("Cargo.toml").is_file())
            .map(|folder| folder.file_name().into_string().unwrap())
            .chain(["aigent".into()])
            .collect();
        names.sort();
        assert_eq!(names, OWN_CRATES);
    }
}

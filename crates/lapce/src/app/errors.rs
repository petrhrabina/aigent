//! The journal of errors: a line of JSON for each error, with what is needed to find its cause.
//!
//! An error is what is logged at ERROR, a message of an error or a warning the user sees (logged
//! with the target [`SHOWN`]), and a panic. Its line has the last actions of the user (logged with
//! the target [`ACTION`]), the last lines of the log, and the state of all windows. The state is
//! read on the UI thread, which a thread of the journal asks for it. After a panic nobody answers
//! any more, so a panic has the state of the last answer.
//!
//! Of a text that is not saved the state has only the length. See `docs/errors.md`.

use std::{
    collections::{HashMap, VecDeque},
    fmt::Write as _,
    io::Write as _,
    path::Path,
    sync::{
        Mutex, MutexGuard, OnceLock,
        mpsc::{Receiver, Sender, SyncSender, channel, sync_channel},
    },
    time::{Duration, Instant},
};

use chrono::{DateTime, Local, Utc};
use language::{directory::Directory, meta};
use serde_json::{Value, json};
use tracing::{Level, level_filters::LevelFilter};
use tracing_subscriber::filter::Targets;

/// The target of what the user does: a command, a click, a file that is opened.
pub(super) const ACTION: &str = "aigent::action";
/// The target of an error or a warning the user is shown.
pub(super) const SHOWN: &str = "aigent::shown";
/// The target of the panic hook.
const PANIC: &str = "lapce::panic_hook";

/// How many of the last actions and lines of the log an error has.
const ACTIONS: usize = 40;
const LINES: usize = 60;
/// How much of a line of the log and of an error's message is kept, in bytes.
const LINE: usize = 400;
const MESSAGE: usize = 8000;
/// How long the UI thread may take to tell the state. One that hangs is an error of its own.
const ANSWER: Duration = Duration::from_secs(2);
/// The state is asked for after an action, at most this often, for a panic that may come.
const REFRESH: Duration = Duration::from_secs(5);
/// The same error again within this time is only counted.
const AGAIN: Duration = Duration::from_secs(10);
/// How many files, one for each day, are kept.
const FILES: usize = 14;

type Ask = Box<dyn Fn(SyncSender<Value>) + Send>;

/// Asks the UI thread for the state.
static ASK: Mutex<Option<Ask>> = Mutex::new(None);
/// The last state that was told.
static STATE: Mutex<Value> = Mutex::new(Value::Null);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Has the journal ask `ask` for the state from now on.
pub(super) fn ask_with(ask: impl Fn(SyncSender<Value>) + Send + 'static) {
    *lock(&ASK) = Some(Box::new(ask));
}

/// What the journal needs to see of the log.
pub(super) fn targets(crates: impl IntoIterator<Item = &'static str>) -> Targets {
    Targets::new()
        .with_targets(crates.into_iter().map(|name| (name, LevelFilter::DEBUG)))
        .with_target(ACTION, LevelFilter::DEBUG)
        .with_target(SHOWN, LevelFilter::DEBUG)
        .with_default(LevelFilter::WARN)
}

enum Job {
    Error(Box<Value>),
    /// The user has done something.
    Acted,
}

/// The part of the log that writes the journal.
pub(super) struct Journal {
    last: Mutex<Last>,
    jobs: Mutex<Sender<Job>>,
}

#[derive(Default)]
struct Last {
    actions: VecDeque<String>,
    lines: VecDeque<String>,
}

impl Journal {
    pub(super) fn start() -> Self {
        let (jobs, waiting) = channel();
        let work = move || write_all(&waiting);
        let thread = std::thread::Builder::new().name("errors".to_string());
        if let Err(err) = thread.spawn(work) {
            eprintln!("errors are not written to the journal: {err}");
        }
        Self {
            last: Mutex::default(),
            jobs: Mutex::new(jobs),
        }
    }

    fn send(&self, job: Job) {
        // The thread is gone only when it could not be started, which was told.
        let _ = lock(&self.jobs).send(job);
    }
}

impl<C: tracing::Collect> tracing_subscriber::subscribe::Subscribe<C> for Journal {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::subscribe::Context<'_, C>,
    ) {
        let metadata = event.metadata();
        let (level, target) = (*metadata.level(), metadata.target());
        let is_error = level == Level::ERROR || target == SHOWN;
        // Before the lock: a value may log while it is formatted.
        let mut fields = Fields::new(if is_error { MESSAGE } else { LINE });
        event.record(&mut fields);
        let now = Utc::now();
        let mut last = match self.last.try_lock() {
            Ok(last) => last,
            Err(std::sync::TryLockError::Poisoned(last)) => last.into_inner(),
            // This thread may have panicked with it.
            Err(std::sync::TryLockError::WouldBlock) if target == PANIC => return,
            Err(std::sync::TryLockError::WouldBlock) => lock(&self.last),
        };
        if target == ACTION {
            let action = format!("{} {}", time(now), fields.message.text);
            push(&mut last.actions, action, ACTIONS);
            drop(last);
            return self.send(Job::Acted);
        }
        if is_error {
            let error = json!({
                "time": now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                "kind": match target {
                    PANIC => "panic",
                    SHOWN => "shown",
                    _ => "log",
                },
                "level": level.as_str(),
                "target": target,
                "title": fields.title,
                "message": fields.message.text,
                "at": metadata.file().map(|file| {
                    format!("{file}:{}", metadata.line().unwrap_or(0))
                }),
                "thread": std::thread::current().name(),
                "version": meta::VERSION,
                "pid": std::process::id(),
                "actions": last.actions,
                "log": last.lines,
            });
            if target == PANIC {
                // The process may end right after this.
                let state = STATE.try_lock().map(|state| state.clone());
                append(with_state(error, state.unwrap_or_default(), true));
            } else {
                self.send(Job::Error(Box::new(error)));
            }
        }
        let mut line = format!("{} {level} {target}: ", time(now));
        line.push_str(cut(&fields.message.text, LINE));
        push(&mut last.lines, line, LINES);
    }
}

fn time(now: DateTime<Utc>) -> impl std::fmt::Display {
    now.format("%H:%M:%S%.3f")
}

fn push(into: &mut VecDeque<String>, text: String, most: usize) {
    if into.len() == most {
        into.pop_front();
    }
    into.push_back(text);
}

/// The first `most` bytes of `text`, or a little less: no character is cut.
fn cut(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}

/// Text that takes no more than there is room for. What a server sends can be very long.
struct Short {
    text: String,
    most: usize,
}

impl std::fmt::Write for Short {
    fn write_str(&mut self, more: &str) -> std::fmt::Result {
        let part = cut(more, self.most.saturating_sub(self.text.len()));
        self.text.push_str(part);
        // An error ends the formatting.
        if part.len() == more.len() {
            Ok(())
        } else {
            self.text.push('…');
            self.most = 0;
            Err(std::fmt::Error)
        }
    }
}

/// What an event says: its message with the other fields after it by name, and its title.
struct Fields {
    message: Short,
    title: Option<String>,
}

impl Fields {
    fn new(most: usize) -> Self {
        let text = String::new();
        Self {
            message: Short { text, most },
            title: None,
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "title" {
            self.title = Some(value.to_string());
        } else {
            self.record_debug(field, &value);
        }
    }

    fn record_debug(
        &mut self,
        field: &tracing::field::Field,
        value: &dyn std::fmt::Debug,
    ) {
        // It fails when there is no more room.
        let _ = if field.name() == "message" {
            write!(self.message, "{value:?}")
        } else {
            write!(self.message, " {}={value:?}", field.name())
        };
    }
}

/// `error` with the state of the windows.
fn with_state(mut error: Value, state: Value, is_last: bool) -> Value {
    if state.is_null() {
        error["state_missing"] = json!("the windows did not tell it");
    } else if is_last {
        error["state_from"] = json!("the last action before the error");
    }
    error["state"] = state;
    error
}

/// Asks for the state, and keeps it.
fn ask() -> Option<Value> {
    let (send, answer) = sync_channel(1);
    (lock(&ASK).as_ref()?)(send);
    let state = answer.recv_timeout(ANSWER).ok()?;
    lock(&STATE).clone_from(&state);
    Some(state)
}

fn write_all(jobs: &Receiver<Job>) {
    let mut repeats = Repeats::default();
    let mut asked: Option<Instant> = None;
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Acted => {
                if asked.is_none_or(|asked| asked.elapsed() > REFRESH) {
                    ask();
                    asked = Some(Instant::now());
                }
            }
            Job::Error(error) => {
                let key = format!("{}\n{}", error["target"], error["message"]);
                let Some(left_out) = repeats.is_new(key, Instant::now()) else {
                    continue;
                };
                let (state, is_last) = match ask() {
                    Some(state) => (state, false),
                    None => (lock(&STATE).clone(), true),
                };
                let mut error = with_state(*error, state, is_last);
                if left_out > 0 {
                    error["repeated_before"] = json!(left_out);
                }
                append(error);
            }
        }
    }
}

/// When each error was last written, and how often it has come since.
#[derive(Default)]
struct Repeats(HashMap<String, (Instant, usize)>);

impl Repeats {
    /// Whether the error is to be written, with how often it was left out before.
    fn is_new(&mut self, key: String, now: Instant) -> Option<usize> {
        // What nobody will ask for is forgotten.
        self.0.retain(|_, (at, left_out)| {
            *left_out > 0 || now.duration_since(*at) < AGAIN
        });
        if let Some((at, left_out)) = self.0.get_mut(&key)
            && now.duration_since(*at) < AGAIN
        {
            *left_out += 1;
            return None;
        }
        let before = self.0.insert(key, (now, 0));
        Some(before.map_or(0, |(_, left_out)| left_out))
    }
}

/// Adds the line to the file of today, in one write, so that two processes do not mix theirs.
fn append(error: Value) {
    static IS_TOLD: OnceLock<()> = OnceLock::new();
    let written = Directory::errors_directory()
        .ok_or_else(|| std::io::Error::other("there is no folder for it"))
        .and_then(|folder| write_line(&folder, &format!("{error}\n")));
    if let Err(err) = written {
        // Not to the log, which would come here again.
        IS_TOLD.get_or_init(|| eprintln!("the journal of errors: {err}"));
    }
}

fn write_line(folder: &Path, line: &str) -> std::io::Result<()> {
    let path =
        folder.join(Directory::errors_file_name(Local::now().format("%Y-%m-%d")));
    let is_new = !path.exists();
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&path)?.write_all(line.as_bytes())?;
    if is_new {
        remove_old(folder)?;
    }
    Ok(())
}

/// Leaves the files of the last days.
fn remove_old(folder: &Path) -> std::io::Result<()> {
    let entries = folder.read_dir()?.flatten().map(|entry| entry.path());
    let is_ours = |path: &Path| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| {
            name.starts_with("errors-") && name.ends_with(".jsonl")
        })
    };
    let mut files: Vec<_> = entries.filter(|path| is_ours(path)).collect();
    // The names sort by day.
    files.sort();
    for old in files.iter().rev().skip(FILES) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_value_is_cut_between_characters() {
        let mut short = Short {
            text: String::new(),
            most: 5,
        };
        assert!(short.write_str("ab\u{e1}\u{e1}\u{e1}").is_err());
        assert_eq!(short.text, "ab\u{e1}\u{2026}");
        assert!(short.write_str("c").is_err());
    }

    #[test]
    fn an_error_that_repeats_is_counted() {
        let mut repeats = Repeats::default();
        let start = Instant::now();
        let mut at = |name: &str, seconds| {
            repeats.is_new(name.to_string(), start + Duration::from_secs(seconds))
        };
        assert_eq!(at("a", 0), Some(0));
        assert_eq!(at("a", 1), None);
        assert_eq!(at("b", 2), Some(0));
        assert_eq!(at("a", 9), None);
        assert_eq!(at("a", 11), Some(2));
        assert_eq!(at("a", 30), Some(0));
    }

    #[test]
    fn the_files_of_the_last_days_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        for day in 1..=20 {
            let name = Directory::errors_file_name(format!("2026-01-{day:02}"));
            std::fs::write(folder.path().join(name), "").unwrap();
        }
        std::fs::write(folder.path().join("notes.txt"), "").unwrap();
        remove_old(folder.path()).unwrap();
        let has = |name: &str| folder.path().join(name).exists();
        assert!(has("notes.txt"));
        assert!(has("errors-2026-01-07.jsonl") && !has("errors-2026-01-06.jsonl"));
    }
}

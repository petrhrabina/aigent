//! Writes events to the file of the run and problems to the journal.

use std::backtrace::Backtrace;
use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use jiff::ZonedDateTime;
use serde_json::{Value, json};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use crate::ACTION;
use crate::fields::Fields;

/// How many of the last actions and lines of the log are added to a problem.
const KEPT_ACTIONS: usize = 40;
const KEPT_LINES: usize = 60;
/// For this long the same problem is only counted.
const REPEAT_WINDOW: Duration = Duration::from_secs(10);

/// The library tries fonts that macOS does not have at each start and warns about them. A block of
/// code in a language without colours (such as mermaid) is shown as plain text. These warnings stay
/// in the file of the run, among the problems they would only hide the real ones.
const EXPECTED_WARNINGS: [&str; 3] = [
    "gpui::text_system",
    "gpui_platform_apple::text_system",
    "gpui_component::highlighter::highlighter",
];

/// One record of the journal.
#[derive(Debug)]
pub struct Problem {
    pub record: Value,
    /// How many times the same problem came again right after it was written.
    pub repeated: u64,
}

impl Problem {
    fn text(&self, key: &str) -> &str {
        self.record[key].as_str().unwrap_or_default()
    }

    /// `WARN`, `ERROR` or `PANIC`.
    #[must_use]
    pub fn level(&self) -> &str {
        self.text("level")
    }

    #[must_use]
    pub fn time(&self) -> &str {
        self.text("time")
    }

    #[must_use]
    pub fn message(&self) -> &str {
        self.text("message")
    }

    /// The message and the chain of causes on one line.
    pub fn summary(&self) -> String {
        let causes = self.record["error"].as_array().into_iter().flatten();
        std::iter::once(self.message())
            .chain(causes.filter_map(Value::as_str))
            .collect::<Vec<_>>()
            .join(": ")
    }
}

struct Repeat {
    since: Instant,
    /// How many repetitions are not in the file yet.
    count: u64,
    /// The index in `Inner::problems`.
    index: usize,
}

struct Inner {
    run_file: File,
    problems_file: File,
    actions: VecDeque<Value>,
    lines: VecDeque<Value>,
    state: Value,
    problems: Vec<Arc<Problem>>,
    repeats: HashMap<String, Repeat>,
    watchers: Vec<UnboundedSender<()>>,
}

pub struct Journal {
    /// The name of the run, it joins a record of the journal with the file of the run.
    run: String,
    run_path: PathBuf,
    inner: Mutex<Inner>,
}

impl Journal {
    pub fn create(folder: &Path) -> io::Result<Self> {
        let run = ZonedDateTime::now()
            .strftime("run-%Y-%m-%dT%H-%M-%S")
            .to_string();
        // Two runs started in the same second must not mix.
        let run = format!("{run}-{}", std::process::id());
        let run_path = folder.join(format!("{run}.jsonl"));
        let append =
            |path: &Path| OpenOptions::new().create(true).append(true).open(path);

        Ok(Self {
            inner: Mutex::new(Inner {
                run_file: append(&run_path)?,
                problems_file: append(&folder.join("problems.jsonl"))?,
                actions: VecDeque::new(),
                lines: VecDeque::new(),
                state: Value::Null,
                problems: Vec::new(),
                repeats: HashMap::new(),
                watchers: Vec::new(),
            }),
            run,
            run_path,
        })
    }

    /// A panic during a write must not silence the records to come, so a poisoned lock is still
    /// used.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn run_file(&self) -> &Path {
        &self.run_path
    }

    pub fn set_state(&self, state: Value) {
        self.lock().state = state;
    }

    pub fn problems(&self) -> Vec<Arc<Problem>> {
        self.lock().problems.clone()
    }

    pub fn watch(&self) -> UnboundedReceiver<()> {
        let (sender, receiver) = unbounded();
        self.lock().watchers.push(sender);
        receiver
    }

    pub fn start(&self, environment: Value) {
        let mut line = self.line("INFO", "diagnostics", "the run started");
        line["environment"] = environment;
        self.lock().write_run(&line);
    }

    pub fn finish(&self) {
        let mut inner = self.lock();
        // Repetitions that nothing followed would be missing in the journal otherwise.
        let pending: Vec<_> = inner
            .repeats
            .drain()
            .filter(|(_, repeat)| repeat.count > 0)
            .collect();
        for (_, repeat) in pending {
            let problem = inner.problems[repeat.index].clone();
            let mut line =
                self.line(problem.level(), "diagnostics", problem.message());
            line["kind"] = json!("repeated");
            line["first"] = json!(problem.time());
            line["repeated"] = json!(repeat.count);
            write_line(&mut inner.problems_file, &line);
        }
        let line = self.line("INFO", "diagnostics", "the run ended");
        inner.write_run(&line);
    }

    fn line(&self, level: &str, target: &str, message: &str) -> Value {
        json!({
            "time": ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string(),
            "level": level,
            "target": target,
            "message": message,
            "thread": thread::current().name().unwrap_or("unnamed"),
            "run": self.run,
        })
    }

    pub fn panic(
        &self,
        message: &str,
        location: Option<&str>,
        backtrace: &Backtrace,
    ) {
        let mut line = self.line("PANIC", "panic", message);
        line["at"] = json!(location);
        line["error"] = json!([message]);
        line["backtrace"] = json!(backtrace.to_string());

        // The thread may have panicked inside of a write and hold the lock, waiting would hang the
        // application.
        for _ in 0..50 {
            match self.inner.try_lock() {
                Ok(mut inner) => return inner.record(&line, true),
                Err(TryLockError::Poisoned(poisoned)) => {
                    return poisoned.into_inner().record(&line, true);
                }
                Err(TryLockError::WouldBlock) => {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
        eprintln!("the panic cannot be written to the journal: {line}");
    }

    fn event(&self, metadata: &Metadata<'_>, mut fields: Fields, spans: Vec<Value>) {
        let message = match fields.0.remove("message") {
            Some(Value::String(message)) => message,
            _ => String::new(),
        };
        let level = metadata.level().to_string();
        let mut line = self.line(&level, metadata.target(), &message);
        if let (Some(file), Some(number)) = (metadata.file(), metadata.line()) {
            line["at"] = json!(format!("{file}:{number}"));
        }
        if let Some(error) = fields.0.remove("error") {
            line["error"] = match error {
                Value::String(error) => json!([error]),
                chain => chain,
            };
        }
        line["fields"] = Value::Object(fields.0);
        line["spans"] = Value::Array(spans);

        // Levels are compared by how talkative they are, ERROR is the smallest.
        let is_expected = *metadata.level() == Level::WARN
            && EXPECTED_WARNINGS.contains(&metadata.target());
        let is_problem = *metadata.level() <= Level::WARN && !is_expected;
        self.lock().record(&line, is_problem);
    }
}

impl Inner {
    fn record(&mut self, line: &Value, is_problem: bool) {
        self.write_run(line);
        if is_problem {
            self.write_problem(line.clone());
        }

        let short = json!({
            "time": line["time"], "level": line["level"], "target": line["target"],
            "message": line["message"], "fields": line["fields"], "error": line["error"],
        });
        if line["target"] == ACTION {
            push(&mut self.actions, short.clone(), KEPT_ACTIONS);
        }
        push(&mut self.lines, short, KEPT_LINES);
    }

    fn write_run(&mut self, line: &Value) {
        write_line(&mut self.run_file, line);
    }

    fn write_problem(&mut self, mut record: Value) {
        let key = format!(
            "{}|{}|{}|{}|{}",
            record["level"],
            record["at"],
            record["message"],
            record["error"],
            record["fields"]
        );
        let mut repeated = 0;
        if let Some(repeat) = self.repeats.get_mut(&key) {
            if repeat.since.elapsed() < REPEAT_WINDOW {
                repeat.count += 1;
                let problem = &mut self.problems[repeat.index];
                *problem = Arc::new(Problem {
                    record: problem.record.clone(),
                    repeated: problem.repeated + 1,
                });
                self.notify();
                return;
            }
            repeated = repeat.count;
        }

        record["repeated"] = json!(repeated);
        record["actions"] = json!(self.actions);
        record["log"] = json!(self.lines);
        record["state"] = self.state.clone();
        write_line(&mut self.problems_file, &record);

        self.repeats.insert(
            key,
            Repeat {
                since: Instant::now(),
                count: 0,
                index: self.problems.len(),
            },
        );
        self.problems.push(Arc::new(Problem {
            record,
            repeated: 0,
        }));
        self.notify();
    }

    /// Who no longer listens leaves the list.
    fn notify(&mut self) {
        self.watchers
            .retain(|watcher| watcher.unbounded_send(()).is_ok());
    }
}

fn push(kept: &mut VecDeque<Value>, line: Value, limit: usize) {
    if kept.len() == limit {
        kept.pop_front();
    }
    kept.push_back(line);
}

/// A failed write cannot be written to the log, only the terminal is left.
fn write_line(file: &mut File, line: &Value) {
    if let Err(error) = writeln!(file, "{line}") {
        eprintln!("cannot write to the log: {error}; {line}");
    }
}

/// When a span began, for how long it took.
struct Started(Instant);

/// Captures the events and spans of the library `tracing`.
pub struct JournalLayer(pub Arc<Journal>);

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for JournalLayer {
    fn on_new_span(
        &self,
        attributes: &Attributes<'_>,
        id: &Id,
        context: Context<'_, S>,
    ) {
        if let Some(span) = context.span(id) {
            let mut fields = Fields::default();
            attributes.record(&mut fields);
            let mut extensions = span.extensions_mut();
            extensions.insert(fields);
            extensions.insert(Started(Instant::now()));
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, context: Context<'_, S>) {
        if let Some(span) = context.span(id)
            && let Some(fields) = span.extensions_mut().get_mut::<Fields>()
        {
            values.record(fields);
        }
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);

        let spans = context
            .event_scope(event)
            .into_iter()
            .flat_map(tracing_subscriber::registry::Scope::from_root)
            .map(|span| {
                let extensions = span.extensions();
                json!({
                    "name": span.name(),
                    "fields": extensions.get::<Fields>().map(|fields| &fields.0),
                    "elapsed_ms": extensions
                        .get::<Started>()
                        .map(|started| started.0.elapsed().as_secs_f64() * 1000.0),
                })
            })
            .collect();

        // Messages from `log` have their real place in the code hidden in the fields.
        let normalized = event.normalized_metadata();
        let metadata = normalized.as_ref().unwrap_or_else(|| event.metadata());
        self.0.event(metadata, fields, spans);
    }
}

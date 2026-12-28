use language::directory::Directory;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{filter::Targets, reload::Handle};

use super::errors;
use crate::tracing::*;

#[inline(always)]
pub(crate) fn logging() -> (Handle<Targets>, Option<WorkerGuard>) {
    use tracing_subscriber::{filter, fmt, prelude::*, reload};

    let (log_file, guard) = match Directory::logs_directory()
        .and_then(|dir| {
            tracing_appender::rolling::Builder::new()
                .max_log_files(10)
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("aigent")
                .filename_suffix("log")
                .build(dir)
                // Nothing is logged to yet but this.
                .inspect_err(|err| eprintln!("there is no log file: {err}"))
                .ok()
        })
        .map(tracing_appender::non_blocking)
    {
        Some((log_file, guard)) => (Some(log_file), Some(guard)),
        None => (None, None),
    };

    let (log_file_filter, reload_handle) =
        reload::Subscriber::new(log_file_targets());

    let console_filter_targets = std::env::var("LAPCE_LOG")
        // Nothing goes to the console when it is not set.
        .unwrap_or_default()
        .parse::<filter::Targets>()
        .unwrap_or_else(|err| {
            eprintln!("LAPCE_LOG is not understood and not used: {err}");
            Default::default()
        });

    let registry = tracing_subscriber::registry().with(
        errors::Journal::start().with_filter(errors::targets(DEBUG_LOGGED_CRATES)),
    );
    if let Some(log_file) = log_file {
        let file_layer = tracing_subscriber::fmt::subscriber()
            .with_ansi(false)
            .with_writer(log_file)
            .with_filter(log_file_filter);
        registry
            .with(file_layer)
            .with(error_recorder())
            .with(
                fmt::Subscriber::default()
                    .with_line_number(true)
                    .with_target(true)
                    .with_thread_names(true)
                    .with_filter(console_filter_targets),
            )
            .init();
    } else {
        registry
            .with(error_recorder())
            .with(fmt::Subscriber::default().with_filter(console_filter_targets))
            .init();
    };

    (reload_handle, guard)
}

/// The lines logged at ERROR since the process started or since they were last taken, each as
/// its target and what it says.
static LOGGED_ERRORS: std::sync::Mutex<Vec<String>> =
    std::sync::Mutex::new(Vec::new());

/// Keeps what is logged at ERROR, for tests to check that a run logged none they do not
/// expect. It is there only with `test-support`.
struct ErrorRecorder;

fn error_recorder() -> Option<ErrorRecorder> {
    cfg!(feature = "test-support").then_some(ErrorRecorder)
}

impl<C: tracing::Collect> tracing_subscriber::subscribe::Subscribe<C>
    for ErrorRecorder
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::subscribe::Context<'_, C>,
    ) {
        if *event.metadata().level() != tracing::Level::ERROR {
            return;
        }
        let metadata = event.metadata();
        let mut line = format!(
            "{} ({}:{})",
            metadata.target(),
            metadata.file().unwrap_or("?"),
            metadata.line().unwrap_or(0)
        );
        event.record(&mut FieldText(&mut line));
        LOGGED_ERRORS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(line);
    }
}

/// Writes an event's fields after its target: the message as it is, the others by name.
struct FieldText<'a>(&'a mut String);

impl tracing::field::Visit for FieldText<'_> {
    fn record_debug(
        &mut self,
        field: &tracing::field::Field,
        value: &dyn std::fmt::Debug,
    ) {
        use std::fmt::Write;
        // Writing to a String does not fail.
        let _ = if field.name() == "message" {
            write!(self.0, ": {value:?}")
        } else {
            write!(self.0, " {}={value:?}", field.name())
        };
    }
}

/// Takes the lines logged at ERROR so far, leaving none.
#[cfg(feature = "test-support")]
pub(crate) fn take_logged_errors() -> Vec<String> {
    std::mem::take(
        &mut *LOGGED_ERRORS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

/// The workspace crates whose events go into the log file from DEBUG up, by library name: an
/// event's target is the path of the module it is logged in, which starts with it.
const DEBUG_LOGGED_CRATES: [&str; 36] = [
    "agent",
    "agent_ui",
    "acp",
    "bridge",
    "jsonrpc",
    "markdown_view",
    "markdown",
    "math",
    "mermaid",
    "lapce",
    "proxy",
    "language",
    "buffer",
    "encoding",
    "http_client",
    "meta",
    "paths",
    "plugin_host",
    "pty",
    "release_channel",
    "app_types",
    "command",
    "common",
    "completion",
    "db",
    "debugger",
    "editor",
    "find",
    "keypress",
    "settings",
    "terminal",
    "terminal_view",
    "text_util",
    "ui",
    "workflow_ui",
    "workbench",
];

/// The workspace crates whose events go into the log file from the default level (INFO) up,
/// each with the reason it is not in [`DEBUG_LOGGED_CRATES`]. A workspace crate is in one of
/// the two lists; a test checks it.
#[cfg(test)]
const NOT_DEBUG_LOGGED_CRATES: [(&str, &str); 2] = [
    (
        "rpc",
        "its events were at INFO before the crates were renamed: it was not among the DEBUG targets",
    ),
    ("tip", "it logs nothing"),
];

/// What goes into the log file.
fn log_file_targets() -> Targets {
    Targets::new()
        .with_targets(DEBUG_LOGGED_CRATES.map(|name| (name, LevelFilter::DEBUG)))
        // One line for each call of a plugin, at INFO.
        .with_target("wasmtime", LevelFilter::WARN)
        .with_target("wiggle", LevelFilter::WARN)
        // For the journal of errors alone: what is shown is logged where it comes from.
        .with_target(errors::SHOWN, LevelFilter::OFF)
        // Where the ones without a value are.
        .with_target("tracing::span", LevelFilter::WARN)
        .with_default(LevelFilter::from_level(TraceLevel::INFO))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn error_notification(title: &str, msg: &str) {
    use std::process::Stdio;

    // A notification's body is markup.
    let msg = msg
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    // Without it the person is not told; the crash file says what this would.
    let _ = std::process::Command::new("notify-send")
        .args([
            "-a",
            "dev.aigent.aigent",
            "-i",
            "dev.aigent.aigent",
            "-c",
            "error",
            "-u",
            "critical",
            "--",
            title,
            &msg,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::{DEBUG_LOGGED_CRATES, NOT_DEBUG_LOGGED_CRATES, log_file_targets};
    use crate::tracing::TraceLevel;

    /// The library names of the workspace's crates, read from `crates/*/Cargo.toml`.
    fn workspace_crates() -> Vec<String> {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let manifest = |path: String| -> toml::Table {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("{path}: {err}"));
            text.parse().unwrap_or_else(|err| panic!("{path}: {err}"))
        };
        // The crates are looked for in `crates/`, so the workspace must have them nowhere else.
        let workspace = manifest(format!("{root}/Cargo.toml"));
        let members = workspace["workspace"]["members"].as_array().unwrap();
        assert_eq!(members.len(), 1, "{members:?}");
        assert_eq!(members[0].as_str(), Some("crates/*"));

        let mut names = Vec::new();
        for entry in std::fs::read_dir(format!("{root}/crates")).unwrap() {
            let path = entry.unwrap().path().join("Cargo.toml");
            if !path.is_file() {
                continue;
            }
            let manifest = manifest(path.display().to_string());
            let name = manifest
                .get("lib")
                .and_then(|lib| lib.get("name"))
                .unwrap_or(&manifest["package"]["name"])
                .as_str()
                .unwrap();
            names.push(name.replace('-', "_"));
        }
        names.sort();
        names
    }

    /// A crate added to the workspace is logged at DEBUG or is listed with the reason it is
    /// not: without either its DEBUG lines would be missing from the log file unnoticed.
    #[test]
    fn each_workspace_crate_is_logged_at_debug_or_says_why_not() {
        let crates = workspace_crates();
        assert!(crates.len() >= 4, "{crates:?}");
        let targets = log_file_targets();
        for name in &crates {
            let debug = DEBUG_LOGGED_CRATES.contains(&name.as_str());
            let not_debug = NOT_DEBUG_LOGGED_CRATES
                .iter()
                .any(|(listed, reason)| listed == name && !reason.is_empty());
            assert!(
                debug != not_debug,
                "the workspace crate `{name}` must be in exactly one of \
                 DEBUG_LOGGED_CRATES and NOT_DEBUG_LOGGED_CRATES (with a reason) in \
                 app/logging.rs"
            );
            let target = format!("{name}::module");
            assert_eq!(
                targets.would_enable(&target, &TraceLevel::DEBUG),
                debug,
                "{target}"
            );
            assert!(targets.would_enable(&target, &TraceLevel::INFO), "{target}");
        }
        // Neither list names a crate that is gone.
        for listed in DEBUG_LOGGED_CRATES
            .iter()
            .chain(NOT_DEBUG_LOGGED_CRATES.iter().map(|(name, _)| name))
        {
            assert!(
                crates.iter().any(|name| name == listed),
                "`{listed}` is not a workspace crate"
            );
        }
    }

    #[test]
    fn the_log_file_has_no_line_for_each_call_of_a_plugin() {
        let targets = log_file_targets();
        for target in [
            "tracing::span",
            "wasmtime_wasi::p1",
            "wasmtime_wasi::p0",
            "wiggle",
            "wasmtime",
        ] {
            assert!(!targets.would_enable(target, &TraceLevel::INFO), "{target}");
            assert!(targets.would_enable(target, &TraceLevel::WARN), "{target}");
        }
        assert!(targets.would_enable("proxy::plugin::wasi", &TraceLevel::DEBUG));
        assert!(targets.would_enable("floem", &TraceLevel::INFO));
    }
}

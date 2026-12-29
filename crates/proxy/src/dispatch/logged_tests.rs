//! What the dispatcher's helpers log for the errors they do not pass on, and at which level.

use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use tracing::{
    Event, Level,
    field::{Field, Visit},
};
use tracing_subscriber::{
    Layer,
    layer::{Context, SubscriberExt},
};

use super::{WorkspaceRepository, git_diff_new, git_or_log, read_if_there};
use crate::search::walked;

/// Keeps the level and the message of each event.
#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<(Level, String)>>>);

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl<S: tracing::Subscriber> Layer<S> for Heard {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        let level = *event.metadata().level();
        self.0.lock().unwrap().push((level, message.0));
    }
}

/// What `act` gives, and what it logs on this thread.
fn logged<T>(act: impl FnOnce() -> T) -> (T, Vec<(Level, String)>) {
    let heard = Heard::default();
    let subscriber = tracing_subscriber::registry().with(heard.clone());
    let given = tracing::subscriber::with_default(subscriber, act);
    let logged = heard.0.lock().unwrap().clone();
    (given, logged)
}

/// The levels of the lines that have `part` in them.
fn levels(logged: &[(Level, String)], part: &str) -> Vec<Level> {
    let with_part = logged.iter().filter(|(_, line)| line.contains(part));
    with_part.map(|(level, _)| *level).collect()
}

#[test]
fn a_folder_that_is_not_under_git_is_no_warning() {
    let folder = tempfile::tempdir().unwrap();
    let (found, logged) = logged(|| {
        git_or_log(
            "open the repository",
            folder.path(),
            WorkspaceRepository::of(folder.path()),
        )
        .is_some()
    });
    assert!(!found);
    assert_eq!(
        levels(&logged, "could not open the repository"),
        [Level::DEBUG],
        "{logged:?}"
    );

    let (diff, logged) = logged_diff(folder.path());
    assert!(diff, "no state of git for a folder that is not under it");
    let loud = logged.iter().filter(|(level, _)| *level <= Level::WARN);
    assert_eq!(loud.count(), 0, "{logged:?}");
}

fn logged_diff(folder: &std::path::Path) -> (bool, Vec<(Level, String)>) {
    logged(|| git_diff_new(folder).is_none())
}

#[test]
fn a_failure_of_git_is_a_warning_with_its_cause() {
    let folder = tempfile::tempdir().unwrap();
    let (given, logged) = logged(|| {
        git_or_log::<(), _>(
            "list the branches",
            folder.path(),
            Err(anyhow!("the disk is broken")),
        )
    });
    assert_eq!(given, None);
    let [(level, line)] = logged.as_slice() else {
        panic!("one line: {logged:?}");
    };
    assert_eq!(*level, Level::WARN);
    assert!(line.contains("could not list the branches"), "{line}");
    assert!(line.contains("the disk is broken"), "{line}");
    assert!(line.contains(&format!("{:?}", folder.path())), "{line}");
}

#[test]
fn a_path_that_is_gone_is_left_out_of_a_walk_without_a_warning() {
    let folder = tempfile::tempdir().unwrap();
    let gone = folder.path().join("gone.txt");
    let (entries, logged) =
        logged(|| ignore::Walk::new(&gone).filter_map(walked).count());
    assert_eq!(entries, 0);
    assert_eq!(
        levels(&logged, "left out of the walk"),
        [Level::DEBUG],
        "{logged:?}"
    );
}

/// A report of a change can come from a file that is deleted before it is read.
#[test]
fn a_file_that_goes_before_it_is_read_is_no_failure() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a.txt");
    std::fs::write(&file, "alpha").unwrap();
    assert_eq!(read_if_there(&file).unwrap().unwrap().bytes, b"alpha");
    std::fs::remove_file(&file).unwrap();
    assert!(read_if_there(&file).unwrap().is_none(), "gone");
    std::fs::create_dir(&file).unwrap();
    assert!(read_if_there(&file).unwrap().is_none(), "a folder now");
}

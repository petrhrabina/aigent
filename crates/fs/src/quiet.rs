use std::{
    collections::HashMap,
    hash::Hash,
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};

/// A program can empty a file and then write it, or write it in parts. Its reports come closer
/// together than this.
const QUIET: Duration = Duration::from_millis(50);

/// What is reported all the time, such as a log or the files of a build, is passed on this long after
/// its first report.
const LATEST: Duration = Duration::from_millis(500);

/// Joins the reports of one thing, such as a path: passes it on once they have ended, after 50 ms of
/// quiet and half a second after the first one at the latest. What is reported while something is passed
/// on waits for the end of that, so it is joined too. Its thread ends when this is dropped, and what
/// waits then is passed on no more.
#[derive(Debug)]
#[must_use = "its drop ends the thread"]
pub struct Quiet<T>(Sender<(T, Duration)>);

impl<T: Clone + Eq + Hash + Send + 'static> Quiet<T> {
    /// Starts the thread that calls `pass_on`.
    pub fn new(pass_on: impl Fn(T) + Send + 'static) -> Self {
        let (sender, receiver) = unbounded();
        thread::spawn(move || {
            let mut reports = Reports::default();
            loop {
                let report = match reports.next_due() {
                    Some(due) => receiver.recv_deadline(due),
                    None => receiver.recv().map_err(RecvTimeoutError::from),
                };
                match report {
                    Ok((what, quiet)) => reports.add(what, Instant::now(), quiet),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                reports
                    .take_due(Instant::now())
                    .into_iter()
                    .for_each(&pass_on);
            }
        });
        Self(sender)
    }

    /// Takes a report of a change of `what`.
    pub fn report(&self, what: T) {
        self.send(what, QUIET);
    }

    /// Takes a report of what often takes itself back soon. It is passed on half a second after the first
    /// report, however quiet it is.
    pub fn report_late(&self, what: T) {
        self.send(what, LATEST);
    }

    fn send(&self, what: T, quiet: Duration) {
        // The thread holds the other end until this is dropped, unless `pass_on` has panicked.
        if self.0.send((what, quiet)).is_err() {
            tracing::error!("a change is not passed on, its thread has ended");
        }
    }
}

/// When something was first reported, and until when it has to be quiet.
struct Wait {
    first: Instant,
    until: Instant,
}

impl Wait {
    fn due(&self) -> Instant {
        self.until.min(self.first + LATEST)
    }
}

struct Reports<T>(HashMap<T, Wait>);

/// Written by hand, as the derived one asks the same of `T`.
impl<T> Default for Reports<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T: Clone + Eq + Hash> Reports<T> {
    fn add(&mut self, what: T, now: Instant, quiet: Duration) {
        let until = now + quiet;
        let first = Wait { first: now, until };
        self.0.entry(what).or_insert(first).until = until;
    }

    fn next_due(&self) -> Option<Instant> {
        self.0.values().map(Wait::due).min()
    }

    fn take_due(&mut self, now: Instant) -> Vec<T> {
        let due = self.0.extract_if(|_, wait| wait.due() <= now);
        due.map(|(what, _)| what).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    use super::{LATEST, QUIET, Quiet, Reports};

    /// When each path is passed on, for reports of (path, milliseconds from the start), looked
    /// at every 10 ms.
    fn passed_on(reported: &[(&str, u64)], quiet: Duration) -> Vec<(String, u64)> {
        let start = Instant::now();
        let mut reports = Reports::default();
        let mut passed = Vec::new();
        for ms in (0..1500).step_by(10) {
            let now = start + Duration::from_millis(ms);
            for (path, _) in reported.iter().filter(|(_, at)| *at == ms) {
                reports.add((*path).to_string(), now, quiet);
            }
            for path in reports.take_due(now) {
                passed.push((path, ms));
            }
        }
        assert_eq!(reports.next_due(), None, "nothing waits at the end");
        passed
    }

    #[test]
    fn a_path_is_passed_on_once_its_reports_have_ended() {
        assert_eq!(
            passed_on(
                &[("a", 0), ("a", 40), ("b", 60), ("a", 80), ("a", 300)],
                QUIET
            ),
            [
                ("b".to_string(), 110),
                ("a".to_string(), 130),
                ("a".to_string(), 350)
            ]
        );
    }

    #[test]
    fn a_path_that_is_reported_all_the_time_is_passed_on_every_half_second() {
        let reported: Vec<_> = (0..120).map(|n| ("log", n * 10)).collect();
        assert_eq!(
            passed_on(&reported, QUIET),
            [
                ("log".to_string(), 500),
                ("log".to_string(), 1010),
                ("log".to_string(), 1240)
            ]
        );
    }

    #[test]
    fn what_is_reported_late_waits_from_its_first_report() {
        assert_eq!(
            passed_on(&[("copy", 0), ("copy", 300)], LATEST),
            [("copy".to_string(), 500)]
        );
    }

    #[test]
    fn what_comes_while_something_is_passed_on_is_joined() {
        let (sender, passed) = mpsc::channel();
        let (go, goes) = mpsc::channel::<()>();
        let quiet = Quiet::new(move |()| {
            sender.send(()).unwrap();
            goes.recv().unwrap();
        });
        let limit = Duration::from_secs(20);
        quiet.report(());
        passed.recv_timeout(limit).unwrap();
        for _ in 0..100 {
            quiet.report(());
            thread::sleep(Duration::from_millis(1));
        }
        go.send(()).unwrap();
        passed.recv_timeout(limit).unwrap();
        go.send(()).unwrap();
        assert!(passed.recv_timeout(LATEST).is_err(), "it was told once");
    }
}

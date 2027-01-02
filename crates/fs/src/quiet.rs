use std::{
    collections::HashMap,
    hash::Hash,
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{
    Receiver, Sender, TryRecvError, at, never, select, unbounded,
};

/// How long a thing has to be quiet. A program saves a file in more steps, such as a new file, its text
/// and its rename, and their reports come closely one after another: they are one change.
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
        let (sender, reports) = unbounded();
        thread::spawn(move || {
            let mut waiting = Reports::default();
            while waiting.take_in(&reports) {
                for what in waiting.take_due(Instant::now()) {
                    pass_on(what);
                }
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
    /// Sleeps until a report comes or something is due, and adds all the reports that are there: those
    /// that have come while something was passed on belong to what is due now. `false` when no more can
    /// come.
    fn take_in(&mut self, reports: &Receiver<(T, Duration)>) -> bool {
        let due = self.next_due().map_or_else(never, at);
        select! {
            recv(reports) -> report => match report {
                Ok((what, quiet)) => self.add(what, Instant::now(), quiet),
                Err(_) => return false,
            },
            recv(due) -> _ => {}
        }
        // No more than are there now, so that reports without an end do not hold up what is due. The one
        // above the count finds out that the sender is gone.
        for _ in 0..=reports.len() {
            match reports.try_recv() {
                Ok((what, quiet)) => self.add(what, Instant::now(), quiet),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        true
    }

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
    use std::sync::{Arc, mpsc};

    use parking_lot::Mutex;

    use super::*;

    /// Far more than a report takes.
    const LIMIT: Duration = Duration::from_secs(20);

    /// What is passed on of the reports, each with its time in milliseconds.
    fn passed_on(
        reports: &[(u64, &'static str, Duration)],
    ) -> Vec<(u64, &'static str)> {
        let start = Instant::now();
        let mut waiting = Reports::default();
        let mut passed = Vec::new();
        for time in 0..3000 {
            let now = start + Duration::from_millis(time);
            for (_, what, quiet) in reports.iter().filter(|it| it.0 == time) {
                waiting.add(*what, now, *quiet);
            }
            passed.extend(waiting.take_due(now).into_iter().map(|it| (time, it)));
        }
        assert_eq!(waiting.next_due(), None);
        passed
    }

    #[test]
    fn a_thing_is_passed_on_once_it_is_quiet() {
        let reports = [0, 30, 60].map(|time| (time, "a", QUIET));
        assert_eq!(passed_on(&reports), [(110, "a")]);
    }

    #[test]
    fn different_things_do_not_delay_one_another() {
        let reports = [(0, "a", QUIET), (30, "b", QUIET), (60, "b", QUIET)];
        assert_eq!(passed_on(&reports), [(50, "a"), (110, "b")]);
    }

    #[test]
    fn what_is_never_quiet_is_passed_on_again_and_again() {
        let times = (0..=1000).step_by(20);
        let reports: Vec<_> = times.map(|time| (time, "log", QUIET)).collect();
        // The second time it counts from the first report after the one before.
        assert_eq!(passed_on(&reports), [(500, "log"), (1020, "log")]);
    }

    #[test]
    fn a_late_report_waits_from_the_first_one() {
        let reports = [0, 100, 450].map(|time| (time, "copy", LATEST));
        assert_eq!(passed_on(&reports), [(500, "copy")]);
        assert_eq!(passed_on(&reports[..1]), [(500, "copy")]);
    }

    #[test]
    fn the_next_one_due_is_the_earliest() {
        let now = Instant::now();
        let mut waiting = Reports::default();
        assert_eq!(waiting.next_due(), None);
        waiting.add("late", now, LATEST);
        waiting.add("soon", now, QUIET);
        assert_eq!(waiting.next_due(), Some(now + QUIET));
        assert_eq!(waiting.take_due(now + QUIET), ["soon"]);
        assert_eq!(waiting.next_due(), Some(now + LATEST));
        assert_eq!(waiting.take_due(now + LATEST), ["late"]);
        assert_eq!(waiting.next_due(), None);
    }

    /// What is passed on, and the lock that holds it up while the test has it.
    fn held_up() -> (
        Quiet<&'static str>,
        mpsc::Receiver<&'static str>,
        Arc<Mutex<()>>,
    ) {
        let (sender, passed) = mpsc::channel();
        let gate = Arc::new(Mutex::new(()));
        let held = gate.clone();
        let quiet = Quiet::new(move |what| {
            sender.send(what).unwrap();
            drop(held.lock());
        });
        (quiet, passed, gate)
    }

    #[test]
    fn what_comes_while_something_is_passed_on_is_told_once() {
        let (quiet, passed, gate) = held_up();
        let closed = gate.lock();
        quiet.report_late("b");
        quiet.report("a");
        assert_eq!(passed.recv_timeout(LIMIT), Ok("a"));
        // "b" is due before the end of "a", and there are more reports of it.
        thread::sleep(LATEST);
        for _ in 0..10 {
            quiet.report("b");
        }
        drop(closed);
        assert_eq!(passed.recv_timeout(LIMIT), Ok("b"));
        let again = passed.recv_timeout(QUIET * 4);
        assert_eq!(again, Err(mpsc::RecvTimeoutError::Timeout));
    }

    #[test]
    fn nothing_is_passed_on_after_the_drop() {
        let (quiet, passed, gate) = held_up();
        let closed = gate.lock();
        quiet.report_late("b");
        quiet.report("a");
        assert_eq!(passed.recv_timeout(LIMIT), Ok("a"));
        drop(quiet);
        // Now "b" is due too.
        thread::sleep(LATEST);
        drop(closed);
        // The thread has ended, and what it calls has gone with it.
        let last = passed.recv_timeout(LIMIT);
        assert_eq!(last, Err(mpsc::RecvTimeoutError::Disconnected));
    }
}

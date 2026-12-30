//! A thread that looks after what is to end when nobody needs it. At rest it only waits.

#![deny(missing_docs)]

use std::io;
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, RecvTimeoutError};

/// Calls `tidy` each time it is woken, and at the time that `tidy` has asked for. Ends when nobody can
/// wake it any more.
///
/// # Errors
///
/// Fails when the thread cannot be started.
pub fn start(
    name: &str,
    woken: Receiver<()>,
    tidy: impl Fn() -> Option<Instant> + Send + 'static,
) -> io::Result<()> {
    let run = move || {
        let mut next = None;
        loop {
            let has_ended = match next {
                Some(time) => {
                    woken.recv_deadline(time) == Err(RecvTimeoutError::Disconnected)
                }
                None => woken.recv().is_err(),
            };
            if has_ended {
                return;
            }
            // What came at once needs only one look.
            while woken.try_recv().is_ok() {}
            next = tidy();
        }
    };
    thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crossbeam_channel::{TryRecvError, unbounded};

    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn it_looks_when_it_is_woken_and_at_the_time_it_was_told() {
        let (wake, woken) = unbounded();
        let (looked, looks) = unbounded();
        let mut later = Some(Duration::from_millis(1));
        let times = std::sync::Mutex::new(move || later.take());
        let tidy = move || {
            looked.send(()).unwrap();
            let after = (times.lock().unwrap())()?;
            Some(Instant::now() + after)
        };
        start("a test", woken, tidy).unwrap();
        assert_eq!(looks.try_recv(), Err(TryRecvError::Empty));

        wake.send(()).unwrap();
        looks.recv_timeout(LONG).unwrap();
        // By itself, at the time that the first look has given.
        looks.recv_timeout(LONG).unwrap();

        drop(wake);
        let ended = looks.recv_timeout(LONG).unwrap_err();
        assert_eq!(ended, RecvTimeoutError::Disconnected);
    }
}

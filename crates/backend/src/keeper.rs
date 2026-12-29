//! A thread that looks after what is to end when nobody needs it. At rest it only waits.

use std::io;
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, RecvTimeoutError};

/// Calls `tidy` each time it is woken, and at the time that `tidy` has asked for. Ends when nobody can
/// wake it any more.
pub(crate) fn start(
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

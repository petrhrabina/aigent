//! What the parts of the application write down in the same way: actions of the user, and calls that
//! wait for a disk, a program or the network.

use std::error::Error;
use std::fmt::Display;
use std::time::{Duration, Instant};

use crate::{ACTION, BACKEND};

/// A slower call is written down as a warning.
pub const SLOW: Duration = Duration::from_millis(500);

/// An error of a part of the application.
pub trait Failure: Error + 'static {
    /// Whether the rules do not allow what was asked for, such as a name that is taken. It is no fault
    /// then, only a warning.
    fn is_refusal(&self) -> bool {
        false
    }
}

/// Writes down an action of the user.
pub fn note(action: &str, detail: impl Display) {
    tracing::info!(target: ACTION, detail = %detail, "{action}");
}

/// A call to be written down.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    /// The part of the application that is called.
    pub part: &'a str,
    /// What it is to do, in the shape of a name.
    pub operation: &'static str,
    /// With what. No text of the user belongs here.
    pub params: &'a str,
    /// Leaves the success out, for repeated reads that would flood the log.
    pub is_quiet: bool,
    /// A longer one is written down as slow.
    pub limit: Duration,
}

impl<'a> Call<'a> {
    #[must_use]
    pub fn new(part: &'a str, operation: &'static str, params: &'a str) -> Self {
        Self {
            part,
            operation,
            params,
            is_quiet: false,
            limit: SLOW,
        }
    }

    /// Makes the call and writes down how long it took and how it ended.
    ///
    /// # Errors
    ///
    /// Whatever `call` has failed with.
    pub fn observe<T, E: Failure>(
        self,
        call: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let Self {
            part,
            operation,
            params,
            is_quiet,
            limit,
        } = self;
        let span = tracing::info_span!(
            target: BACKEND, "backend", backend = part, operation, params
        );
        span.in_scope(|| {
            let started = Instant::now();
            let result = call();
            let elapsed = started.elapsed();
            let elapsed_ms = elapsed.as_secs_f64() * 1000.0;

            match &result {
                Ok(_) if is_quiet => {}
                Ok(_) => {
                    tracing::debug!(target: BACKEND, elapsed_ms, "{operation} is done");
                }
                Err(error) => {
                    let cause = error as &(dyn Error + 'static);
                    if error.is_refusal() {
                        tracing::warn!(target: BACKEND, error = cause, "{operation} was refused");
                    } else {
                        tracing::error!(target: BACKEND, error = cause, "{operation} failed");
                    }
                }
            }
            if elapsed > limit {
                // The time is in the field of the span, here it would make another problem of each
                // repetition.
                tracing::warn!(target: BACKEND, "{operation} is slow");
            }
            result
        })
    }
}

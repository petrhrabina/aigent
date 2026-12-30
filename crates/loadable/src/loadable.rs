//! A value that comes a while after it was asked for, and a list of which some items can be missing.
//!
//! Neither says what can go wrong: `E` is the error of the part of the application that loads it.

#![deny(missing_docs)]

use std::error::Error;

use serde_json::{Value, json};

/// A value that is loaded in the background. TS: `{ status: "loading" } | { status: "ready", value: T
/// } | { status: "failed", error: E }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loadable<T, E> {
    /// It is not here yet, or nobody has asked for it.
    Loading,
    /// It is here.
    Ready(T),
    /// It will not come until it is asked for again.
    Failed(E),
}

/// Written by hand, as the derived one asks the same of `T` and `E`.
impl<T, E> Default for Loadable<T, E> {
    fn default() -> Self {
        Self::Loading
    }
}

impl<T, E> From<Result<T, E>> for Loadable<T, E> {
    fn from(result: Result<T, E>) -> Self {
        result.map_or_else(Self::Failed, Self::Ready)
    }
}

impl<T, E> Loadable<T, E> {
    /// The value, when it is here.
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    /// Why it has failed, when it has.
    pub fn error(&self) -> Option<&E> {
        match self {
            Self::Failed(error) => Some(error),
            _ => None,
        }
    }
}

impl<T: Clone, E: Clone> Loadable<Vec<T>, E> {
    /// Only the items that meet the condition.
    #[must_use]
    pub fn filtered(&self, is_kept: impl Fn(&T) -> bool) -> Self {
        match self {
            Self::Loading => Self::Loading,
            Self::Failed(error) => Self::Failed(error.clone()),
            Self::Ready(items) => {
                Self::Ready(items.iter().filter(|it| is_kept(it)).cloned().collect())
            }
        }
    }
}

impl<T, E> Loadable<Vec<T>, E> {
    /// The loaded items, or nothing. A failure has to be shown on its own.
    pub fn items(&self) -> &[T] {
        self.ready().map_or(&[], Vec::as_slice)
    }
}

impl<T, E: Error> Loadable<T, E> {
    /// How far it is, for the journal of problems. What the value holds is not in it.
    pub fn status(&self) -> Value {
        match self {
            Self::Loading => json!("loading"),
            Self::Ready(_) => json!("ready"),
            Self::Failed(error) => {
                json!({ "failed": error.to_string(), "causes": causes(error) })
            }
        }
    }
}

impl<T, E: Error> Loadable<Vec<T>, E> {
    /// As [`Self::status`], with the number of the items once they are here.
    pub fn summary(&self) -> Value {
        match self {
            Self::Ready(items) => json!(items.len()),
            _ => self.status(),
        }
    }
}

/// The causes of an error, from the nearest to the original.
pub fn causes(error: &dyn Error) -> Vec<String> {
    let mut causes = Vec::new();
    let mut source = error.source();
    while let Some(cause) = source {
        causes.push(cause.to_string());
        source = cause.source();
    }
    causes
}

/// A list and what failed while it was read. So one folder that cannot be read does not hide the
/// rest, and is not lost either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing<T, E> {
    /// What could be read.
    pub items: Vec<T>,
    /// One error for each that could not.
    pub problems: Vec<E>,
}

/// Written by hand, as the derived one asks the same of `T` and `E`.
impl<T, E> Default for Listing<T, E> {
    fn default() -> Self {
        Vec::new().into()
    }
}

impl<T, E> From<Vec<T>> for Listing<T, E> {
    fn from(items: Vec<T>) -> Self {
        Self {
            items,
            problems: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    type Numbers = Loadable<Vec<i32>, io::Error>;

    #[test]
    fn the_journal_gets_the_number_of_items_and_the_causes_of_a_failure() {
        assert_eq!(Numbers::default().summary(), json!("loading"));
        assert_eq!(Numbers::Ready(vec![1, 2]).summary(), json!(2));
        assert_eq!(Numbers::Ready(vec![1, 2]).status(), json!("ready"));

        let inner = io::Error::other(io::Error::other("the disk is full"));
        let failed = Numbers::Failed(io::Error::other(inner));
        // An error of the library tells the text of what it wraps, and its cause is that of it.
        let told = json!({ "failed": "the disk is full", "causes": [] });
        assert_eq!(failed.summary(), told);
    }

    #[test]
    fn what_is_not_loaded_has_no_items() {
        let numbers = Loadable::<_, &str>::Ready(vec![1, 2, 3]);
        assert_eq!(numbers.filtered(|it| it % 2 == 1).items(), [1, 3]);
        let failed = Loadable::<Vec<i32>, _>::Failed("no");
        assert_eq!(failed.filtered(|_| true).error(), Some(&"no"));
        assert_eq!(failed.items(), [] as [i32; 0]);
    }
}

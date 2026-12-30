//! Data that come from the backend a while after they were asked for.

use domain::BackendError;
use serde_json::{Value, json};

/// Data that are loaded in the background. TS: `{ status: "loading" } | { status: "ready", value: T
/// } | { status: "failed", error }`.
#[derive(Clone, Debug, Default)]
pub enum Loadable<T> {
    #[default]
    Loading,
    Ready(T),
    Failed(BackendError),
}

impl<T> Loadable<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&BackendError> {
        match self {
            Self::Failed(error) => Some(error),
            _ => None,
        }
    }
}

impl<T: Clone> Loadable<Vec<T>> {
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

impl<T> Loadable<Vec<T>> {
    /// The loaded items, or nothing. A failure has to be shown on its own.
    pub fn items(&self) -> &[T] {
        self.ready().map_or(&[], Vec::as_slice)
    }

    pub(crate) fn summary(&self) -> Value {
        match self {
            Self::Loading => json!("loading"),
            Self::Ready(items) => json!(items.len()),
            Self::Failed(error) => {
                json!({ "failed": error.message, "causes": error.causes() })
            }
        }
    }
}

impl<T> Loadable<T> {
    pub(crate) fn status(&self) -> Value {
        match self {
            Self::Loading => json!("loading"),
            Self::Ready(_) => json!("ready"),
            Self::Failed(error) => {
                json!({ "failed": error.message, "causes": error.causes() })
            }
        }
    }
}

//! What is wrong in the code by the language servers, and where.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::Utf16Position;

/// All that one server knows about a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiagnostics {
    /// The folder that the server works over.
    pub cwd: PathBuf,
    /// The path from `cwd`, or the whole one of a file outside of it.
    pub path: String,
    /// Tells the servers apart. A new list takes the place of the last one of the same server.
    pub server: u64,
    /// The number of the text that the places are in, if the server says it.
    pub revision: Option<u64>,
    /// The whole list, an empty one when the file is right.
    pub items: Arc<[CodeDiagnostic]>,
}

/// What is wrong at one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeDiagnostic {
    /// The place.
    pub range: Range<Utf16Position>,
    /// How bad it is.
    pub severity: Severity,
    /// The name of the rule, such as `E0308`.
    pub code: Option<String>,
    /// Who has found it, such as `rustc`.
    pub source: Option<String>,
    /// In words for the user.
    pub message: String,
    /// As the server has sent it. It gets it back when it is asked what to do with it.
    pub item: Value,
}

/// The worst is the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The code does not work.
    Error,
    /// It works, and is probably wrong.
    Warning,
    /// Only to be known.
    Info,
    /// What could be better.
    Hint,
}

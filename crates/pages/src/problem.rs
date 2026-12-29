//! What is wrong, for the place in the page where it is.

/// What is wrong at a place of a template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// From 1. That of a component is where the component begins.
    pub line: usize,
    pub message: String,
    /// The SQL that did not work.
    pub query: Option<String>,
}

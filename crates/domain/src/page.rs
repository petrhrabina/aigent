//! A page as data: what a template has made of the data of a workspace or a project.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub struct PageContent {
    pub title: String,
    /// Without a block there is nothing to show.
    pub blocks: Vec<PageBlock>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageBlock {
    /// Markdown, with the values already in it.
    Text(String),
    Section {
        title: String,
        blocks: Vec<PageBlock>,
    },
    /// Hidden behind its title until somebody opens it.
    Details {
        title: String,
        is_open: bool,
        blocks: Vec<PageBlock>,
    },
    Table(Rows),
    /// A row is an item, its columns follow each other.
    List {
        rows: Rows,
        is_ordered: bool,
    },
    Problem(PageProblem),
}

/// What is wrong at a place of a template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageProblem {
    /// From 1. That of a component is where the component begins.
    pub line: usize,
    pub message: String,
    /// The SQL that did not work.
    pub query: Option<String>,
}

/// The rows of a query.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// The query has more rows than were asked for, or than fit in the memory for them.
    pub has_more: bool,
}

impl Rows {
    /// Whether the column has only numbers, and at least one.
    #[must_use]
    pub fn is_number(&self, column: usize) -> bool {
        let mut cells = self
            .rows
            .iter()
            .filter_map(|row| row.get(column))
            .filter(|cell| **cell != Cell::Null)
            .peekable();
        cells.peek().is_some()
            && cells.all(|cell| matches!(cell, Cell::Integer(_) | Cell::Real(_)))
    }
}

/// A value as SQLite knows it. Written out, it is what a page shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
}

impl fmt::Display for Cell {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => Ok(()),
            Self::Integer(number) => write!(formatter, "{number}"),
            Self::Real(number) => write_real(*number, formatter),
            Self::Text(text) => formatter.write_str(text),
        }
    }
}

/// With 15 digits, as SQLite itself writes it: 0.1 + 0.2 is 0.3.
fn write_real(number: f64, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    let rounded: f64 = format!("{number:.14e}").parse().unwrap_or(number);
    let size = rounded.abs();
    if size == 0.0 {
        formatter.write_str("0")
    } else if !size.is_finite() || (1e-5..1e15).contains(&size) {
        write!(formatter, "{rounded}")
    } else {
        write!(formatter, "{rounded:e}")
    }
}

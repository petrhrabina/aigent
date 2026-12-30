//! What a query gives.

use std::fmt;

/// The rows of a query.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    /// Their names, also when there is no row.
    pub columns: Vec<String>,
    /// Each has a cell for each of the columns.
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
    /// Nothing is known, it is written as an empty text.
    Null,
    /// A whole number.
    Integer(i64),
    /// A number with a fraction.
    Real(f64),
    /// Any text.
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

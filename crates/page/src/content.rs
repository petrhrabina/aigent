//! A page as data: what a template has made of the data of a workspace or a project.

use record::Rows;

/// What the window draws, and what an agent gets as Markdown.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    /// The one from the template.
    pub title: String,
    /// Without a block there is nothing to show.
    pub blocks: Vec<Block>,
}

/// A piece of a page.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Markdown, with the values already in it.
    Text(String),
    /// Blocks under a heading.
    Section {
        /// The heading.
        title: String,
        /// What is under it.
        blocks: Vec<Block>,
    },
    /// Hidden behind its title until somebody opens it.
    Details {
        /// What is seen all the time.
        title: String,
        /// Whether it is open from the beginning.
        is_open: bool,
        /// What is hidden.
        blocks: Vec<Block>,
    },
    /// The rows of a query under the names of its columns.
    Table(Rows),
    /// A row is an item, its columns follow each other.
    List {
        /// The items.
        rows: Rows,
        /// Whether they have numbers.
        is_ordered: bool,
    },
    /// In place of what could not be made.
    Problem(Problem),
}

/// What is wrong at a place of a template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// From 1. That of a component is where the component begins.
    pub line: usize,
    /// What it is, for whoever writes the template.
    pub message: String,
    /// The SQL that did not work.
    pub query: Option<String>,
}

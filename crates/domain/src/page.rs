//! A page as data: what a template has made of the data of a workspace or a project.

use record::Rows;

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

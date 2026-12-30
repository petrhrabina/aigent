//! A page: what a template makes of the data of one owner.

use std::collections::BTreeSet;

use domain::{Cell, PageBlock, PageContent, PageProblem, Rows};
use record::Queries;

use crate::{
    escape::escape,
    template::{Node, Part, Query, Template},
};

/// How many rows a table has at most.
const TABLE_ROWS: usize = 5000;
/// And a list, whose rows are all drawn.
const LIST_ROWS: usize = 200;
/// In place of a value that is not there.
const NOTHING: &str = "–";
/// In place of a value whose query did not work, the problem follows the text.
const FAILED: &str = "⚠";

/// What answers the queries of a template, for one owner. The queries of `store` are one.
pub trait Answers {
    /// At most `limit` rows. The error is for whoever wrote the query.
    ///
    /// # Errors
    ///
    /// What is wrong with the query, in words for whoever wrote it.
    fn rows(&mut self, sql: &str, limit: usize) -> Result<Rows, String>;

    /// Whether the query gives something to show: a row, and when `is_value`, its first column has to
    /// be something.
    ///
    /// # Errors
    ///
    /// What is wrong with the query, in words for whoever wrote it.
    fn has_rows(&mut self, sql: &str, is_value: bool) -> Result<bool, String>;

    /// The views that were read so far.
    fn read_views(&self) -> BTreeSet<String>;
}

impl Answers for Queries {
    fn rows(&mut self, sql: &str, limit: usize) -> Result<Rows, String> {
        Queries::rows(self, sql, limit).map_err(|error| error.to_string())
    }

    fn has_rows(&mut self, sql: &str, is_value: bool) -> Result<bool, String> {
        Queries::has_rows(self, sql, is_value).map_err(|error| error.to_string())
    }

    fn read_views(&self) -> BTreeSet<String> {
        Queries::read_views(self)
    }
}

/// Which changes of the data can make another page.
#[derive(Clone, Debug, PartialEq)]
pub enum Reads {
    /// Those of these views.
    Views(BTreeSet<String>),
    /// All of them: a query that has failed may not have named what it reads.
    Anything,
}

impl Reads {
    fn new(answers: &dyn Answers, has_failed: bool) -> Self {
        if has_failed {
            Self::Anything
        } else {
            Self::Views(answers.read_views())
        }
    }

    pub(crate) fn has_any(&self, views: &BTreeSet<String>) -> bool {
        match self {
            Self::Views(read) => !read.is_disjoint(views),
            Self::Anything => true,
        }
    }
}

impl Template {
    /// Asks all queries of the template. A section whose queries give nothing is left out, so a page
    /// without a block has nothing to show.
    pub fn evaluate(&self, answers: &mut dyn Answers) -> (PageContent, Reads) {
        let mut evaluation = Evaluation {
            answers,
            asked: Asked::default(),
            has_failed: false,
        };
        let blocks = evaluation.blocks(&self.nodes);
        let content = PageContent {
            title: self.title.clone(),
            blocks,
        };
        (
            content,
            Reads::new(evaluation.answers, evaluation.has_failed),
        )
    }

    /// Whether the page has something to show, and so whether it is offered. It asks no more queries
    /// than it has to, and only for their first row.
    pub fn is_offered(&self, answers: &mut dyn Answers) -> (bool, Reads) {
        let mut queries = Vec::new();
        for node in &self.nodes {
            let mut found = Vec::new();
            let is_section = matches!(node, Node::Section { .. });
            // It is seen whatever the data are. All of them are looked at first, they cost nothing.
            if !is_section || !asked_by(node, &mut found) || found.is_empty() {
                return (true, Reads::Views(BTreeSet::new()));
            }
            queries.append(&mut found);
        }
        for (query, is_value) in queries {
            match answers.has_rows(&query.sql, is_value) {
                Ok(true) => return (true, Reads::new(answers, false)),
                Ok(false) => {}
                // An error is something to show too.
                Err(_) => return (true, Reads::Anything),
            }
        }
        (false, Reads::new(answers, false))
    }
}

/// Finds the queries in `node`. The answer is `false` when there is a problem, which is shown whatever
/// they give.
fn asked_by<'a>(node: &'a Node, found: &mut Vec<(&'a Query, bool)>) -> bool {
    match node {
        Node::Text(parts) => {
            found.extend(parts.iter().filter_map(|part| match part {
                Part::Value(query) => Some((query, true)),
                Part::Markdown(_) => None,
            }));
            true
        }
        Node::Table(query) | Node::List { query, .. } => {
            found.push((query, false));
            true
        }
        Node::Section { nodes, .. } | Node::Details { nodes, .. } => {
            nodes.iter().all(|it| asked_by(it, found))
        }
        Node::Problem(_) => false,
    }
}

/// What the queries of a section have given.
#[derive(Clone, Copy, Default)]
struct Asked {
    /// There was a query.
    any: bool,
    /// A row came, or a problem.
    is_shown: bool,
}

struct Evaluation<'a> {
    answers: &'a mut dyn Answers,
    asked: Asked,
    has_failed: bool,
}

impl Evaluation<'_> {
    fn blocks(&mut self, nodes: &[Node]) -> Vec<PageBlock> {
        let mut blocks = Vec::new();
        for node in nodes {
            match node {
                Node::Text(parts) => self.text(parts, &mut blocks),
                Node::Section { title, nodes, .. } => {
                    let outside = std::mem::take(&mut self.asked);
                    let inside = self.blocks(nodes);
                    let asked = self.asked;
                    self.asked = Asked {
                        any: outside.any || asked.any,
                        is_shown: outside.is_shown || asked.is_shown,
                    };
                    if asked.is_shown || !asked.any {
                        blocks.push(PageBlock::Section {
                            title: title.clone(),
                            blocks: inside,
                        });
                    }
                }
                Node::Details {
                    title,
                    is_open,
                    nodes,
                } => {
                    let inside = self.blocks(nodes);
                    blocks.push(PageBlock::Details {
                        title: title.clone(),
                        is_open: *is_open,
                        blocks: inside,
                    });
                }
                Node::Table(query) => {
                    let block = match self.rows(query, TABLE_ROWS) {
                        Ok(rows) => PageBlock::Table(rows),
                        Err(problem) => PageBlock::Problem(problem),
                    };
                    blocks.push(block);
                }
                Node::List { query, is_ordered } => {
                    let block = match self.rows(query, LIST_ROWS) {
                        Ok(rows) => PageBlock::List {
                            rows,
                            is_ordered: *is_ordered,
                        },
                        Err(problem) => PageBlock::Problem(problem),
                    };
                    blocks.push(block);
                }
                Node::Problem(problem) => {
                    self.asked.is_shown = true;
                    blocks.push(PageBlock::Problem(problem.clone()));
                }
            }
        }
        blocks
    }

    /// Texts that follow each other are one, unless there is a problem to show between them.
    fn text(&mut self, parts: &[Part], blocks: &mut Vec<PageBlock>) {
        let mut text = String::new();
        let mut problems = Vec::new();
        for part in parts {
            match part {
                Part::Markdown(markdown) => text += markdown,
                Part::Value(query) => match self.value(query) {
                    Ok(Some(value)) => text += &escape(&value),
                    Ok(None) => text += NOTHING,
                    Err(problem) => {
                        text += FAILED;
                        problems.push(PageBlock::Problem(problem));
                    }
                },
            }
        }
        match blocks.last_mut() {
            Some(PageBlock::Text(before)) => {
                *before += "\n\n";
                *before += &text;
            }
            _ => blocks.push(PageBlock::Text(text)),
        }
        blocks.append(&mut problems);
    }

    /// The first column of the first row.
    fn value(&mut self, query: &Query) -> Result<Option<String>, PageProblem> {
        let read = self.answers.rows(&query.sql, 1);
        let read = self.checked(query, read)?;
        let cell = read.rows.first().and_then(|row| row.first());
        let value = cell.filter(|cell| **cell != Cell::Null);
        self.asked.is_shown |= value.is_some();
        Ok(value.map(Cell::to_string))
    }

    fn rows(&mut self, query: &Query, limit: usize) -> Result<Rows, PageProblem> {
        let read = self.answers.rows(&query.sql, limit);
        let read = self.checked(query, read)?;
        self.asked.is_shown |= !read.rows.is_empty();
        Ok(read)
    }

    fn checked(
        &mut self,
        query: &Query,
        read: Result<Rows, String>,
    ) -> Result<Rows, PageProblem> {
        self.asked.any = true;
        read.map_err(|message| {
            self.asked.is_shown = true;
            self.has_failed = true;
            PageProblem {
                line: query.line,
                message,
                query: Some(query.sql.clone()),
            }
        })
    }
}

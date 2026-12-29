//! A page: what a template makes of the data of one owner.

use std::collections::BTreeSet;

use store::{Cell, Queries, QueryError, Rows};

use crate::{
    escape::escape,
    problem::Problem,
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

/// A page as data, without any markup of the template.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub title: String,
    pub blocks: Vec<Block>,
    /// The views it was read from. When none of them has changed, the page is the same. With a problem
    /// on it, it is worth another look after any change.
    pub views: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Markdown, with the values already in it.
    Text(String),
    Section {
        title: String,
        blocks: Vec<Block>,
    },
    /// Hidden behind its title until somebody opens it.
    Details {
        title: String,
        is_open: bool,
        blocks: Vec<Block>,
    },
    Table(Rows),
    /// A row is an item, its columns follow each other.
    List {
        rows: Rows,
        is_ordered: bool,
    },
    Problem(Problem),
}

impl Template {
    /// Asks all queries of the template. A section whose queries give nothing is left out, so a page
    /// without a block has nothing to show.
    pub fn evaluate(&self, queries: &mut Queries) -> Page {
        let mut evaluation = Evaluation {
            queries,
            asked: Asked::default(),
        };
        let blocks = evaluation.blocks(&self.nodes);
        Page {
            title: self.title.clone(),
            blocks,
            views: queries.read_views(),
        }
    }

    /// Whether the page has something to show, and so whether it is offered. It asks no more queries
    /// than it has to, and only for their first row.
    pub fn is_offered(&self, queries: &mut Queries) -> bool {
        let is_section = |node: &&Node| matches!(node, Node::Section { .. });
        // Sections without queries are first, they cost nothing.
        self.nodes.iter().any(|it| !is_section(&it))
            || self.nodes.iter().any(|it| {
                let mut found = Vec::new();
                !asked_by(it, &mut found) || found.is_empty()
            })
            || self.nodes.iter().any(|it| {
                let mut found = Vec::new();
                asked_by(it, &mut found);
                found.into_iter().any(|(query, is_value)| {
                    // An error is something to show too.
                    queries.has_rows(&query.sql, is_value).unwrap_or(true)
                })
            })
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
    queries: &'a mut Queries,
    asked: Asked,
}

impl Evaluation<'_> {
    fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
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
                        blocks.push(Block::Section {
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
                    blocks.push(Block::Details {
                        title: title.clone(),
                        is_open: *is_open,
                        blocks: inside,
                    });
                }
                Node::Table(query) => {
                    let block = match self.rows(query, TABLE_ROWS) {
                        Ok(rows) => Block::Table(rows),
                        Err(problem) => Block::Problem(problem),
                    };
                    blocks.push(block);
                }
                Node::List { query, is_ordered } => {
                    let block = match self.rows(query, LIST_ROWS) {
                        Ok(rows) => Block::List {
                            rows,
                            is_ordered: *is_ordered,
                        },
                        Err(problem) => Block::Problem(problem),
                    };
                    blocks.push(block);
                }
                Node::Problem(problem) => {
                    self.asked.is_shown = true;
                    blocks.push(Block::Problem(problem.clone()));
                }
            }
        }
        blocks
    }

    /// Texts that follow each other are one, unless there is a problem to show between them.
    fn text(&mut self, parts: &[Part], blocks: &mut Vec<Block>) {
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
                        problems.push(Block::Problem(problem));
                    }
                },
            }
        }
        match blocks.last_mut() {
            Some(Block::Text(before)) => {
                *before += "\n\n";
                *before += &text;
            }
            _ => blocks.push(Block::Text(text)),
        }
        blocks.append(&mut problems);
    }

    /// The first column of the first row.
    fn value(&mut self, query: &Query) -> Result<Option<String>, Problem> {
        let read = self.queries.rows(&query.sql, 1);
        let read = self.checked(query, read)?;
        let cell = read.rows.first().and_then(|row| row.first());
        let value = cell.filter(|cell| **cell != Cell::Null);
        self.asked.is_shown |= value.is_some();
        Ok(value.map(Cell::to_string))
    }

    fn rows(&mut self, query: &Query, limit: usize) -> Result<Rows, Problem> {
        let read = self.queries.rows(&query.sql, limit);
        let read = self.checked(query, read)?;
        self.asked.is_shown |= !read.rows.is_empty();
        Ok(read)
    }

    fn checked(
        &mut self,
        query: &Query,
        read: Result<Rows, QueryError>,
    ) -> Result<Rows, Problem> {
        self.asked.any = true;
        read.map_err(|error| {
            self.asked.is_shown = true;
            Problem {
                line: query.line,
                message: error.to_string(),
                query: Some(query.sql.clone()),
            }
        })
    }
}

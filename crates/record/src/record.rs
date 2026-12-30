//! The records: what programs and agents have found out, and what pages show. Each is of a kind, and
//! a kind is a JSON Schema in a file of the user. Its records are read by SQL from a view with a
//! column for each property of the schema.
//!
//! [`Records`] writes them and follows the files with the schemas. [`Queries`] reads them for one
//! page and says what is allowed to its SQL. All calls wait for their result, so they do not belong
//! on the thread of the window.

#![deny(missing_docs)]

mod error;
mod local;
mod queries;
mod rows;
mod schema;
mod schemas;

use project::ProjectId;
use serde_json::Value;
use workspace::WorkspaceId;

pub use error::{Error, QueryError};
pub use local::Records;
pub use queries::Queries;
pub use rows::{Cell, Rows};
pub use schema::Kind;
pub use schemas::Loaded;

/// Whose the records are, and for whom a page is drawn.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Owner {
    /// Its workspace.
    pub workspace: WorkspaceId,
    /// `None` is the workspace itself, not all its projects.
    pub project: Option<ProjectId>,
}

/// One thing that was found out.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The name of its schema.
    pub kind: String,
    /// Whose it is.
    pub owner: Owner,
    /// A record of the same kind, owner and key is replaced. Without a key it is always a new one.
    pub key: Option<String>,
    /// They have to fit the schema of the kind.
    pub data: Value,
    /// The id of the run of a workflow that writes it.
    pub run: Option<String>,
}

/// Which records of a kind and an owner.
#[derive(Clone, Copy, Debug)]
pub enum Which<'a> {
    /// Each of them.
    All,
    /// The one with this key.
    Key(&'a str),
}

/// A JSON Schema of the user under the name of its kind.
#[derive(Clone, Debug, PartialEq)]
pub struct SchemaInfo {
    /// That of the kind and of the file, without `.json`.
    pub name: String,
    /// The schema itself.
    pub schema: Value,
}

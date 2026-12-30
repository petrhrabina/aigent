use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use workspace::WorkspaceId;

/// Why the records or their schemas are not as it was asked for.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The kind has no schema that can be used.
    #[error("The schema {0}.json does not exist")]
    NoSchema(String),
    /// A record does not fit its schema, so none of them was written.
    #[error("Nothing was written, {place} does not fit its schema: {problem}")]
    Unfit {
        /// Which record it is, such as `record 2 (key) of price`.
        place: String,
        /// What is wrong and where.
        problem: String,
    },
    /// The record would replace an earlier one of the same write and nobody would know.
    #[error("Nothing was written, {0} has the key of an earlier one")]
    SameKey(String),
    /// Whose the record should be is gone.
    #[error("The workspace {0} does not exist")]
    NoWorkspace(WorkspaceId),
    /// What is in the file of a schema is none for a kind of records.
    #[error("The schema {name}.json cannot be used: {reason}")]
    Unusable {
        /// That of the kind.
        name: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The view of a schema could not be read by a query.
    #[error("The schema {name}.json cannot be used, a query could not read {name}")]
    NoView {
        /// That of the kind.
        name: String,
        /// What SQLite says.
        source: db::Error,
    },
    /// The file of a schema cannot be read.
    #[error("The schema {name}.json could not be read")]
    NotRead {
        /// That of the kind.
        name: String,
        /// Why.
        source: Arc<io::Error>,
    },
    /// The folder with the schemas cannot be read.
    #[error("The schemas in {} could not be loaded", .folder.display())]
    NoFolder {
        /// Which one.
        folder: PathBuf,
        /// Why.
        source: Arc<io::Error>,
    },
    /// The schema has changed and older records do not fit it. They are read as they are.
    #[error(
        "{unfit} of {all} records of {kind} do not fit its new schema. They stay as they are. \
         The first: {first}"
    )]
    Outdated {
        /// How many do not fit.
        unfit: u64,
        /// How many there are.
        all: u64,
        /// Of which kind.
        kind: String,
        /// What is wrong with the first of them.
        first: String,
    },
    /// The file of a schema is gone and its records are not.
    #[error(
        "The schema {kind}.json is gone. Its records, {count} of them, stay, and pages read them \
         again when it comes back"
    )]
    Gone {
        /// Of which kind.
        kind: String,
        /// How many records wait for it.
        count: u64,
    },
    /// The records cannot be read or written.
    #[error(transparent)]
    Database(#[from] db::Error),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        !matches!(
            self,
            Self::NoView { .. }
                | Self::NotRead { .. }
                | Self::NoFolder { .. }
                | Self::Database(_)
        )
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

/// Why a query gave no rows, in words for who wrote it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct QueryError(pub(crate) String);

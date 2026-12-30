//! The pages that Aigent brings: an overview of the workspace, and an example over records of one kind.

use std::io::{self, Write as _};
use std::path::Path;
use std::sync::Arc;

use db::Database;
use fs::OpenOptions;
use serde_json::json;

use crate::{Error, Templates};

/// By this the database knows that the user had them already. Those that the user has deleted do not
/// come back.
const ADDED: &str = "default_pages";

const OVERVIEW: (&str, &str) = (
    "workspace.mdx",
    include_str!("../../../../defaults/pages/workspace.mdx"),
);
const EXAMPLE: (&str, &str) = (
    "decisions.mdx",
    include_str!("../../../../defaults/pages/decisions.mdx"),
);
const EXAMPLE_SCHEMA: (&str, &str) = (
    "decision.json",
    include_str!("../../../../defaults/schema/decision.json"),
);

/// Writes them when there is no page yet, once for ever.
pub(super) fn add(
    database: &Database,
    pages: &Path,
    schemas: &Path,
) -> Result<(), Error> {
    if database.state(ADDED).map_err(Error::NotKnown)?.is_some() {
        return Ok(());
    }
    let (templates, problems) = Templates::read(pages, None);
    if !problems.is_empty() {
        // Nobody knows what is there. The user is told by the read that follows.
        return Ok(());
    }
    if templates.is_empty() {
        let write = |folder: &Path, (name, text): (&'static str, &str)| {
            write_new(&folder.join(name), text).map_err(|error| Error::NotWritten {
                name,
                source: Arc::new(error),
            })
        };
        write(pages, OVERVIEW)?;
        // Over another schema of this name the example would only show mistakes.
        if write(schemas, EXAMPLE_SCHEMA)? {
            write(pages, EXAMPLE)?;
        }
    }
    database
        .set_state(ADDED, &json!(true))
        .map_err(Error::NotKnown)
}

/// Says whether the file was written. One that is there already stays as it is.
fn write_new(path: &Path, text: &str) -> io::Result<bool> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(text.as_bytes()).map(|()| true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

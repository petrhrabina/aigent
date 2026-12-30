//! The pages that Aigent brings: an overview of the workspace, and an example over records of one kind.

use std::io::{self, Write as _};
use std::path::Path;

use domain::{BackendError, Result};
use fs::OpenOptions;
use pages::Templates;
use serde_json::json;
use store::Store;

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
pub(super) fn add(store: &Store, pages: &Path, schemas: &Path) -> Result<()> {
    let is_added = store.database().state(ADDED).map_err(|error| {
        BackendError::failed("It is not known whether there are pages", error)
    })?;
    if is_added.is_some() {
        return Ok(());
    }
    let (templates, problems) = Templates::read(pages, None);
    if !problems.is_empty() {
        // Nobody knows what is there. The user is told by the read that follows.
        return Ok(());
    }
    if templates.is_empty() {
        let write = |folder: &Path, (name, text): (&str, &str)| {
            write_new(&folder.join(name), text).map_err(|error| {
                let what = format!("The default page {name} could not be written");
                BackendError::failed(what, error)
            })
        };
        write(pages, OVERVIEW)?;
        // Over another schema of this name the example would only show mistakes.
        if write(schemas, EXAMPLE_SCHEMA)? {
            write(pages, EXAMPLE)?;
        }
    }
    let database = store.database();
    database.set_state(ADDED, &json!(true)).map_err(|error| {
        BackendError::failed("The default pages will be written again", error)
    })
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

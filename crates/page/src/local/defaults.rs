//! The pages that Aigent brings: an overview of the workspace, an example over records of one kind, and what a
//! project is.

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
/// The same of that of a project, which came later: who has had the others is to get this one too.
const PROJECT_ADDED: &str = "default_project_pages";

const OVERVIEW: (&str, &str) = (
    "workspace.mdx",
    include_str!("../../../../defaults/pages/workspace.mdx"),
);
const EXAMPLE: (&str, &str) = (
    "decisions.mdx",
    include_str!("../../../../defaults/pages/decisions.mdx"),
);
const PROJECT: (&str, &str) = (
    "project.mdx",
    include_str!("../../../../defaults/pages/projects/project.mdx"),
);
const EXAMPLE_SCHEMA: (&str, &str) = (
    "decision.json",
    include_str!("../../../../defaults/schema/decision.json"),
);

/// Writes those of a workspace when there is no page yet, and that of a project when there is none of projects,
/// each once for ever. Says what could not be written.
pub(super) fn add(
    database: &Database,
    pages: &Path,
    projects: &Path,
    schemas: &Path,
) -> Vec<Error> {
    // With the folder of projects in it: who has only pages of projects has begun already.
    let of_workspace = add_once(database, ADDED, pages, || {
        write(pages, OVERVIEW)?;
        // Over another schema of this name the example would only show mistakes.
        if write(schemas, EXAMPLE_SCHEMA)? {
            write(pages, EXAMPLE)?;
        }
        Ok(())
    });
    let of_project = add_once(database, PROJECT_ADDED, projects, || {
        write(projects, PROJECT).map(|_| ())
    });
    let failed = [of_workspace, of_project].into_iter();
    failed.filter_map(Result::err).collect()
}

fn add_once(
    database: &Database,
    added: &str,
    folder: &Path,
    add: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    if database.state(added).map_err(Error::NotKnown)?.is_some() {
        return Ok(());
    }
    let (templates, problems) = Templates::read(folder, None);
    if !problems.is_empty() {
        // Nobody knows what is there. The user is told by the read that follows.
        return Ok(());
    }
    if templates.is_empty() {
        add()?;
    }
    database
        .set_state(added, &json!(true))
        .map_err(Error::NotKnown)
}

fn write(folder: &Path, (name, text): (&'static str, &str)) -> Result<bool, Error> {
    write_new(&folder.join(name), text).map_err(|error| Error::NotWritten {
        name,
        source: Arc::new(error),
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

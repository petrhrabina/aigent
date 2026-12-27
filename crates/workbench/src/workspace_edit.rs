//! What a language server's workspace edit asks for, step by step, and whether all of it can be
//! done. It is found out before the first step, so that a refactoring is not left half done.

use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
};

use lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, ResourceOp, TextDocumentEdit,
    TextEdit, Url, WorkspaceEdit,
};
use rpc::file::path_after_rename;

/// One step of a workspace edit. A `keep` step is left out if its target is there already.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    Edit {
        path: PathBuf,
        edits: Vec<TextEdit>,
    },
    Create {
        path: PathBuf,
        keep: bool,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
        keep: bool,
    },
    Delete {
        path: PathBuf,
        /// It is no error that there is nothing to delete.
        if_there: bool,
    },
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Edit { path, .. } => write!(f, "edit {}", path.display()),
            Step::Create { path, .. } => write!(f, "create {}", path.display()),
            Step::Rename { from, to, .. } => {
                write!(f, "rename {} to {}", from.display(), to.display())
            }
            Step::Delete { path, .. } => write!(f, "delete {}", path.display()),
        }
    }
}

/// The steps of `edit` in their order, or why it cannot be done.
pub(crate) fn steps(edit: &WorkspaceEdit) -> Result<Vec<Step>, String> {
    match (&edit.document_changes, &edit.changes) {
        (Some(DocumentChanges::Edits(edits)), _) => {
            edits.iter().map(text_edit).collect()
        }
        (Some(DocumentChanges::Operations(operations)), _) => operations
            .iter()
            .map(|operation| match operation {
                DocumentChangeOperation::Edit(edit) => text_edit(edit),
                DocumentChangeOperation::Op(op) => file_operation(op),
            })
            .collect(),
        (None, Some(changes)) => {
            let mut steps = changes
                .iter()
                .map(|(url, edits)| Ok((file(url)?, edits.clone())))
                .collect::<Result<Vec<_>, String>>()?;
            // The map has no order. The file of the last step is the one in front.
            steps.sort_by(|(a, _), (b, _)| a.cmp(b));
            Ok(steps
                .into_iter()
                .map(|(path, edits)| Step::Edit { path, edits })
                .collect())
        }
        (None, None) => Ok(Vec::new()),
    }
}

fn file(url: &Url) -> Result<PathBuf, String> {
    url.to_file_path().map_err(|()| format!("{url} is no file"))
}

fn text_edit(edit: &TextDocumentEdit) -> Result<Step, String> {
    let edits = edit.edits.iter().map(|edit| match edit {
        OneOf::Left(edit) => edit.clone(),
        OneOf::Right(annotated) => annotated.text_edit.clone(),
    });
    Ok(Step::Edit {
        path: file(&edit.text_document.uri)?,
        edits: edits.collect(),
    })
}

/// A file is never written over, though a server may ask for it: `overwrite` only wins over
/// `ignoreIfExists`, as the protocol says.
fn file_operation(op: &ResourceOp) -> Result<Step, String> {
    let keep = |overwrite: Option<bool>, ignore: Option<bool>| {
        ignore == Some(true) && overwrite != Some(true)
    };
    Ok(match op {
        ResourceOp::Create(create) => Step::Create {
            path: file(&create.uri)?,
            keep: create
                .options
                .as_ref()
                .is_some_and(|o| keep(o.overwrite, o.ignore_if_exists)),
        },
        ResourceOp::Rename(rename) => Step::Rename {
            from: file(&rename.old_uri)?,
            to: file(&rename.new_uri)?,
            keep: rename
                .options
                .as_ref()
                .is_some_and(|o| keep(o.overwrite, o.ignore_if_exists)),
        },
        ResourceOp::Delete(delete) => Step::Delete {
            path: file(&delete.uri)?,
            if_there: delete
                .options
                .as_ref()
                .is_some_and(|o| o.ignore_if_not_exists == Some(true)),
        },
    })
}

/// What the proxy has said of paths: why nothing can be created there, or `None` if it can.
pub(crate) type OnDisk = HashMap<PathBuf, Option<String>>;

/// The answer of [`check`].
#[derive(Debug, PartialEq)]
pub(crate) enum Checked {
    /// The proxy has to be asked about this path first.
    Ask(PathBuf),
    /// It cannot be done, for this reason.
    Refused(String),
    /// The steps to do.
    Ready(Vec<Step>),
}

/// Whether all of `steps` can be done one after another. `open` says why a path that is not on
/// the disk is still taken.
pub(crate) fn check(
    steps: &[Step],
    on_disk: &OnDisk,
    open: impl Fn(&Path) -> Option<String>,
) -> Checked {
    let mut check = Check {
        done: Vec::new(),
        on_disk,
        open,
    };
    for step in steps {
        match check.is_to_be_done(step) {
            Ok(true) => check.done.push(step.clone()),
            Ok(false) => {}
            Err(stop) => return stop,
        }
    }
    Checked::Ready(check.done)
}

struct Check<'a, F> {
    /// The steps that can be done, up to the one that is looked at.
    done: Vec<Step>,
    on_disk: &'a OnDisk,
    open: F,
}

impl<F: Fn(&Path) -> Option<String>> Check<'_, F> {
    fn is_to_be_done(&self, step: &Step) -> Result<bool, Checked> {
        match step {
            Step::Edit { .. } => Ok(true),
            Step::Create { path, keep } => self.target(path, *keep),
            Step::Rename { from, to, keep } => {
                self.source(from, false)?;
                self.target(to, *keep)
            }
            Step::Delete { path, if_there } => self.source(path, *if_there),
        }
    }

    /// Whether there is something at `path`, which only `if_there` allows not to be so.
    fn source(&self, path: &Path, if_there: bool) -> Result<bool, Checked> {
        if self.taken(path)?.is_some() {
            return Ok(true);
        }
        if if_there {
            return Ok(false);
        }
        Err(Checked::Refused(format!("{} is not there", path.display())))
    }

    /// Whether something is to be made at `path`, which has to be free unless `keep`.
    fn target(&self, path: &Path, keep: bool) -> Result<bool, Checked> {
        let why = match self.taken(path)? {
            Some(_) if keep => return Ok(false),
            // A tab of a file that a step before this one moves away goes with it.
            None if matches!(after(&self.done, path), Now::AsOnDisk(_)) => {
                (self.open)(path)
            }
            why => why,
        };
        why.map_or(Ok(true), |why| Err(Checked::Refused(why)))
    }

    /// Why nothing can be created at `path` once `done` is done, or `None` if it can.
    fn taken(&self, path: &Path) -> Result<Option<String>, Checked> {
        match after(&self.done, path) {
            Now::Free => Ok(None),
            Now::Taken => Ok(Some(format!("{} already exists", path.display()))),
            Now::AsOnDisk(before) => match self.on_disk.get(&before) {
                Some(why) => Ok(why.clone()),
                None => Err(Checked::Ask(before)),
            },
        }
    }
}

/// What is at a path after some steps.
enum Now {
    Free,
    Taken,
    /// What the disk has at this path before the steps.
    AsOnDisk(PathBuf),
}

fn after(done: &[Step], path: &Path) -> Now {
    let mut path = path.to_path_buf();
    for step in done.iter().rev() {
        match step {
            Step::Edit { .. } => {}
            Step::Create { path: created, .. } => {
                if created.starts_with(&path) {
                    return Now::Taken;
                }
            }
            Step::Rename { from, to, .. } => {
                if let Some(before) = path_after_rename(&path, to, from) {
                    path = before;
                } else if to.starts_with(&path) {
                    return Now::Taken;
                } else if path.starts_with(from) {
                    return Now::Free;
                }
            }
            Step::Delete { path: deleted, .. } => {
                if path.starts_with(deleted) {
                    return Now::Free;
                }
            }
        }
    }
    Now::AsOnDisk(path)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::{Value, json};

    use super::{Checked, OnDisk, Step, check, steps};

    fn parsed(changes: Value) -> Result<Vec<Step>, String> {
        steps(
            &serde_json::from_value(json!({ "documentChanges": changes })).unwrap(),
        )
    }

    fn create(name: &str) -> Value {
        json!({ "kind": "create", "uri": format!("file:///w/{name}") })
    }

    fn rename(from: &str, to: &str) -> Value {
        json!({
            "kind": "rename",
            "oldUri": format!("file:///w/{from}"),
            "newUri": format!("file:///w/{to}"),
        })
    }

    fn delete(name: &str) -> Value {
        json!({ "kind": "delete", "uri": format!("file:///w/{name}") })
    }

    fn edit(name: &str) -> Value {
        json!({
            "textDocument": { "uri": format!("file:///w/{name}"), "version": null },
            "edits": [],
        })
    }

    fn with(mut op: Value, option: &str) -> Value {
        op["options"][option] = json!(true);
        op
    }

    /// The steps that are done with the files `there` on the disk, or why none is.
    fn outcome(changes: Value, there: &[&str]) -> Result<Vec<String>, String> {
        let steps = parsed(changes)?;
        let mut on_disk = OnDisk::new();
        loop {
            match check(&steps, &on_disk, |path| {
                path.ends_with("open").then(|| "open in a tab".to_string())
            }) {
                Checked::Ask(path) => {
                    let is_there =
                        there.iter().any(|t| Path::new("/w").join(t) == path);
                    let why = is_there.then(|| "it exists".to_string());
                    assert!(on_disk.insert(path, why).is_none(), "asked twice");
                }
                Checked::Refused(why) => return Err(why),
                Checked::Ready(steps) => {
                    return Ok(steps.iter().map(|s| s.to_string()).collect());
                }
            }
        }
    }

    #[test]
    fn the_steps_keep_their_order() {
        let changes = json!([
            edit("a"),
            rename("a", "b"),
            edit("b"),
            create("a"),
            delete("c"),
            edit("a"),
        ]);
        assert_eq!(
            outcome(changes, &["a", "c"]).unwrap(),
            [
                "edit /w/a",
                "rename /w/a to /w/b",
                "edit /w/b",
                "create /w/a",
                "delete /w/c",
                "edit /w/a",
            ]
        );
    }

    #[test]
    fn nothing_is_done_when_one_step_cannot_be() {
        for (op, why) in [
            (create("there"), "it exists"),
            (with(create("there"), "overwrite"), "it exists"),
            (create("open"), "open in a tab"),
            (rename("a", "there"), "it exists"),
            (rename("missing", "b"), "/w/missing is not there"),
            (delete("missing"), "/w/missing is not there"),
        ] {
            let changes = json!([edit("a"), op]);
            assert_eq!(outcome(changes, &["a", "there"]), Err(why.to_string()));
        }
        let url = json!([{ "kind": "create", "uri": "untitled:x" }]);
        assert_eq!(parsed(url), Err("untitled:x is no file".to_string()));
    }

    #[test]
    fn a_step_that_may_be_ignored_is_left_out() {
        let changes = json!([
            with(create("there"), "ignoreIfExists"),
            with(rename("a", "there"), "ignoreIfExists"),
            with(delete("missing"), "ignoreIfNotExists"),
            edit("there"),
        ]);
        assert_eq!(
            outcome(changes, &["a", "there"]).unwrap(),
            ["edit /w/there"]
        );
    }

    #[test]
    fn a_step_is_checked_against_what_the_steps_before_it_leave() {
        // The files of a folder move with it.
        let moved = json!([rename("dir", "to"), rename("to/a", "to/b")]);
        assert!(outcome(moved, &["dir", "dir/a"]).is_ok());
        let gone = json!([rename("dir", "to"), delete("dir/a")]);
        assert!(outcome(gone, &["dir", "dir/a"]).is_err());
        let twice = json!([create("new"), create("new")]);
        assert!(outcome(twice, &[]).is_err());
        let again = json!([delete("a"), create("a")]);
        assert!(outcome(again, &["a"]).is_ok());
    }
}

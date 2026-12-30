//! What Claude changes in files: the texts before an edit and after it, the edits of a turn put together
//! by files, and their patches.
//!
//! Claude Code tells the original text and what it has put into it. Its own patch is only a check: it has
//! spaces in the place of tabs.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use domain::{
    BackendError, EditTexts, FileEdit, Item, ItemContent, LineCounts, Patch,
    PatchFile, Result,
};
use git2::DiffOptions;
use serde_json::Value;

/// The tools that change files and say which.
const TOOLS: [&str; 4] = ["Edit", "MultiEdit", "Write", "NotebookEdit"];

/// Up to here a patch has the whole file around the changes, as those of git in the proxy have.
const WHOLE: usize = 2 * 1024 * 1024;

/// The lines around a change where the whole file is too much.
const FEW: u32 = 3;

/// A longer patch is not shown in a question, the text of it is.
const LONGEST_ASKED: usize = 10_000;

/// What a tool that has ended without an error has changed. `subject` is what it was called with and
/// `result` its output as data, which an old conversation need not have.
pub(crate) fn done(
    tool: &str,
    subject: &str,
    result: Option<&Value>,
) -> Option<FileEdit> {
    if !TOOLS.contains(&tool) {
        return None;
    }
    let result = result.unwrap_or(&Value::Null);
    let has_failed = result["error"].as_str().is_some_and(|it| !it.is_empty());
    // One that was put aside for a review has changed nothing.
    if has_failed || result["staged"] == Value::Bool(true) {
        return None;
    }
    let told = ["filePath", "notebook_path"].map(|name| result[name].as_str());
    let path = told.into_iter().flatten().next().unwrap_or(subject);
    if path.is_empty() {
        return None;
    }
    let is_new = result["type"] == "create"
        || (tool == "Edit"
            && result["originalFile"].is_null()
            && result["oldString"] == "");
    let mut edit = FileEdit {
        path: PathBuf::from(path),
        is_new,
        lines: told_lines(result),
        texts: None,
    };
    if let Some((before, after)) = texts_of(tool, result, is_new) {
        if before == after && !is_new {
            return None;
        }
        edit.lines = count(&before, &after);
        edit.texts = Some(EditTexts {
            before: before.into(),
            after: after.into(),
        });
    }
    Some(edit)
}

/// The text before and after, `None` when Claude Code has not told them, such as those of a large file.
fn texts_of(tool: &str, result: &Value, is_new: bool) -> Option<(String, String)> {
    let text = |name: &str| result[name].as_str().map(str::to_string);
    if tool == "NotebookEdit" {
        return Some((text("original_file")?, text("updated_file")?));
    }
    let before = match text("originalFile").or_else(|| text("originalFileContents"))
    {
        Some(before) => before,
        None if is_new => String::new(),
        None => return None,
    };
    let after = match tool {
        "Write" => text("content")?,
        "Edit" => put(
            &before,
            result["oldString"].as_str()?,
            result["newString"].as_str()?,
            result["replaceAll"] == Value::Bool(true),
        )?,
        _ => put_all(&before, &result["edits"])?,
    };
    // How many lines came and went by the patch of Claude Code. When it is another number, the texts are
    // not what has really happened.
    let hunks = result["structuredPatch"].as_array().into_iter().flatten();
    let grown = hunks.map(|hunk| {
        let lines = |name: &str| hunk[name].as_u64().unwrap_or_default();
        [lines("oldLines"), lines("newLines")]
    });
    let grown: Vec<_> = grown.collect();
    let lines = |text: &str| text.lines().count() as u64;
    let [old, new] = [0, 1].map(|side| grown.iter().map(|it| it[side]).sum::<u64>());
    if !grown.is_empty() && new + lines(&before) != old + lines(&after) {
        tracing::debug!(tool, "an edit is not what its patch says");
        return None;
    }
    Some((before, after))
}

/// The lines by the patch of Claude Code.
fn told_lines(result: &Value) -> Option<LineCounts> {
    let hunks = result["structuredPatch"].as_array()?;
    let lines = hunks.iter().filter_map(|hunk| hunk["lines"].as_array());
    let lines = lines.flatten().filter_map(Value::as_str);
    let mut counts = LineCounts::default();
    for line in lines {
        counts.added += usize::from(line.starts_with('+'));
        counts.removed += usize::from(line.starts_with('-'));
    }
    (counts != LineCounts::default()).then_some(counts)
}

/// `text` with `new` in the place of `old`, the way Claude Code does it. `None` when `old` is not there.
fn put(text: &str, old: &str, new: &str, is_everywhere: bool) -> Option<String> {
    if old.is_empty() {
        return text.is_empty().then(|| new.to_string());
    }
    // Lines that are removed whole do not leave an empty one.
    let line = format!("{old}\n");
    let old = if new.is_empty() && !old.ends_with('\n') && text.contains(&line) {
        &line
    } else {
        old
    };
    if !text.contains(old) {
        return None;
    }
    Some(if is_everywhere {
        text.replace(old, new)
    } else {
        text.replacen(old, new, 1)
    })
}

/// The edits of one call, one after another.
fn put_all(text: &str, edits: &Value) -> Option<String> {
    edits
        .as_array()?
        .iter()
        .try_fold(text.to_string(), |text, edit| {
            put(
                &text,
                edit["old_string"].as_str()?,
                edit["new_string"].as_str()?,
                edit["replace_all"] == Value::Bool(true),
            )
        })
}

/// The last texts of files, so that an edit which goes on from the one before shares its text.
#[derive(Debug, Default)]
pub(crate) struct Latest(HashMap<PathBuf, Arc<str>>);

impl Latest {
    pub(crate) fn share(&mut self, edit: &mut FileEdit) {
        let Some(texts) = &mut edit.texts else {
            return;
        };
        let last = self.0.insert(edit.path.clone(), texts.after.clone());
        if let Some(last) = last.filter(|last| *last == texts.before) {
            texts.before = last;
        }
    }
}

/// What the items of a turn have changed, each file once: from before its first edit to after the last one,
/// so with what others have done to it meanwhile, such as a formatter. `known` is the last answer.
pub(crate) fn of_turn(items: &[Arc<Item>], known: &[FileEdit]) -> Vec<FileEdit> {
    fn collect<'a>(
        items: &'a [Arc<Item>],
        edits: &mut Vec<(Option<SystemTime>, &'a FileEdit)>,
    ) {
        for item in items {
            match &item.content {
                ItemContent::Tool(tool) => {
                    edits.extend(tool.edit.iter().map(|edit| (item.time, edit)));
                }
                ItemContent::Subagent(agent) => collect(&agent.items, edits),
                _ => {}
            }
        }
    }
    let mut edits = Vec::new();
    collect(items, &mut edits);
    // Subagents work at the same time.
    edits.sort_by_key(|(time, _)| *time);

    let mut files: Vec<(&FileEdit, &FileEdit)> = Vec::new();
    for (_, edit) in edits {
        match files.iter_mut().find(|(first, _)| first.path == edit.path) {
            Some((_, last)) => *last = edit,
            None => files.push((edit, edit)),
        }
    }
    let joined = files.into_iter().filter_map(|(first, last)| {
        if std::ptr::eq(first, last) {
            return Some(first.clone());
        }
        let (Some(from), Some(to)) = (&first.texts, &last.texts) else {
            return Some(FileEdit {
                lines: None,
                texts: None,
                ..first.clone()
            });
        };
        let texts = EditTexts {
            before: from.before.clone(),
            after: to.after.clone(),
        };
        // It was changed and put back.
        if texts.before == texts.after && !first.is_new {
            return None;
        }
        let same = known.iter().find(|it| {
            it.path == first.path && it.texts.as_ref().is_some_and(|it| *it == texts)
        });
        let lines = match same {
            Some(same) => same.lines,
            None => count(&texts.before, &texts.after),
        };
        Some(FileEdit {
            path: first.path.clone(),
            is_new: first.is_new,
            lines,
            texts: Some(texts),
        })
    });
    joined.collect()
}

/// The patch of an edit for the window. `path` is that of the file from `cwd`.
pub(crate) fn patch(cwd: &Path, path: &str, edit: &FileEdit) -> Result<Patch> {
    let Some(texts) = &edit.texts else {
        return Err(BackendError::refused(
            "The conversation does not have the texts of this edit",
        ));
    };
    let context = if texts.before.len().max(texts.after.len()) > WHOLE {
        FEW
    } else {
        u32::MAX / 2
    };
    let mut shown = patch_of(path, &texts.before, &texts.after, context)
        .map_err(|error| BackendError::failed("The edit cannot be shown", error))?;
    // One outside of the folder has a path from the root of the disk.
    if Path::new(path).is_absolute() || !cwd.join(path).is_file() {
        shown.files.clear();
    }
    Ok(shown)
}

/// What a tool would change, for the question whether it may. `None` when it is no edit, or one that cannot
/// be shown as a patch: the question has the words of Claude then.
pub(crate) fn proposed(tool: &str, input: &Value, cwd: &Path) -> Option<Patch> {
    if !["Edit", "MultiEdit", "Write"].contains(&tool) {
        return None;
    }
    let path = cwd.join(input["file_path"].as_str()?);
    let before = match text_on_disk(&path) {
        Ok(before) => before?,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "a file that Claude wants to change cannot be read");
            return None;
        }
    };
    let after = match tool {
        "Write" => input["content"].as_str()?.to_string(),
        "Edit" => put(
            &before,
            input["old_string"].as_str()?,
            input["new_string"].as_str()?,
            input["replace_all"] == Value::Bool(true),
        )?,
        _ => put_all(&before, &input["edits"])?,
    };
    if before == after || after.len() > WHOLE {
        return None;
    }
    let shown = path.strip_prefix(cwd).unwrap_or(&path).to_string_lossy();
    match patch_of(&shown, &before, &after, FEW) {
        Ok(asked) if asked.text.lines().count() <= LONGEST_ASKED => Some(asked),
        Ok(_) => None,
        Err(error) => {
            tracing::warn!(%error, "an edit that Claude asks about has no patch");
            None
        }
    }
}

/// Empty when there is no file, `None` when it is too large or none that can be read whole.
fn text_on_disk(path: &Path) -> std::io::Result<Option<String>> {
    match fs::metadata(path) {
        Ok(file) if !file.is_file() || file.len() > WHOLE as u64 => Ok(None),
        Ok(_) => fs::read_to_string(path).map(Some),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Some(String::new())),
        Err(error) => Err(error),
    }
}

fn patch_of(
    path: &str,
    before: &str,
    after: &str,
    context: u32,
) -> std::result::Result<Patch, git2::Error> {
    // The names in a patch never begin at the root.
    let name = path.trim_start_matches('/');
    let text = compared(name, before, after, context)?.to_buf()?;
    Ok(Patch {
        text: String::from_utf8_lossy(&text).into_owned(),
        files: vec![PatchFile {
            name: name.to_string(),
            path: path.to_string(),
        }],
        left_out: Vec::new(),
    })
}

fn compared<'a>(
    name: &str,
    before: &'a str,
    after: &'a str,
    context: u32,
) -> std::result::Result<git2::Patch<'a>, git2::Error> {
    let mut options = DiffOptions::new();
    options.context_lines(context).force_text(true);
    let name = Some(Path::new(name));
    let (before, after) = (before.as_bytes(), after.as_bytes());
    git2::Patch::from_buffers(before, name, after, name, Some(&mut options))
}

fn count(before: &str, after: &str) -> Option<LineCounts> {
    let stats = compared("file", before, after, 0).and_then(|it| it.line_stats());
    match stats {
        Ok((_, added, removed)) => Some(LineCounts { added, removed }),
        Err(error) => {
            tracing::warn!(%error, "the lines of an edit cannot be counted");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn hunk(old: usize, new: usize, lines: &[&str]) -> Value {
        json!([{ "oldStart": 1, "oldLines": old, "newStart": 1, "newLines": new, "lines": lines }])
    }

    fn texts(edit: &FileEdit) -> (&str, &str) {
        let texts = edit.texts.as_ref().unwrap();
        (&texts.before, &texts.after)
    }

    fn counts(added: usize, removed: usize) -> LineCounts {
        LineCounts { added, removed }
    }

    #[test]
    fn an_edit_has_the_real_texts_though_its_patch_has_no_tabs() {
        // As Claude Code 2.1.358 has stored it.
        let result = json!({
            "filePath": "/a.txt", "oldString": "\t\tthree\nfour & $x",
            "newString": "\t\t3\nfour & $y\n\tnew",
            "originalFile": "one\n\ttwo\n\t\tthree\nfour & $x\nfive\n",
            "structuredPatch": hunk(5, 6, &[
                " one", "   two", "-    three", "-four & $x", "+    3", "+four & $y", "+  new", " five",
            ]),
            "userModified": false, "replaceAll": false,
        });
        let edit = done("Edit", "/a.txt", Some(&result)).unwrap();
        let after = "one\n\ttwo\n\t\t3\nfour & $y\n\tnew\nfive\n";
        assert_eq!(texts(&edit).1, after);
        assert_eq!((edit.is_new, edit.lines), (false, Some(counts(3, 2))));

        // It was not told whole.
        let mut large = result.clone();
        large["originalFile"] = Value::Null;
        let edit = done("Edit", "/a.txt", Some(&large)).unwrap();
        assert_eq!((edit.texts, edit.lines), (None, Some(counts(3, 2))));
        // What its patch says is something else.
        let mut other = result;
        other["structuredPatch"] = hunk(1, 5, &["-a", "+b"]);
        assert_eq!(done("Edit", "/a.txt", Some(&other)).unwrap().texts, None);
    }

    #[test]
    fn a_written_file_is_new_or_changed_or_the_same() {
        let write = |kind: &str, before: Value| {
            let result = json!({
                "type": kind, "filePath": "/a.txt", "content": "1\n2\n", "structuredPatch": [],
                "originalFile": before,
            });
            done("Write", "/a.txt", Some(&result))
        };
        let new = write("create", Value::Null).unwrap();
        assert_eq!((new.is_new, new.lines), (true, Some(counts(2, 0))));
        assert_eq!(texts(&new), ("", "1\n2\n"));
        let changed = write("update", json!("1\n")).unwrap();
        assert_eq!((changed.is_new, changed.lines), (false, Some(counts(1, 0))));
        assert_eq!(write("update", json!("1\n2\n")), None);
        let large = write("update", Value::Null).unwrap();
        assert_eq!((large.lines, large.texts), (None, None));
    }

    #[test]
    fn a_notebook_and_more_edits_at_once_have_their_texts() {
        let result = json!({
            "notebook_path": "/a.ipynb", "original_file": "1\n", "updated_file": "2\n", "error": "",
        });
        let edit = done("NotebookEdit", "/a.ipynb", Some(&result)).unwrap();
        assert_eq!(texts(&edit), ("1\n", "2\n"));
        let failed = json!({ "notebook_path": "/a.ipynb", "error": "No such cell" });
        assert_eq!(done("NotebookEdit", "/a.ipynb", Some(&failed)), None);

        let result = json!({
            "filePath": "/a", "originalFileContents": "a a\nb\nc\n", "edits": [
                { "old_string": "a", "new_string": "x", "replace_all": true },
                { "old_string": "b", "new_string": "" },
            ],
        });
        let edit = done("MultiEdit", "/a", Some(&result)).unwrap();
        assert_eq!(texts(&edit), ("a a\nb\nc\n", "x x\nc\n"));
    }

    #[test]
    fn what_is_not_told_is_not_made_up() {
        let unknown = done("Edit", "/a.txt", None).unwrap();
        assert_eq!((unknown.lines, unknown.texts), (None, None));
        assert_eq!(done("Bash", "touch a", None), None);
        assert_eq!(done("Edit", "", None), None);
        let staged = json!({ "filePath": "/a", "staged": true });
        assert_eq!(done("Edit", "/a", Some(&staged)), None);
    }

    #[test]
    fn a_patch_names_the_file_only_while_it_can_be_opened() {
        let folder = tempfile::tempdir().unwrap();
        let cwd = folder.path();
        let edit = FileEdit {
            path: cwd.join("a b.txt"),
            is_new: false,
            lines: None,
            texts: Some(EditTexts {
                before: "1\n2\n3\n4\n5\n6\n".into(),
                after: "1\n2\n3\n4\n5\nsix\n".into(),
            }),
        };
        let gone = patch(cwd, "a b.txt", &edit).unwrap();
        assert!(
            gone.text.contains("\n 1\n") && gone.text.contains("\n+six\n"),
            "{}",
            gone.text
        );
        assert_eq!(gone.files, []);
        fs::write(cwd.join("a b.txt"), "").unwrap();
        let there = patch(cwd, "a b.txt", &edit).unwrap();
        assert_eq!(there.files[0].path, "a b.txt");
        assert!(there.text.contains("+++ b/a b.txt"), "{}", there.text);
        let outside = patch(cwd, "/etc/hosts", &edit).unwrap();
        assert_eq!(outside.files, []);
    }

    #[test]
    fn a_question_has_the_patch_of_what_would_change() {
        let folder = tempfile::tempdir().unwrap();
        let cwd = folder.path();
        fs::write(cwd.join("a.txt"), "1\n2\n3\n4\n5\n6\n7\n8\n").unwrap();
        let ask = |tool: &str, fields: Value| {
            let mut input = json!({ "file_path": cwd.join("a.txt") });
            let known = input.as_object_mut().unwrap();
            known.extend(fields.as_object().unwrap().clone());
            proposed(tool, &input, cwd).map(|it| it.text)
        };
        let edit = json!({ "old_string": "7", "new_string": "seven" });
        let text = ask("Edit", edit).unwrap();
        assert!(text.contains("-7\n+seven\n 8\n"), "{text}");
        assert!(!text.contains("\n 3\n"), "{text}");
        let new = json!({ "file_path": "new.txt", "content": "1\n" });
        assert!(ask("Write", new).unwrap().contains("+1\n"));
        // What is not in the file, what changes nothing, a folder and another tool.
        let gone = json!({ "old_string": "9", "new_string": "nine" });
        assert_eq!(ask("Edit", gone), None);
        let same = json!({ "content": "1\n2\n3\n4\n5\n6\n7\n8\n" });
        assert_eq!(ask("Write", same), None);
        assert_eq!(
            ask("Write", json!({ "file_path": cwd, "content": "" })),
            None
        );
        assert_eq!(ask("Bash", json!({ "command": "ls" })), None);
    }
}

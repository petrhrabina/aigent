//! What is being written: its completion, the messages that wait for their turn, and what is kept
//! of it for later.

use std::{collections::BTreeSet, ops::Range, path::Path, path::PathBuf, rc::Rc};

use bridge::agent::SlashCommand;
use floem::reactive::{RwSignal, Scope};
use text_util::fuzzy::best;

use crate::{
    mention::{self, Typed},
    message::{Message, PromptImage},
};

/// How many suggestions are shown.
const MAX_SUGGESTIONS: usize = 50;

/// Lists the files of the project of the panel and gives them, absolute, to the function.
pub type ListFiles = Rc<dyn Fn(Box<dyn FnOnce(Vec<PathBuf>)>)>;

/// The files and folders of the project as mentions have them.
pub(crate) fn mentionable(files: &[PathBuf], cwd: &Path) -> Vec<String> {
    let mut folders = BTreeSet::new();
    for file in files {
        let mut folder = file.parent();
        while let Some(of) = folder.filter(|of| *of != cwd && of.starts_with(cwd)) {
            if !folders.insert(of) {
                break;
            }
            folder = of.parent();
        }
    }
    let folders = folders
        .into_iter()
        .map(|of| mention::short_path(of, cwd, true));
    let files = files.iter().map(|of| mention::short_path(of, cwd, false));
    let mut all: Vec<_> = files.chain(folders).collect();
    // The ones at the top first, for an empty search.
    all.sort_by_cached_key(|path| {
        let depth = path.trim_end_matches('/').matches('/').count();
        (depth, path.clone())
    });
    all
}

/// Something the word that is written can be completed to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Suggestion {
    /// What is shown.
    pub(crate) name: String,
    /// More about it, dim.
    pub(crate) detail: String,
    /// What is written in place of the word.
    pub(crate) insert: String,
}

/// What the word at the caret can be completed to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Suggestions {
    /// What they are, for the user.
    pub(crate) title: &'static str,
    /// The word.
    pub(crate) range: Range<usize>,
    pub(crate) items: Vec<Suggestion>,
    /// What there is to say when there are none.
    pub(crate) note: Option<String>,
}

/// The suggestions for the file `query`.
pub(crate) fn files(
    range: Range<usize>,
    query: &str,
    files: Option<&[String]>,
) -> Suggestions {
    let found = best(
        query,
        files.unwrap_or_default().iter().map(String::as_str),
        MAX_SUGGESTIONS,
    );
    let items = found.into_iter().filter_map(|at| {
        let path = files?.get(at)?;
        let (folder, name) = match path.trim_end_matches('/').rsplit_once('/') {
            Some((folder, _)) => (folder, &path[folder.len() + 1..]),
            None => ("", path.as_str()),
        };
        Some(Suggestion {
            name: name.to_string(),
            detail: folder.to_string(),
            insert: format!("{} ", mention::written(path)),
        })
    });
    let items: Vec<_> = items.collect();
    let note = match files {
        None => Some("Looking for the files…".to_string()),
        Some(_) if items.is_empty() => {
            Some("No file of the project matches.".to_string())
        }
        Some(_) => None,
    };
    Suggestions {
        title: "Files",
        range,
        items,
        note,
    }
}

/// The suggestions for `typed`, which is about commands. `None` for a file and when there is
/// nothing to say.
pub(crate) fn commands(
    typed: Typed,
    commands: Option<&[SlashCommand]>,
) -> Option<Suggestions> {
    let of = |command: &SlashCommand| {
        let hint = command.argument_hint.as_deref().unwrap_or_default();
        format!("/{} {hint}", command.name).trim_end().to_string()
    };
    match typed {
        Typed::File(..) => None,
        Typed::Command(range, query) => {
            let known = commands.unwrap_or_default();
            let names = known.iter().map(|command| command.name.as_str());
            let items: Vec<_> = best(&query, names, MAX_SUGGESTIONS)
                .into_iter()
                .map(|at| Suggestion {
                    name: of(&known[at]),
                    detail: known[at].description.clone(),
                    insert: format!("/{} ", known[at].name),
                })
                .collect();
            let note = match commands {
                None => Some(
                    "The commands are known once the agent runs. The choice of the \
                     model or a message starts it."
                        .to_string(),
                ),
                // It may be a path.
                Some(_) if items.is_empty() => return None,
                Some(_) => None,
            };
            Some(Suggestions {
                title: "Commands",
                range,
                items,
                note,
            })
        }
        Typed::Arguments(name) => {
            let command = commands?.iter().find(|command| command.name == name)?;
            command.argument_hint.as_ref()?;
            Some(Suggestions {
                title: "Commands",
                range: 0..0,
                items: Vec::new(),
                note: Some(of(command)),
            })
        }
    }
}

/// A message that waits until the turn before it has ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Queued {
    pub(crate) id: u64,
    pub(crate) message: Message,
}

/// A queued message that is being written again.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Editing {
    pub(crate) queued: Queued,
    /// Its place in the queue.
    pub(crate) at: usize,
    /// What was written before.
    pub(crate) before: Message,
}

/// What is written in a thread and was not sent.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unsent {
    /// The message that is being written, while another thread is shown.
    pub(crate) draft: RwSignal<String>,
    pub(crate) images: RwSignal<Vec<PromptImage>>,
    /// The first is sent next.
    pub(crate) queue: RwSignal<Vec<Queued>>,
    /// The queue waits for the user: the turn before it did not end well.
    pub(crate) held: RwSignal<bool>,
    /// The first of the queue is sent when the turn has ended, also when it was cancelled.
    pub(crate) hurries: RwSignal<bool>,
    pub(crate) editing: RwSignal<Option<Editing>>,
}

impl Unsent {
    pub(crate) fn new(cx: Scope) -> Self {
        Self {
            draft: cx.create_rw_signal(String::new()),
            images: cx.create_rw_signal(Vec::new()),
            queue: cx.create_rw_signal(Vec::new()),
            held: cx.create_rw_signal(false),
            hurries: cx.create_rw_signal(false),
            editing: cx.create_rw_signal(None),
        }
    }
}

/// What is kept of a thread for the next start of the editor. Images are not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// The message that was being written.
    pub text: String,
    /// The messages that waited for their turn.
    pub queue: Vec<String>,
}

impl Draft {
    /// Whether there is nothing to keep.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.queue.is_empty()
    }
}

/// What the panel needs for writing in any thread. Cheap to copy; all copies are the same.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Compose {
    pub(crate) suggestions: RwSignal<Option<Suggestions>>,
    /// The suggestion Enter takes.
    pub(crate) at: RwSignal<usize>,
    /// The files of the project, once they were listed.
    pub(crate) files: RwSignal<Option<Rc<Vec<String>>>>,
    /// The start of the word the user wants no suggestions for.
    pub(crate) dismissed: RwSignal<Option<usize>>,
    /// The sent message that was brought back: how many are after it, and its text.
    pub(crate) recalled: RwSignal<Option<(usize, String)>>,
    /// Something that could not be added to the message, for the user.
    pub(crate) problem: RwSignal<Option<String>>,
}

impl Compose {
    pub(crate) fn new(cx: Scope) -> Self {
        Self {
            suggestions: cx.create_rw_signal(None),
            at: cx.create_rw_signal(0),
            files: cx.create_rw_signal(None),
            dismissed: cx.create_rw_signal(None),
            recalled: cx.create_rw_signal(None),
            problem: cx.create_rw_signal(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{files, mentionable};

    #[test]
    fn folders_can_be_mentioned_too() {
        let paths = ["/w/src/a/b.rs", "/w/src/a/c.rs", "/w/z.md"].map(PathBuf::from);
        let all = mentionable(&paths, Path::new("/w"));
        assert_eq!(all, ["src/", "z.md", "src/a/", "src/a/b.rs", "src/a/c.rs"]);
        let found = files(0..2, "a/", Some(&all));
        assert_eq!(found.items[0].name, "a/");
        assert_eq!(found.items[0].detail, "src");
        assert_eq!(found.items[0].insert, "@src/a/ ");
    }
}

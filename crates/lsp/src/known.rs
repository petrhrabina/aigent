//! What the servers have said last of each file, and the list that is made of it for one folder.

use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{CodeDiagnostic, FileDiagnostics, Severity};

/// One error, warning or note, in the memory of the list that the server has sent.
#[derive(Clone, Debug)]
pub struct CodeProblem {
    all: Arc<[CodeDiagnostic]>,
    index: usize,
}

impl CodeProblem {
    fn of(all: &Arc<[CodeDiagnostic]>) -> impl Iterator<Item = Self> {
        let all = all.clone();
        (0..all.len()).map(move |index| Self {
            all: all.clone(),
            index,
        })
    }
}

impl Deref for CodeProblem {
    type Target = CodeDiagnostic;

    fn deref(&self) -> &CodeDiagnostic {
        &self.all[self.index]
    }
}

/// The problems of one file, the worst is the first.
#[derive(Clone, Debug)]
pub struct FileProblems {
    /// As in [`FileDiagnostics::path`].
    pub path: String,
    /// At least one.
    pub items: Vec<CodeProblem>,
}

/// What is wrong in the code of one folder. The files with errors are the first.
#[derive(Clone, Debug, Default)]
pub struct CodeProblems {
    /// Those with some problem.
    pub files: Vec<FileProblems>,
    /// How many errors there are.
    pub errors: usize,
    /// How many warnings.
    pub warnings: usize,
    /// How many other ones: hints and what is only to be known.
    pub notes: usize,
    /// Grows whenever it is another.
    pub version: usize,
}

/// What the servers have said last of each file, open or not. A server says a thing only once, so it waits
/// here for the file to be opened.
#[derive(Default)]
pub(crate) struct Known {
    /// By the folder and the path from it, and then by the server.
    files: HashMap<(PathBuf, String), BTreeMap<u64, FileDiagnostics>>,
}

impl Known {
    /// Takes the place of what the same server has said of the same file. Returns whether that was
    /// something else: servers repeat themselves with each letter.
    pub fn keep(&mut self, told: FileDiagnostics) -> bool {
        let file = (told.cwd.clone(), told.path.clone());
        let servers = self.files.entry(file).or_default();
        let known = servers.get(&told.server).map(|it| &it.items);
        let is_same = match known {
            Some(known) => *known == told.items,
            None => told.items.is_empty(),
        };
        servers.insert(told.server, told);
        servers.retain(|_, it| !it.items.is_empty());
        if servers.is_empty() {
            self.files.retain(|_, servers| !servers.is_empty());
        }
        !is_same
    }

    /// Of one file, a list by each server.
    pub fn of_file(&self, cwd: &Path, path: &str) -> Vec<FileDiagnostics> {
        let file = (cwd.to_path_buf(), path.to_string());
        let servers = self.files.get(&file).into_iter();
        servers.flat_map(BTreeMap::values).cloned().collect()
    }

    /// The problems of a folder, the list before was the `version`.
    pub fn problems(&self, cwd: &Path, version: usize) -> CodeProblems {
        let mut problems = CodeProblems {
            version: version + 1,
            ..CodeProblems::default()
        };
        let files = self.files.iter().filter(|((of, _), _)| of == cwd);
        for ((_, path), servers) in files {
            let lists = servers.values().map(|it| &it.items);
            let mut items: Vec<_> = lists.flat_map(CodeProblem::of).collect();
            items.sort_by_key(|it| (it.severity, it.range.start));
            for item in &items {
                match item.severity {
                    Severity::Error => problems.errors += 1,
                    Severity::Warning => problems.warnings += 1,
                    Severity::Info | Severity::Hint => problems.notes += 1,
                }
            }
            let path = path.clone();
            problems.files.push(FileProblems { path, items });
        }
        problems.files.sort_by(|a, b| {
            let worst = |it: &FileProblems| it.items.first().map(|it| it.severity);
            (worst(a), &a.path).cmp(&(worst(b), &b.path))
        });
        problems
    }
}

//! What the language servers know of the code, as the views read it.

use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;

use domain::CodeDiagnostic;
use search::FileMatches;

/// One error, warning or note, in the memory of the list that the server has sent.
#[derive(Clone, Debug)]
pub struct CodeProblem {
    all: Arc<[CodeDiagnostic]>,
    index: usize,
}

impl CodeProblem {
    pub(crate) fn of(all: &Arc<[CodeDiagnostic]>) -> impl Iterator<Item = Self> {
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

/// The worst is the first.
#[derive(Clone, Debug)]
pub struct FileProblems {
    /// As in [`domain::FileDiagnostics::path`].
    pub path: String,
    pub items: Vec<CodeProblem>,
}

/// What is wrong in the code of one folder. The files with errors are the first.
#[derive(Clone, Debug, Default)]
pub struct CodeProblems {
    pub files: Vec<FileProblems>,
    pub errors: usize,
    pub warnings: usize,
    /// The other ones: hints and what is only to be known.
    pub notes: usize,
    /// Grows whenever it is another.
    pub version: usize,
}

/// The list in the sidebar.
#[derive(Default)]
pub struct Places {
    /// The folder of the document that was asked about.
    pub(crate) cwd: PathBuf,
    /// What they are, such as "References to open". Empty before the first list.
    pub title: String,
    pub files: Vec<FileMatches>,
    pub count: usize,
    /// There are more of them.
    pub has_more: bool,
    pub is_loading: bool,
    pub error: Option<String>,
    /// Grows whenever `files` is another.
    pub version: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolsOf {
    File,
    /// By the servers of the open file.
    Project,
}

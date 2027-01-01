use std::io;
use std::path::PathBuf;
use std::sync::Arc;

/// Why the pages are not as it was asked for.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// No template has this id.
    #[error("The page {0} does not exist")]
    NoPage(String),
    /// No template is in this folder.
    #[error("The folder {0} does not exist")]
    NoFolder(String),
    /// No project of the workspace has this name, or it is put away.
    #[error("There is no project {0}")]
    NoProject(String),
    /// The name of a page of a project has to say which one.
    #[error("{0} names no project, as projects/<project>/<page>.mdx does")]
    WhichProject(String),
    /// The workspace of the project was removed.
    #[error("The workspace of the project does not exist")]
    NoWorkspace,
    /// The file of a template cannot be read.
    #[error("The page {id} cannot be read")]
    PageNotRead {
        /// That of the page.
        id: String,
        /// Why.
        source: Arc<io::Error>,
    },
    /// The files in a folder cannot be listed.
    #[error("The folder of pages {} could not be read", .folder.display())]
    FolderNotRead {
        /// Which one.
        folder: PathBuf,
        /// Why.
        source: Arc<io::Error>,
    },
    /// The system does not tell of changes.
    #[error("Changes of the files of pages will be seen only after a restart")]
    NotWatched(#[source] Arc<io::Error>),
    /// One of the pages that Aigent brings is not there.
    #[error("The default page {name} could not be written")]
    NotWritten {
        /// That of its file.
        name: &'static str,
        /// Why.
        source: Arc<io::Error>,
    },
    /// Whether the pages that Aigent brings were written once cannot be read or kept.
    #[error("It is not known whether the default pages were written")]
    NotKnown(#[source] db::Error),
    /// The system gave no thread to look after the files.
    #[error("The pages cannot be used")]
    NoThread(#[source] Arc<io::Error>),
    /// The records or their schemas have a problem.
    #[error(transparent)]
    Record(#[from] record::Error),
    /// Whose the page is cannot be found out.
    #[error(transparent)]
    Project(#[from] project::Error),
    /// Whose the page is cannot be found out.
    #[error(transparent)]
    Workspace(#[from] workspace::Error),
}

impl Error {
    /// Whether both say the same to the user, so that one is no news after the other.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.to_string() == other.to_string()
            && loadable::causes(self) == loadable::causes(other)
    }
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        match self {
            Self::Record(error) => error.is_refusal(),
            Self::Project(error) => error.is_refusal(),
            Self::Workspace(error) => error.is_refusal(),
            _ => false,
        }
    }
}

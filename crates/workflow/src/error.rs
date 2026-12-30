use std::error::Error as _;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use workspace::WorkspaceId;

use crate::{Problem, RunId, WorkflowId};

/// Why a workflow or its run is not as it was asked for.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// There is none with this id, or its workspace is gone.
    #[error("The workflow {0} does not exist")]
    NoWorkflow(WorkflowId),
    /// There is none with this id, or its workspace is gone.
    #[error("The run {0} does not exist")]
    NoRun(RunId),
    /// Whose the workflow should be is gone.
    #[error("The workspace {0} does not exist")]
    NoWorkspace(WorkspaceId),
    /// A step is of a kind that nobody can carry out.
    #[error("The brick {0} does not exist")]
    NoBrick(String),
    /// A step names a schema that cannot be used.
    #[error("The schema {0} does not exist")]
    NoSchema(String),
    /// The folder where the workflow should run is gone.
    #[error("The folder {} does not exist", .0.display())]
    NoFolder(PathBuf),
    /// All that is wrong with the workflow.
    #[error("The workflow cannot run. {}", in_words(.0))]
    CannotRun(Vec<Problem>),
    /// What the workflow is given at the start is not what it takes.
    #[error("{0}")]
    WrongInput(String),
    /// The step that is tried is not written well.
    #[error("{0}")]
    WrongStep(String),
    /// The workflow runs over one project only.
    #[error("The workflow belongs to another project")]
    OfAnotherProject,
    /// The project is not of the workspace of the workflow.
    #[error("The project belongs to another workspace")]
    OfAnotherWorkspace,
    /// The worktree is not a place of the project.
    #[error("The worktree belongs to another project")]
    WorktreeOfAnother,
    /// The project was put away.
    #[error("The project is archived")]
    Archived,
    /// The workflow was changed since the user has seen its price.
    #[error("The workflow can cost {0:.2} USD by now, which nobody has agreed to")]
    Dearer(f64),
    /// A workflow runs once at a time in a project.
    #[error("The workflow is running already")]
    Running,
    /// The application would not wait for it.
    #[error("Aigent is ending")]
    Ending,
    /// There is nothing to stop.
    #[error("The run has already ended")]
    Ended,
    /// One that goes on cannot be put away.
    #[error("The run has not ended yet")]
    NotEnded,
    /// Only what costs nothing is tried.
    #[error("A step of {0} costs money, start the workflow to try it")]
    Paid(String),
    /// There is no input to try the step with.
    #[error("No run of this workflow has got to this step yet")]
    NeverRun,
    /// It was right when it was saved, a newer version of the application can think otherwise.
    #[error("The workflow {name} cannot be read")]
    NotRead {
        /// That of the workflow.
        name: String,
        /// Why.
        source: Arc<serde_json::Error>,
    },
    /// The workflow cannot be made a text, a fault of ours.
    #[error("The workflow could not be written down")]
    NotWritten(#[source] Arc<serde_json::Error>),
    /// The folder with the files of the run cannot be made.
    #[error("The folder of the run could not be made")]
    NoRunFolder(#[source] Arc<io::Error>),
    /// The system gave no thread.
    #[error("The run could not begin")]
    NotBegun(#[source] Arc<io::Error>),
    /// The file of a step cannot be read.
    #[error("What the step has said cannot be read")]
    NotHeard(#[source] Arc<io::Error>),
    /// The schemas cannot be read.
    #[error(transparent)]
    Record(#[from] record::Error),
    /// The project cannot be found.
    #[error(transparent)]
    Project(#[from] project::Error),
    /// The worktree cannot be found.
    #[error(transparent)]
    Worktree(#[from] worktree::Error),
    /// The workspace cannot be found.
    #[error(transparent)]
    Workspace(#[from] workspace::Error),
    /// The workflows cannot be read or written.
    #[error(transparent)]
    Database(#[from] db::Error),
}

fn in_words(problems: &[Problem]) -> String {
    let problems = problems.iter().map(ToString::to_string);
    problems.collect::<Vec<_>>().join("; ")
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        match self {
            Self::Record(error) => error.is_refusal(),
            Self::Project(error) => error.is_refusal(),
            Self::Worktree(error) => error.is_refusal(),
            Self::Workspace(error) => error.is_refusal(),
            Self::Database(_) => false,
            // What has a cause is a fault, the rest are rules.
            error => error.source().is_none(),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

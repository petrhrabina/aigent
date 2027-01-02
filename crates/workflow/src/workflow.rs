//! Workflows. One is data: steps, each a brick with its settings, joined by the JSON Schemas of what
//! they take and give. An [`Engine`] checks it when it is made, runs it and says how it goes.
//! [`LocalEngine`] does so on threads of this process, and writes each step down as soon as it ends. How a
//! workflow is written is in `docs/products/workflows.md`.
//!
//! [`Workflows`] has those of the workspace in sight, their runs as they go on, and each [`Draft`] that is
//! being written.
//!
//! Prompts, answers and what is fetched are in the files of the runs and in the database, never in the
//! log of the application.

#![recursion_limit = "256"]
#![deny(missing_docs)]

mod agent;
mod brick;
mod check;
mod checker;
mod definition;
mod draft;
mod drafts;
mod engine;
mod error;
mod fetch;
mod given;
mod local;
mod model;
mod pages;
mod run;
mod said;
mod shape;
mod shared;
mod state;
mod stop;
mod table;
mod words;

use std::sync::Arc;

use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;
use record::SchemaInfo;
use serde_json::Value;
use workspace::WorkspaceId;

pub use agent::ClaudeSource;
pub use checker::Checker;
pub use definition::{Definition, StepDefinition};
pub use draft::{Change, Draft, StepKey};
pub use engine::{Folders, LocalEngine, Setup, Variables};
pub use error::Error;
pub use given::has_page;
pub use model::{
    Agent, BrickInfo, BusyRun, Call, Joint, NewRun, Problem, Run, RunId, State,
    Step, StepRun, Tokens, Tool, ToolCall, Trial, Workflow, WorkflowId,
};
pub use shape::PAGE;
pub use state::{Event, Workflows};

/// What an engine says by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// A run of this workspace has another state. It comes with each step and message, so it can come many
    /// times in a second.
    Run {
        /// That of the run.
        workspace: WorkspaceId,
    },
    /// A run is over, in whatever way. It comes once, after all else of the run.
    Ended {
        /// That of the run.
        workspace: WorkspaceId,
        /// Which one.
        run: RunId,
    },
}

/// Keeps workflows and carries them out. Its calls wait for the disk, so they belong to a background
/// thread, but for those that say otherwise.
pub trait Engine: Send + Sync {
    /// The news from now on.
    fn changed(&self) -> UnboundedReceiver<News>;

    /// What steps are made of. It does not wait.
    fn bricks(&self) -> Vec<BrickInfo>;

    /// What steps can take and give, by the files of now.
    ///
    /// # Errors
    ///
    /// Fails when the folder of the schemas cannot be read.
    fn schemas(&self) -> Result<Vec<SchemaInfo>, Error>;

    /// The workflows of the workspace.
    ///
    /// # Errors
    ///
    /// Fails when they cannot be read. One that cannot be is a problem of the listing.
    fn workflows(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Listing<Arc<Workflow>, Error>, Error>;

    /// The workflow as it was written.
    ///
    /// # Errors
    ///
    /// [`Error::NoWorkflow`] when there is none.
    fn definition(&self, workflow: &WorkflowId) -> Result<Value, Error>;

    /// All that is wrong with a definition of this workspace.
    ///
    /// # Errors
    ///
    /// Fails when the check could not be made. What is wrong with the definition is no error.
    fn check(
        &self,
        workspace: &WorkspaceId,
        definition: &Value,
    ) -> Result<Vec<Problem>, Error>;

    /// For each step, which of the others it can take its input from besides those it takes from already.
    /// Empty for a definition that cannot be read. It does not wait.
    fn joints(&self, definition: &Value) -> Vec<Joint>;

    /// Keeps a workflow, a new one or in place of `workflow`. A run that goes on is not changed by it.
    ///
    /// # Errors
    ///
    /// [`Error::CannotRun`] with all that is wrong with it, [`Error::NoWorkflow`] or
    /// [`Error::NoWorkspace`] when it has no place.
    fn save(
        &self,
        workspace: &WorkspaceId,
        workflow: Option<&WorkflowId>,
        definition: &Value,
    ) -> Result<WorkflowId, Error>;

    /// Forgets a workflow. Its runs stay.
    ///
    /// # Errors
    ///
    /// [`Error::NoWorkflow`] when there is none.
    fn remove(&self, workflow: &WorkflowId) -> Result<(), Error>;

    /// Carries out one step that is not saved, for its editor. Only one that costs nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Paid`] when it could cost something, and what is wrong with the step or its input. A step
    /// that fails is a [`Trial`] too.
    fn try_step(
        &self,
        workspace: &WorkspaceId,
        step: &Value,
        input: Option<&Value>,
    ) -> Result<Trial, Error>;

    /// The runs of the workspace, the newest first, the archived ones too. They have no outputs.
    ///
    /// # Errors
    ///
    /// Fails when they cannot be read. One that cannot be is a problem of the listing.
    fn runs(&self, workspace: &WorkspaceId) -> Result<Listing<Run, Error>, Error>;

    /// A run with its outputs, and with what the agents did.
    ///
    /// # Errors
    ///
    /// [`Error::NoRun`] when there is none.
    fn run(&self, run: &RunId) -> Result<Run, Error>;

    /// The runs that would end with this process, of all workspaces. It does not wait.
    fn busy(&self) -> Vec<BusyRun>;

    /// Starts a run and waits only for the pages that it is given. A workflow runs only once at a time in a
    /// folder, so a second click does not pay for it again.
    ///
    /// # Errors
    ///
    /// Why it may not run: [`Error::Running`], [`Error::Dearer`], [`Error::WrongInput`], [`Error::WrongPage`],
    /// [`Error::CannotRun`] and others.
    fn start(&self, new: &NewRun) -> Result<RunId, Error>;

    /// Asks a run to stop and does not wait: what a step has cost is known a while after.
    ///
    /// # Errors
    ///
    /// [`Error::Ended`] when it is over already, [`Error::NoRun`] when there is none.
    fn stop(&self, run: &RunId) -> Result<(), Error>;

    /// Puts away a run that has ended.
    ///
    /// # Errors
    ///
    /// [`Error::NotEnded`] when it goes on, [`Error::NoRun`] when there is none.
    fn archive(&self, run: &RunId) -> Result<(), Error>;

    /// The workspace is being removed, so its runs are stopped.
    fn forget(&self, workspace: &WorkspaceId);

    /// The application ends. Stops all runs and waits for them, not for long.
    fn end(&self);
}

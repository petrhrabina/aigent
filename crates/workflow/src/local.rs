//! What the window asks of the engine of this process.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;
use record::{Owner, SchemaInfo};
use serde_json::Value;
use transcript::{ItemContent, Reader};
use workspace::WorkspaceId;
use worktree::Tenant;

use crate::words::{self, read};
use crate::{
    BrickInfo, BusyRun, Engine, Error, Joint, LocalEngine, NewRun, News, Problem,
    Run, RunId, Trial, Workflow, WorkflowId,
};

/// How long the end of the application waits for the runs. Claude tells in it what they have cost.
const TO_END: Duration = Duration::from_secs(6);

impl Tenant for LocalEngine {
    fn objection(&self, cwd: &Path) -> Option<String> {
        let runs = self.busy_runs();
        let mut runs = runs.iter();
        let run = runs.find(|it| {
            let worktree = it.worktree.as_ref();
            worktree.is_some_and(|it| Path::new(it.as_str()) == cwd)
        });
        run.map(|it| format!("The workflow {} runs in it, stop it first", it.name))
    }

    fn leave(&self, _: &Path) -> bool {
        false
    }
}

impl LocalEngine {
    /// The folder for a run in the project: its worktree, or the main one of the workspace.
    fn folder_of(
        &self,
        workspace: &WorkspaceId,
        new: &NewRun,
    ) -> Result<PathBuf, Error> {
        let main = self.workspaces.find(workspace)?.cwd;
        let project = self.projects.find(&new.project)?;
        if project.main != main {
            return Err(Error::OfAnotherWorkspace);
        }
        if project.archived {
            return Err(Error::Archived);
        }
        let Some(id) = &new.worktree else {
            return Ok(main);
        };
        let found = self.worktrees.find(&main, id)?;
        if found.project != Some(project.id) {
            return Err(Error::WorktreeOfAnother);
        }
        Ok(found.cwd)
    }
}

impl Engine for LocalEngine {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.shared.changed.subscribe()
    }

    fn bricks(&self) -> Vec<BrickInfo> {
        self.shared.bricks.infos()
    }

    fn schemas(&self) -> Result<Vec<SchemaInfo>, Error> {
        self.load_schemas()?;
        Ok(self.shared.records.known_schemas())
    }

    fn workflows(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Listing<Arc<Workflow>, Error>, Error> {
        let mut listing = Listing::default();
        let schemas = self.schemas()?;
        for row in self.shared.table.workflows(workspace)? {
            match read(&row.name, &row.definition) {
                Ok(it) => {
                    let mut workflow = words::workflow(row.id, &it);
                    workflow.project = row.owner.project;
                    let input = workflow.input.as_ref().map(|it| &it.name);
                    let known = schemas.iter().find(|it| Some(&it.name) == input);
                    // Without its schema the check says so, and the run does not begin.
                    workflow.input = known.cloned().or(workflow.input);
                    listing.items.push(Arc::new(workflow));
                }
                Err(problem) => listing.problems.push(problem),
            }
        }
        Ok(listing)
    }

    fn definition(&self, workflow: &WorkflowId) -> Result<Value, Error> {
        Ok(self.shared.table.workflow(workflow)?.definition)
    }

    fn check(
        &self,
        owner: &Owner,
        definition: &Value,
    ) -> Result<Vec<Problem>, Error> {
        Ok(self.checked(definition, owner)?.err().unwrap_or_default())
    }

    fn joints(&self, definition: &Value) -> Vec<Joint> {
        self.joints_of(definition)
    }

    fn save(
        &self,
        owner: &Owner,
        workflow: Option<&WorkflowId>,
        definition: &Value,
    ) -> Result<WorkflowId, Error> {
        self.keep(workflow, owner, definition)
    }

    fn remove(&self, workflow: &WorkflowId) -> Result<(), Error> {
        self.shared.table.remove_workflow(workflow)
    }

    fn try_step(
        &self,
        owner: &Owner,
        step: &Value,
        input: Option<&Value>,
    ) -> Result<Trial, Error> {
        let cwd = self.workspaces.find(&owner.workspace)?.cwd;
        self.carry_out(step, owner, &cwd, input.cloned())
    }

    fn runs(&self, workspace: &WorkspaceId) -> Result<Listing<Run, Error>, Error> {
        let mut listing = Listing::default();
        for row in self.shared.table.runs(workspace)? {
            match read(&row.name, &row.definition) {
                Ok(definition) => listing.items.push(words::run(row, &definition)),
                Err(problem) => listing.problems.push(problem),
            }
        }
        Ok(listing)
    }

    fn run(&self, id: &RunId) -> Result<Run, Error> {
        let row = self.shared.table.run(id)?;
        let definition = read(&row.name, &row.definition)?;
        let input = row.input.clone();
        let mut run = words::run(row, &definition);
        run.input = input;
        for (step, of_step) in run.steps.iter_mut().zip(&definition.steps) {
            let end = step.end();
            let Some(call) = step.calls.first_mut() else {
                continue;
            };
            let messages = self.said(id, &of_step.id)?;
            call.tokens = words::tokens(&messages);
            let reader = Reader::stored(&messages);
            let mut items = reader.items().iter();
            call.prompt = items.find_map(|item| match &item.content {
                ItemContent::User(text) => Some(text.clone()),
                _ => None,
            });
            call.tools = words::tools(reader.items(), run.started, end);
        }
        Ok(run)
    }

    fn busy(&self) -> Vec<BusyRun> {
        self.busy_runs()
    }

    fn start(&self, new: &NewRun) -> Result<RunId, Error> {
        let workflow = self.shared.table.workflow(&new.workflow)?;
        let cwd = self.folder_of(&workflow.owner.workspace, new)?;
        self.begin(new, cwd)
    }

    fn stop(&self, run: &RunId) -> Result<(), Error> {
        self.ask_to_stop(run)
    }

    fn archive(&self, run: &RunId) -> Result<(), Error> {
        self.shared.table.archive_run(run)
    }

    fn forget(&self, workspace: &WorkspaceId) {
        self.stop_all(workspace);
    }

    fn end(&self) {
        self.end_within(TO_END);
    }
}

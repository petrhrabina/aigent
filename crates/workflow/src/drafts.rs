//! The workflows that are being written: how they are read, checked, tried and saved.

use std::time::Duration;

use diagnostics::{Call, SLOW, note};
use gpui_kit::{AppContext, Context, Task};
use loadable::Loadable;
use project::ProjectId;
use record::Owner;
use serde_json::{Value, json};
use workspace::WorkspaceId;

use crate::draft::{Change, Draft, StepKey, empty, input_from};
use crate::state::{Event, PATIENCE, Workflows, told, update};
use crate::{Error, State, WorkflowId};

/// The pause after a change before the workflow is checked.
const CHECK_DELAY: Duration = Duration::from_millis(400);

/// In how many of the last runs an input is looked for.
const TRIED: usize = 5;

fn owner_of(draft: &Draft) -> Owner {
    Owner {
        workspace: draft.workspace.clone(),
        project: draft.project.clone(),
    }
}

impl Workflows {
    // What there is

    /// The draft with this number.
    #[must_use]
    pub fn draft(&self, number: u32) -> Option<&Draft> {
        self.drafts.0.get(&number)
    }

    /// All of them.
    pub fn drafts(&self) -> impl Iterator<Item = &Draft> {
        self.drafts.0.values()
    }

    /// The number of the draft of this workflow, when it is open.
    #[must_use]
    pub fn draft_of(&self, workflow: &WorkflowId) -> Option<u32> {
        let mut drafts = self.drafts.0.iter();
        let found = drafts.find(|(_, it)| it.workflow.as_ref() == Some(workflow));
        found.map(|(number, _)| *number)
    }

    /// The JSON Schema of this name.
    #[must_use]
    pub fn find_schema(&self, name: &str) -> Option<&Value> {
        let mut schemas = self.schemas.items().iter();
        schemas.find(|it| it.name == name).map(|it| &it.schema)
    }

    // Opening

    /// Begins a new workflow. The answer is the number of the draft.
    pub fn begin(&mut self, workspace: WorkspaceId, cx: &mut Context<Self>) -> u32 {
        note("new workflow", "");
        let mut draft = Draft::new(workspace, None, None);
        draft.begin(empty());
        self.add(draft, cx)
    }

    /// Opens a workflow to be changed. The answer is the number of the draft.
    pub fn edit(
        &mut self,
        workspace: WorkspaceId,
        workflow: WorkflowId,
        cx: &mut Context<Self>,
    ) -> u32 {
        note("edit workflow", &workflow);
        let project = self.project_of(&workflow);
        let draft = Draft::new(workspace, Some(workflow.clone()), project);
        let number = self.add(draft, cx);
        self.load(number, workflow, |definition| definition, cx);
        number
    }

    /// Opens a new workflow that begins as this one. The answer is the number of the draft.
    pub fn copy(
        &mut self,
        workspace: WorkspaceId,
        workflow: WorkflowId,
        cx: &mut Context<Self>,
    ) -> u32 {
        note("copy workflow", &workflow);
        let project = self.project_of(&workflow);
        let number = self.add(Draft::new(workspace, None, project), cx);
        let copy = |mut definition: Value| {
            let name = definition["name"].as_str().unwrap_or_default();
            definition["name"] = json!(format!("{name} copy"));
            definition
        };
        self.load(number, workflow, copy, cx);
        number
    }

    /// Forgets a draft, with all that is only in it.
    pub fn close_draft(&mut self, number: u32, cx: &mut Context<Self>) {
        self.drafts.0.remove(&number);
        cx.notify();
    }

    /// Forgets all of them.
    pub fn close_drafts(&mut self, cx: &mut Context<Self>) {
        self.drafts.0.clear();
        cx.notify();
    }

    fn project_of(&self, workflow: &WorkflowId) -> Option<ProjectId> {
        self.find(workflow).and_then(|it| it.project.clone())
    }

    fn add(&mut self, draft: Draft, cx: &mut Context<Self>) -> u32 {
        let last = self.drafts.0.keys().max();
        let number = last.map_or(0, |last| last + 1);
        self.drafts.0.insert(number, draft);
        cx.notify();
        number
    }

    fn load(
        &mut self,
        number: u32,
        workflow: WorkflowId,
        change: impl FnOnce(Value) -> Value + 'static,
        cx: &mut Context<Self>,
    ) {
        let params = workflow.to_string();
        let reading = self.ask(false, "definition", params, cx, move |it| {
            it.definition(&workflow)
        });
        let loading = cx.spawn(async move |this, cx| {
            let read = reading.await.map(change);
            update(&this, cx, |this, cx| {
                if let Err(error) = &read {
                    let (what, error) = ("Cannot load: workflow", error.clone());
                    cx.emit(Event::Failed { what, error });
                }
                if let Some(draft) = this.drafts.0.get_mut(&number) {
                    match read {
                        Ok(definition) => draft.begin(definition),
                        Err(error) => draft.definition = Loadable::Failed(error),
                    }
                }
                this.check(number, cx);
            });
        });
        if let Some(draft) = self.drafts.0.get_mut(&number) {
            draft.loading = Some(loading);
        }
    }

    // Writing

    /// Changes a draft and checks it a while after. What is typed into a field is not noted, as in a file.
    pub fn write(&mut self, number: u32, change: Change, cx: &mut Context<Self>) {
        match &change {
            Change::AddStep(brick) => note("add step", brick),
            Change::RemoveStep(step) => note("remove step", format!("{step:?}")),
            Change::MoveStep { step, is_up } => {
                note("move step", format!("{step:?}, up: {is_up}"));
            }
            Change::Set(..) | Change::SetStep(..) => {}
        }
        let Some(draft) = self.drafts.0.get_mut(&number) else {
            return;
        };
        if draft.change(change) {
            self.check_after(number, Some(CHECK_DELAY), cx);
            cx.notify();
        }
    }

    /// What is written in a field cannot be put into the definition, such as JSON without its end. Until
    /// it can, which `None` says, the workflow is not saved: it would have something else than is seen.
    pub fn set_unusable(
        &mut self,
        number: u32,
        step: StepKey,
        field: &'static str,
        why: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.drafts.0.get_mut(&number) else {
            return;
        };
        if draft.set_unusable(step, field, why) {
            cx.notify();
        }
    }

    // Checking

    /// Says what is wrong with the draft by the schemas and the pages of now.
    pub fn check(&mut self, number: u32, cx: &mut Context<Self>) {
        self.check_after(number, None, cx);
    }

    fn check_after(
        &mut self,
        number: u32,
        pause: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine.clone();
        let Some(draft) = self.drafts.0.get_mut(&number) else {
            return;
        };
        let Some(definition) = draft.definition.ready().cloned() else {
            return;
        };
        let owner = owner_of(draft);
        // A new one takes the place of the last, whose answer would be old.
        draft.checking = Some(cx.spawn(async move |this, cx| {
            if let Some(pause) = pause {
                cx.background_executor().timer(pause).await;
            }
            let checking = cx.background_spawn(async move {
                Call {
                    is_quiet: true,
                    ..Call::new("workflow", "check", "")
                }
                .observe(|| {
                    let problems = engine.check(&owner, &definition)?;
                    Ok::<_, Error>((problems, engine.joints(&definition)))
                })
            });
            let checked = checking.await;
            update(&this, cx, |this, cx| match checked {
                Ok((problems, joints)) => {
                    if let Some(draft) = this.drafts.0.get_mut(&number) {
                        draft.problems = Some(problems);
                        draft.joints = joints;
                    }
                }
                Err(error) => {
                    let what = "The workflow cannot be checked";
                    cx.emit(Event::Failed { what, error });
                }
            });
        }));
    }

    /// Reads the schemas, when somebody writes a workflow.
    pub fn read_schemas(&mut self, cx: &mut Context<Self>) {
        if self.drafts.0.is_empty() {
            return;
        }
        let reading = self.ask(false, "schemas", String::new(), cx, |it| {
            it.schemas().map(Into::into)
        });
        self.reading_schemas = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| {
                this.schemas = told("schemas", "Cannot load: schemas", read, cx);
            });
        }));
    }

    // Saving

    /// Saves the draft. The answer is whether it is on the disk, `None` when there is nothing to save.
    pub fn save(
        &mut self,
        number: u32,
        cx: &mut Context<Self>,
    ) -> Option<Task<bool>> {
        let draft = self.drafts.0.get_mut(&number)?;
        let definition = draft.definition.ready()?.clone();
        if draft.is_saving {
            return None;
        }
        if let Some(why) = draft.first_unusable() {
            let (name, why) = (draft.name().to_string(), why.to_string());
            cx.emit(Event::Unusable { name, why });
            return Some(Task::ready(false));
        }
        draft.is_saving = true;
        let (owner, workflow) = (owner_of(draft), draft.workflow.clone());
        let (params, saved) = (format!("{workflow:?}"), definition.clone());
        let saving = self.change(
            "The workflow was not saved",
            "save_workflow",
            SLOW,
            params,
            move |engine| {
                let id = engine.save(&owner, workflow.as_ref(), &definition)?;
                Ok((id, None))
            },
            cx,
        );
        cx.notify();
        Some(cx.spawn(async move |this, cx| {
            let result = saving.await;
            let is_saved = result.is_ok();
            update(&this, cx, |this, _| {
                if let Some(draft) = this.drafts.0.get_mut(&number) {
                    draft.is_saving = false;
                    if let Ok(id) = result {
                        draft.workflow = Some(id);
                        draft.saved = saved;
                    }
                }
            });
            is_saved
        }))
    }

    // Trying

    /// Carries out one step that costs nothing. The input and the answer are private, so the log has only
    /// that it was tried.
    pub fn try_step(
        &mut self,
        number: u32,
        step: StepKey,
        input: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        note("try step", format!("{step:?}"));
        let engine = self.engine.clone();
        let Some(draft) = self.drafts.0.get_mut(&number) else {
            return;
        };
        let Some(tried) = draft.step(step).cloned() else {
            return;
        };
        let owner = owner_of(draft);
        let trying = cx.background_spawn(async move {
            let brick = tried["brick"].as_str().unwrap_or_default().to_string();
            Call {
                limit: PATIENCE,
                ..Call::new("workflow", "try_step", &brick)
            }
            .observe(|| engine.try_step(&owner, &tried, input.as_ref()))
        });
        draft.trial = Some((step, Loadable::Loading));
        draft.trying = Some(cx.spawn(async move |this, cx| {
            let tried = trying.await;
            update(&this, cx, |this, _| {
                if let Some(draft) = this.drafts.0.get_mut(&number)
                    && draft.trial.is_some()
                {
                    draft.trial = Some((step, tried.into()));
                }
            });
        }));
        cx.notify();
    }

    /// What the step would have taken from the last run of the workflow that has it.
    pub fn last_input(
        &mut self,
        number: u32,
        step: StepKey,
        cx: &mut Context<Self>,
    ) -> Task<Result<Value, Error>> {
        note("take the input from the last run", format!("{step:?}"));
        let found = self.draft(number).and_then(|draft| {
            let step = draft.step(step)?.clone();
            let schema = self.find_schema(step["input"].as_str()?)?.clone();
            let runs = self.runs.items().iter().filter(|it| {
                draft.workflow.as_ref() == Some(&it.workflow.id)
                    && it.state != State::Running
            });
            let runs: Vec<_> = runs.map(|it| it.id.clone()).take(TRIED).collect();
            Some((step, schema, runs))
        });
        self.ask(true, "last_input", String::new(), cx, move |engine| {
            let (step, schema, runs) = found.ok_or(Error::NeverRun)?;
            for id in runs {
                let run = engine.run(&id)?;
                if let Some(input) = input_from(&run, &step, &schema) {
                    return Ok(input);
                }
            }
            Err(Error::NeverRun)
        })
    }
}

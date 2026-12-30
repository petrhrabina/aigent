//! A workflow while it is being written: its JSON is changed in place, so what the window does not know
//! of stays as it is. How a workflow is written is in `docs/workflows.md`.

use std::collections::BTreeMap;

use gpui_kit::Task;
use loadable::Loadable;
use project::ProjectId;
use serde_json::{Map, Value, json};
use workspace::WorkspaceId;

use crate::definition::RUN;
use crate::{Error, Joint, Problem, Run, Trial, WorkflowId};

/// Which step it is while the editor is open, whatever its id and its place are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StepKey(pub(crate) u64);

/// One change of a workflow that is being written.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Sets a field of the workflow itself, `None` takes it out.
    Set(&'static str, Option<Value>),
    /// Sets a field of a step. A new id is put into the steps that take from it too.
    SetStep(StepKey, &'static str, Option<Value>),
    /// Adds a step of this brick to the end.
    AddStep(String),
    /// The steps that take from it do so no longer.
    RemoveStep(StepKey),
    /// Moves a step by one place.
    MoveStep {
        /// Which one.
        step: StepKey,
        /// Before the one above it, or after the one under it.
        is_up: bool,
    },
}

/// A workflow in the editor. It lives as long as its tab.
pub struct Draft {
    /// `None` until a new one is saved.
    pub workflow: Option<WorkflowId>,
    /// The only project it runs over.
    pub project: Option<ProjectId>,
    pub(crate) workspace: WorkspaceId,
    /// As it is written now, once it is read.
    pub definition: Loadable<Value, Error>,
    /// As it is in the database, or as the draft has begun.
    pub(crate) saved: Value,
    /// In the order of the steps.
    pub(crate) keys: Vec<StepKey>,
    next_key: u64,
    /// What is written in a field of a step and cannot be in the definition, by the field, with the
    /// reason. The definition has there what it had before.
    pub(crate) unusable: BTreeMap<(StepKey, &'static str), String>,
    /// All that is wrong with it, `None` until it was checked.
    pub problems: Option<Vec<Problem>>,
    /// From which others each step can take its input.
    pub joints: Vec<Joint>,
    /// The last step that was tried, and how it went.
    pub trial: Option<(StepKey, Loadable<Trial, Error>)>,
    /// It is being written to the disk.
    pub is_saving: bool,
    /// Grows with each change.
    pub(crate) revision: u64,
    /// Those under way. They end with the draft.
    pub(crate) loading: Option<Task<()>>,
    pub(crate) checking: Option<Task<()>>,
    pub(crate) trying: Option<Task<()>>,
}

/// The definition of a workflow that nobody has written anything into yet.
pub(crate) fn empty() -> Value {
    json!({ "name": "", "steps": [] })
}

/// The drafts by their numbers.
#[derive(Default)]
pub(crate) struct Drafts(pub(crate) BTreeMap<u32, Draft>);

impl Drafts {
    /// The workflow is gone, so its drafts are new ones.
    pub(crate) fn forget(&mut self, workflow: &WorkflowId) {
        for draft in self.0.values_mut() {
            if draft.workflow.as_ref() == Some(workflow) {
                draft.workflow = None;
                draft.saved = Value::Null;
            }
        }
    }
}

impl Draft {
    pub(crate) fn new(
        workspace: WorkspaceId,
        workflow: Option<WorkflowId>,
        project: Option<ProjectId>,
    ) -> Self {
        Self {
            workflow,
            project,
            workspace,
            definition: Loadable::Loading,
            saved: Value::Null,
            keys: Vec::new(),
            next_key: 0,
            unusable: BTreeMap::new(),
            problems: None,
            joints: Vec::new(),
            trial: None,
            is_saving: false,
            revision: 0,
            loading: None,
            checking: None,
            trying: None,
        }
    }

    /// Begins with a definition, which counts as saved: closing it loses nothing.
    pub(crate) fn begin(&mut self, definition: Value) {
        let count = definition["steps"].as_array().map_or(0, Vec::len);
        self.keys = (0..count).map(|_| self.new_key()).collect();
        self.saved = definition.clone();
        self.definition = Loadable::Ready(definition);
    }

    fn new_key(&mut self) -> StepKey {
        self.next_key += 1;
        StepKey(self.next_key)
    }

    /// The one on its tab.
    pub fn name(&self) -> &str {
        let definition = self.definition.ready();
        let name = definition.and_then(|it| it["name"].as_str());
        match name.map(str::trim) {
            Some(name) if !name.is_empty() => name,
            _ if self.workflow.is_none() => "New workflow",
            _ => "Workflow",
        }
    }

    /// Whether something is only here.
    #[must_use]
    pub fn is_unsaved(&self) -> bool {
        let definition = self.definition.ready();
        definition.is_some_and(|it| *it != self.saved) || !self.unusable.is_empty()
    }

    /// The steps in their order.
    pub fn steps(&self) -> impl Iterator<Item = (StepKey, &Value)> {
        let steps = self
            .definition
            .ready()
            .and_then(|it| it["steps"].as_array());
        let steps = steps.into_iter().flatten();
        self.keys.iter().copied().zip(steps)
    }

    /// The step as JSON, `None` when it was removed.
    #[must_use]
    pub fn step(&self, key: StepKey) -> Option<&Value> {
        self.steps().find(|(it, _)| *it == key).map(|(_, it)| it)
    }

    /// Why what is written in the field of the step is not in the definition.
    pub fn unusable(&self, step: StepKey, field: &'static str) -> Option<&str> {
        self.unusable.get(&(step, field)).map(String::as_str)
    }

    /// What is wrong with a step, or with the workflow itself: the field and why.
    pub fn problems_of(
        &self,
        step: Option<StepKey>,
    ) -> impl Iterator<Item = (&str, &str)> {
        let id = step.and_then(|step| self.step(step)).map(id_of);
        let problems = self.problems.iter().flatten();
        problems
            .filter(move |it| it.step.as_deref() == id)
            .map(|it| (it.field.as_str(), it.message.as_str()))
    }

    /// What cannot be saved, the first of it.
    pub(crate) fn first_unusable(&self) -> Option<&str> {
        self.unusable.values().next().map(String::as_str)
    }

    /// Returns whether it is another than before.
    pub(crate) fn set_unusable(
        &mut self,
        step: StepKey,
        field: &'static str,
        why: Option<&str>,
    ) -> bool {
        let before = match why.map(str::to_string) {
            Some(why) => self.unusable.insert((step, field), why),
            None => self.unusable.remove(&(step, field)),
        };
        let is_another = before.as_deref() != why;
        self.revision += u64::from(is_another);
        is_another
    }

    /// Grows with each change, so that who has asked about it knows that it is another.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn index_of(&self, step: StepKey) -> Option<usize> {
        self.keys.iter().position(|it| *it == step)
    }

    /// Makes the change. Returns whether there was something to change.
    pub(crate) fn change(&mut self, change: Change) -> bool {
        let is_changed = self.carry_out(change);
        self.revision += u64::from(is_changed);
        is_changed
    }

    fn carry_out(&mut self, change: Change) -> bool {
        match change {
            Change::Set(field, value) => {
                let Loadable::Ready(definition) = &mut self.definition else {
                    return false;
                };
                set(definition, field, value)
            }
            Change::SetStep(step, "id", Some(id)) => self.rename(step, &id),
            Change::SetStep(step, field, value) => {
                let index = self.index_of(step);
                let step = index.and_then(|it| self.steps_mut()?.get_mut(it));
                step.is_some_and(|step| set(step, field, value))
            }
            Change::AddStep(brick) => {
                let id = self.free_id(&brick);
                let key = self.new_key();
                let step = json!({ "id": id, "brick": brick, "settings": {}, "output": "" });
                let Some(steps) = self.steps_mut() else {
                    return false;
                };
                steps.push(step);
                self.keys.push(key);
                true
            }
            Change::RemoveStep(step) => self.remove(step),
            Change::MoveStep { step, is_up } => {
                let Some(from) = self.index_of(step) else {
                    return false;
                };
                let to = if is_up {
                    from.checked_sub(1)
                } else {
                    Some(from + 1).filter(|to| *to < self.keys.len())
                };
                let (Some(to), Some(steps)) = (to, self.steps_mut()) else {
                    return false;
                };
                steps.swap(from, to);
                self.keys.swap(from, to);
                true
            }
        }
    }

    fn steps_mut(&mut self) -> Option<&mut Vec<Value>> {
        match &mut self.definition {
            Loadable::Ready(definition) => definition["steps"].as_array_mut(),
            _ => None,
        }
    }

    /// An id that no step has, after its brick.
    fn free_id(&self, brick: &str) -> String {
        let is_free = |id: &String| self.steps().all(|(_, it)| id_of(it) != id);
        let numbered = (2_usize..).map(|number| format!("{brick}-{number}"));
        let mut ids = std::iter::once(brick.to_string()).chain(numbered);
        ids.find(is_free).unwrap_or_default()
    }

    /// An id that would not say which step it is stays out of the definition: the steps that take from
    /// this one would then point to another.
    fn rename(&mut self, step: StepKey, id: &Value) -> bool {
        let id = id.as_str().unwrap_or_default();
        let Some(before) = self.step(step).map(|it| id_of(it).to_string()) else {
            return false;
        };
        let is_taken = self.steps().any(|(key, it)| key != step && id_of(it) == id);
        let problem = match id {
            "" => Some("the step needs a name"),
            RUN => Some("run is the input of the whole run"),
            _ if is_taken => Some("another step has the same"),
            _ => None,
        };
        if let Some(problem) = problem {
            let known = self.unusable.insert((step, "id"), problem.to_string());
            return known.as_deref() != Some(problem);
        }
        let was_unusable = self.unusable.remove(&(step, "id")).is_some();
        if before == id {
            return was_unusable;
        }
        let index = self.index_of(step);
        for (number, step) in self.steps_mut().into_iter().flatten().enumerate() {
            if Some(number) == index {
                step["id"] = id.into();
            }
            let from = step.get_mut("from").and_then(Value::as_array_mut);
            for name in from.into_iter().flatten().filter(|it| **it == before) {
                *name = id.into();
            }
        }
        true
    }

    fn remove(&mut self, step: StepKey) -> bool {
        let Some(index) = self.index_of(step) else {
            return false;
        };
        let Some(steps) = self.steps_mut() else {
            return false;
        };
        let removed = steps.remove(index);
        for step in steps {
            let from = step.get_mut("from").and_then(Value::as_array_mut);
            if let Some(from) = from {
                from.retain(|it| *it != removed["id"]);
                if from.is_empty() {
                    set(step, "from", None);
                }
            }
        }
        self.keys.remove(index);
        self.unusable.retain(|(of, _), _| *of != step);
        if self.trial.as_ref().is_some_and(|(of, _)| *of == step) {
            self.trial = None;
        }
        true
    }
}

fn id_of(step: &Value) -> &str {
    step["id"].as_str().unwrap_or_default()
}

fn set(object: &mut Value, field: &str, value: Option<Value>) -> bool {
    let Some(fields) = object.as_object_mut() else {
        return false;
    };
    match value {
        Some(value) if fields.get(field) == Some(&value) => false,
        Some(value) => {
            fields.insert(field.to_string(), value);
            true
        }
        None => fields.remove(field).is_some(),
    }
}

/// What a step would have taken from a run, by the outputs of the steps that it takes from. `schema` is
/// that of its input. `None` when the run has none of it.
pub(crate) fn input_from(run: &Run, step: &Value, schema: &Value) -> Option<Value> {
    let from = step["from"].as_array().into_iter().flatten();
    let sources: Vec<_> = from
        .filter_map(|from| match from.as_str()? {
            RUN => run.input.as_ref(),
            id => {
                let mut steps = run.workflow.steps.iter().zip(&run.steps);
                let (_, step) = steps.find(|(it, _)| it.name == id)?;
                step.output.as_ref()
            }
        })
        .collect();
    let names = schema["properties"].as_object().into_iter().flatten();
    let fields = names.filter_map(|(name, _)| {
        let value = sources.iter().find_map(|it| it.get(name))?;
        Some((name.clone(), value.clone()))
    });
    let fields: Map<_, _> = fields.collect();
    (!fields.is_empty()).then_some(Value::Object(fields))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        let mut draft = Draft::new(WorkspaceId::new("a"), None, None);
        draft.begin(json!({ "name": "Test", "nobody": ["knows", 1], "steps": [
            { "id": "a", "brick": "fetch", "settings": { "url": "u", "odd": { "x": null } } },
            { "id": "b", "brick": "agent", "from": ["run", "a"], "strange": 5 },
            { "id": "c", "brick": "agent", "from": ["a"] },
        ] }));
        draft
    }

    fn ready(draft: &Draft) -> &Value {
        draft.definition.ready().unwrap()
    }

    #[test]
    fn a_change_leaves_all_the_rest_as_it_was() {
        let mut draft = draft();
        let before = ready(&draft).clone();
        let b = draft.keys[1];
        assert!(!draft.is_unsaved());
        assert!(draft.change(Change::SetStep(b, "output", Some(json!("note")))));
        assert!(draft.is_unsaved());
        assert!(!draft.change(Change::Set("name", Some(json!("Test")))));
        assert!(draft.change(Change::SetStep(b, "output", None)));
        assert_eq!(*ready(&draft), before);
        assert!(!draft.is_unsaved());
    }

    #[test]
    fn a_step_is_renamed_and_removed_in_those_that_take_from_it() {
        let mut draft = draft();
        let [a, b, c] = draft.keys[..] else { panic!() };
        let rename = |draft: &mut Draft, step, id: &str| {
            draft.change(Change::SetStep(step, "id", Some(json!(id))))
        };
        // On the way to another name it is for a while that of another step.
        assert!(rename(&mut draft, a, "b"));
        assert_eq!(draft.unusable(a, "id"), Some("another step has the same"));
        assert_eq!(ready(&draft)["steps"][2]["from"], json!(["a"]));
        assert!(draft.is_unsaved());
        assert!(rename(&mut draft, a, "b2"));
        assert_eq!(draft.unusable(a, "id"), None);
        assert_eq!(ready(&draft)["steps"][1]["from"], json!(["run", "b2"]));
        assert!(rename(&mut draft, a, ""));
        assert!(rename(&mut draft, a, "run"));

        assert!(draft.change(Change::RemoveStep(a)));
        assert_eq!(draft.unusable, BTreeMap::new());
        let steps = &ready(&draft)["steps"];
        assert_eq!(steps[0]["from"], json!(["run"]));
        assert_eq!(steps[1].get("from"), None);
        assert_eq!(draft.keys, [b, c]);
    }

    #[test]
    fn steps_are_added_with_a_free_name_and_moved_with_their_keys() {
        let mut draft = draft();
        for _ in 0..2 {
            assert!(draft.change(Change::AddStep("agent".into())));
        }
        let ids = |draft: &Draft| {
            let ids = draft.steps().map(|(_, it)| id_of(it).to_string());
            ids.collect::<Vec<_>>().join(" ")
        };
        assert_eq!(ids(&draft), "a b c agent agent-2");
        let last = draft.keys[4];
        let up = |step, is_up| Change::MoveStep { step, is_up };
        assert!(!draft.change(up(last, false)));
        assert!(draft.change(up(last, true)));
        assert_eq!(ids(&draft), "a b c agent-2 agent");
        assert_eq!(draft.keys[3], last);
        assert_eq!(id_of(draft.step(last).unwrap()), "agent-2");
        let first = draft.keys[0];
        assert!(!draft.change(up(first, true)));
    }
}

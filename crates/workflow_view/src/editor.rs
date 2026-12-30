//! The editor of a workflow: its name, what a run is given, and its steps, of which one is open at a time.
//! All that is written is in the draft of `AppState`, here are only the fields.

use std::collections::HashMap;

use app_state::{AppState, Loadable, StepKey, WorkflowChange, WorkflowDraft};
use domain::{BrickInfo, SchemaInfo, Step, Trial, Workflow, WorkflowId};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    form::{Field, v_form},
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    tag::Tag,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Div, Entity, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Task, TestSupportExt, Window, assets, div, px,
};
use serde_json::{Map, Value, json};
use ui::{code, dollars, failed, loading, message, section};

use crate::form::{FormChanged, SchemaForm};
use crate::graph::{Graph, graph};
use crate::menu::{Choice, choose};
use crate::parts::{Part, parts_of};

/// Of a longer answer only the beginning is shown, its parts are of the whole.
const SHOWN: usize = 20_000;

/// The input of the run itself, in `from` of a step.
const RUN: &str = "run";

pub struct WorkflowEditor {
    state: Entity<AppState>,
    /// The fields of the drafts that were shown, by their numbers.
    open: HashMap<u32, Fields>,
}

struct Fields {
    name: Entity<InputState>,
    description: Entity<InputState>,
    /// The step whose fields are in sight.
    step: Option<StepKey>,
    steps: HashMap<StepKey, StepFields>,
    /// How many steps there were, to open a new one.
    count: usize,
}

struct StepFields {
    id: Entity<InputState>,
    description: Entity<InputState>,
    settings: Entity<SchemaForm>,
    /// What the step is tried with, and by which schema.
    input: Option<(String, Entity<SchemaForm>)>,
    /// Fills it in from the last run.
    filling: Option<Task<()>>,
    /// Why it was not filled in.
    not_filled: Option<String>,
    /// The parts of this answer.
    parts: Option<(String, Vec<Part>)>,
}

/// The step that is drawn, with what its parts need.
struct Shown<'a> {
    number: u32,
    draft: &'a WorkflowDraft,
    key: StepKey,
    step: &'a Value,
    brick: &'a BrickInfo,
    schemas: &'a [SchemaInfo],
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}

/// `None` when nothing is written.
fn said(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| text.into())
}

/// The most that the step can cost, by its settings or else by what holds without them.
fn limit_of(step: &Value, brick: &BrickInfo) -> f64 {
    const FIELD: &str = "max_cost_usd";
    if !brick.is_paid {
        return 0.0;
    }
    let limit = step["settings"][FIELD].as_f64();
    let default = &brick.settings["properties"][FIELD]["default"];
    limit.or(default.as_f64()).unwrap_or(0.0)
}

fn brick_of<'a>(bricks: &'a [BrickInfo], step: &Value) -> Option<&'a BrickInfo> {
    let name = text(step, "brick");
    bricks.iter().find(|it| it.name == name)
}

impl WorkflowEditor {
    pub fn new(
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        Self {
            state,
            open: HashMap::new(),
        }
    }

    /// The fields of a draft that has just come in sight. A new one begins with its name.
    fn fields_of(
        number: u32,
        definition: &Value,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Fields {
        let name = Self::field(
            text(definition, "name"),
            "Name",
            move |text| WorkflowChange::Set("name", Some(text.into())),
            number,
            window,
            cx,
        );
        let description = Self::field(
            text(definition, "description"),
            "What it is for",
            move |text| WorkflowChange::Set("description", said(text)),
            number,
            window,
            cx,
        );
        // A new one begins with its name.
        if text(definition, "name").is_empty() {
            name.update(cx, |name, cx| name.focus(window, cx));
        }
        Fields {
            name,
            description,
            step: None,
            steps: HashMap::new(),
            count,
        }
    }

    /// Makes the fields of what is in sight and forgets those of closed drafts.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        self.open
            .retain(|number, _| state.read(cx).draft(*number).is_some());
        let Some((number, definition)) = ({
            let draft = state.read(cx).active_draft();
            draft.and_then(|(number, draft)| {
                Some((number, draft.definition.ready()?.clone()))
            })
        }) else {
            return;
        };
        self.open.entry(number).or_insert_with(|| {
            let count = state.read(cx).draft(number);
            let count = count.map_or(0, |it| it.steps().count());
            Self::fields_of(number, &definition, count, window, cx)
        });

        let Some(draft) = state.read(cx).draft(number) else {
            return;
        };
        let keys: Vec<_> = draft.steps().map(|(key, _)| key).collect();
        let Some(fields) = self.open.get_mut(&number) else {
            return;
        };
        // One that was just added is what the user goes on with.
        if keys.len() > fields.count {
            fields.step = keys.last().copied();
        }
        fields.count = keys.len();
        fields.steps.retain(|key, _| keys.contains(key));
        fields.step = fields.step.filter(|it| keys.contains(it));
        if let Some(step) = fields.step {
            self.follow_step(number, step, window, cx);
        }
    }

    /// The fields of the open step, its problems and what it can be tried with.
    fn follow_step(
        &mut self,
        number: u32,
        key: StepKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state.read(cx);
        let Some(draft) = state.draft(number) else {
            return;
        };
        let Some(step) = draft.step(key).cloned() else {
            return;
        };
        let mut bricks = state.bricks.items().iter();
        let brick = bricks.find(|it| it.name == text(&step, "brick")).cloned();
        let Some(brick) = brick else {
            return;
        };
        let problems = draft.problems_of(Some(key)).filter_map(|(field, why)| {
            let place = field.strip_prefix("settings")?;
            let place = place.strip_prefix('/').unwrap_or(place);
            Some((place.to_string(), why.to_string()))
        });
        let problems: Vec<_> = problems.collect();
        let input = step["input"].as_str().filter(|_| !brick.is_paid);
        let input = input.and_then(|name| {
            Some((name.to_string(), state.find_schema(name)?.clone()))
        });
        let answer = match &draft.trial {
            Some((of, Loadable::Ready(trial))) if *of == key => {
                trial.content.clone()
            }
            _ => None,
        };

        let is_known = |this: &Self| {
            this.open
                .get(&number)
                .is_some_and(|it| it.steps.contains_key(&key))
        };
        if !is_known(self) {
            let made = Self::step_fields(number, key, &step, &brick, window, cx);
            if let Some(fields) = self.open.get_mut(&number) {
                fields.steps.insert(key, made);
            }
        }
        let fields = self.open.get_mut(&number);
        let Some(fields) = fields.and_then(|it| it.steps.get_mut(&key)) else {
            return;
        };
        fields
            .settings
            .update(cx, |form, cx| form.set_problems(problems, cx));
        let is_same = match (&fields.input, &input) {
            (Some((name, form)), Some((wanted, schema))) => {
                name == wanted && form.read(cx).schema() == schema
            }
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            fields.not_filled = None;
            fields.input = input.map(|(name, schema)| {
                let form =
                    cx.new(|cx| SchemaForm::new("input", &schema, None, window, cx));
                (name, form)
            });
        }
        let known = fields.parts.as_ref().map(|(answer, _)| answer);
        if known != answer.as_ref() {
            fields.parts = answer.map(|answer| {
                // One that is no JSON has no parts, only a regex finds something in it.
                let parts = serde_json::from_str(&answer);
                let parts = parts.map_or_else(|_| vec![], |it| parts_of(&it));
                (answer, parts)
            });
        }
    }

    /// A field whose text goes to the draft with each letter.
    fn field(
        text: &str,
        hint: &'static str,
        change: impl Fn(&str) -> WorkflowChange + 'static,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(text.to_string())
        });
        cx.subscribe(&field, move |this, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let change = change(&field.read(cx).value());
                this.change(number, change, cx);
            }
        })
        .detach();
        field
    }

    fn step_fields(
        number: u32,
        key: StepKey,
        step: &Value,
        brick: &BrickInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StepFields {
        let id = Self::field(
            text(step, "id"),
            "Small letters, digits, _ and -",
            move |text| WorkflowChange::SetStep(key, "id", Some(text.into())),
            number,
            window,
            cx,
        );
        let description = Self::field(
            text(step, "description"),
            "What it does",
            move |text| WorkflowChange::SetStep(key, "description", said(text)),
            number,
            window,
            cx,
        );
        let settings = cx.new(|cx| {
            let given = step.get("settings");
            SchemaForm::new("settings", &brick.settings, given, window, cx)
        });
        cx.subscribe(&settings, move |this, form, _: &FormChanged, cx| {
            let form = form.read(cx);
            let (value, why) = (form.value(cx), form.unusable(cx));
            this.state.update(cx, |state, cx| {
                state.set_unusable(number, key, "settings", why.as_deref(), cx);
            });
            let change = WorkflowChange::SetStep(key, "settings", value);
            this.change(number, change, cx);
        })
        .detach();
        StepFields {
            id,
            description,
            settings,
            input: None,
            filling: None,
            not_filled: None,
            parts: None,
        }
    }

    fn change(&self, number: u32, change: WorkflowChange, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.change_workflow(number, change, cx));
    }

    /// What does this change.
    fn act(
        &self,
        number: u32,
        change: WorkflowChange,
    ) -> impl Fn(&mut Window, &mut App) + 'static + use<> {
        let state = self.state.clone();
        move |_, cx| {
            state.update(cx, |state, cx| {
                state.change_workflow(number, change.clone(), cx);
            });
        }
    }

    fn header(
        &self,
        draft: &WorkflowDraft,
        most: f64,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_unsaved = draft.is_unsaved();
        let (saving, starting) = (self.state.clone(), self.state.clone());
        let workflow = draft.workflow.clone();
        let can_start = workflow.is_some() && !is_unsaved;
        h_flex()
            .w_full()
            .justify_between()
            .gap_4()
            .child(
                h_flex()
                    .min_w_0()
                    .gap_3()
                    .child(
                        div()
                            .text_2xl()
                            .font_semibold()
                            .truncate()
                            .child(draft.name().to_string()),
                    )
                    .when(is_unsaved, |this| {
                        this.child(
                            Tag::warning().outline().small().child("Not saved"),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .child(message(price(most), cx))
                    .child(
                        Button::new("start-draft")
                            .small()
                            .icon(assets::IconName::Play)
                            .label("Start…")
                            .disabled(!can_start)
                            .tooltip(if can_start {
                                "Say with what it starts, and see what it can cost"
                            } else {
                                "Save it first"
                            })
                            .on_click(move |_, _, cx| {
                                if let Some(workflow) = workflow.clone() {
                                    starting.update(cx, |state, cx| {
                                        state.ask_to_start(workflow, cx);
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new("save-workflow")
                            .small()
                            .primary()
                            .label("Save")
                            .loading(draft.is_saving)
                            .disabled(!is_unsaved || draft.is_saving)
                            .tooltip("Save the workflow, when it can run")
                            .on_click(move |_, _, cx| {
                                saving.update(cx, AppState::save_file);
                            }),
                    ),
            )
    }

    /// The name of a schema, or none of them.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn schema_choice(
        &self,
        id: &'static str,
        tooltip: &'static str,
        chosen: Option<&str>,
        nothing: Option<&'static str>,
        schemas: &[SchemaInfo],
        change: impl Fn(Option<Value>) -> WorkflowChange,
        number: u32,
    ) -> AnyElement {
        let none = nothing.map(|label| {
            let act = self.act(number, change(None));
            Choice::new(label, chosen.is_none(), act)
        });
        let choices = schemas.iter().map(|it| {
            let act = self.act(number, change(Some(it.name.as_str().into())));
            Choice::new(&it.name, chosen == Some(&it.name), act)
        });
        let label = match chosen {
            Some("") | None => nothing.unwrap_or("Choose a schema").to_string(),
            Some(chosen) => chosen.to_string(),
        };
        let choices = none.into_iter().chain(choices).collect();
        choose(id, label, tooltip, choices).into_any_element()
    }

    fn workflow_fields(
        &self,
        number: u32,
        draft: &WorkflowDraft,
        definition: &Value,
        fields: &Fields,
        schemas: &[SchemaInfo],
    ) -> impl IntoElement + use<> {
        let input = self.schema_choice(
            "workflow-input",
            "Choose the schema of what a run is given",
            definition["input"].as_str(),
            Some("Nothing"),
            schemas,
            |value| WorkflowChange::Set("input", value),
            number,
        );
        let row = |name: &str| with_problem(Field::new(), draft, None, name);
        v_form()
            .small()
            .child(
                row("name")
                    .label("Name")
                    .required(true)
                    .child(written("workflow-name", &fields.name)),
            )
            .child(
                row("description")
                    .label("Description")
                    .child(written("workflow-description", &fields.description)),
            )
            .child(
                row("input")
                    .label("A run is given")
                    .description("The user fills it in before each start")
                    .child(input),
            )
    }

    /// The row of a step, a click opens its fields below it.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn step_row(
        &self,
        number: u32,
        draft: &WorkflowDraft,
        index: usize,
        key: StepKey,
        step: &Value,
        brick: Option<&BrickInfo>,
        is_open: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let count = draft.steps().count();
        let problems = draft.problems_of(Some(key)).count();
        let limit = brick.map(|it| limit_of(step, it)).filter(|it| *it > 0.0);
        let moved = |id: &'static str, icon, tooltip: &'static str, is_up| {
            let act =
                self.act(number, WorkflowChange::MoveStep { step: key, is_up });
            let is_last = if is_up {
                index == 0
            } else {
                index + 1 == count
            };
            Button::new((id, index))
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(tooltip)
                .disabled(is_last)
                .on_click(move |_, window, cx| {
                    // A click would open the step as well.
                    cx.stop_propagation();
                    act(window, cx);
                })
        };
        let remove = self.act(number, WorkflowChange::RemoveStep(key));
        ui::row(("step", index), cx)
            .cursor_pointer()
            .hover(|this| this.bg(theme.muted))
            .when(is_open, |this| this.border_color(theme.primary))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_step(number, key, window, cx);
            }))
            .test_support()
            .child(Icon::new(if is_open {
                assets::IconName::ChevronDown
            } else {
                assets::IconName::ChevronRight
            }))
            .child(div().font_semibold().child(text(step, "id").to_string()))
            .child(
                Tag::secondary()
                    .small()
                    .child(text(step, "brick").to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(text(step, "description").to_string()),
            )
            .when(problems > 0, |this| {
                let label = match problems {
                    1 => "1 problem".to_string(),
                    count => format!("{count} problems"),
                };
                this.child(
                    div()
                        .id(("step-problems", index))
                        .test_support()
                        .text_color(theme.danger)
                        .child(label),
                )
            })
            .children(limit.map(|it| message(format!("max. {}", dollars(it)), cx)))
            .child(moved(
                "step-up",
                assets::IconName::ArrowUp,
                "Move the step up",
                true,
            ))
            .child(moved(
                "step-down",
                assets::IconName::ArrowDown,
                "Move the step down",
                false,
            ))
            .child(
                Button::new(("remove-step", index))
                    .ghost()
                    .xsmall()
                    .icon(assets::IconName::Trash)
                    .tooltip("Remove the step, also from those that take from it")
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        remove(window, cx);
                    }),
            )
    }

    fn toggle_step(
        &mut self,
        number: u32,
        key: StepKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.read(cx).note("toggle step", format!("{key:?}"));
        if let Some(fields) = self.open.get_mut(&number) {
            fields.step = Some(key).filter(|it| fields.step != Some(*it));
        }
        self.follow(window, cx);
        cx.notify();
    }

    fn step(
        &self,
        shown: &Shown,
        fields: &StepFields,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Shown {
            number,
            draft,
            key,
            step,
            schemas,
            ..
        } = *shown;
        let row = |name: &str| with_problem(Field::new(), draft, Some(key), name);
        let set = move |field: &'static str| {
            move |value: Option<Value>| WorkflowChange::SetStep(key, field, value)
        };
        let input = self.schema_choice(
            "step-input",
            "Choose the schema of what the step takes",
            step["input"].as_str(),
            Some("Nothing, it only waits"),
            schemas,
            set("input"),
            number,
        );
        let output = self.schema_choice(
            "step-output",
            "Choose the schema of what the step gives",
            step["output"].as_str(),
            None,
            schemas,
            set("output"),
            number,
        );
        let about = v_form()
            .small()
            .child(
                row("id")
                    .label("Name of the step")
                    .required(true)
                    .child(written("step-id", &fields.id)),
            )
            .child(
                row("description")
                    .label("Description")
                    .child(written("step-description", &fields.description)),
            )
            .child(row("input").label("It takes").child(input))
            .child(
                row("from")
                    .label("It takes it from")
                    .child(self.sources(shown, cx)),
            );
        let result = v_form()
            .small()
            .child(
                row("output")
                    .label("It gives")
                    .required(true)
                    .when(schemas.is_empty(), |row| {
                        row.description(
                            "There are no schemas yet. They are files in the folder schema \
                             of the home folder of Aigent.",
                        )
                    })
                    .child(output),
            )
            .child(row("record").child(self.record(shown, cx)));
        // Those that belong to no field.
        let other = draft
            .problems_of(Some(key))
            .filter(|(field, _)| matches!(*field, "" | "brick"));
        let other: Vec<_> = other.map(|(_, why)| why.to_string()).collect();

        v_flex()
            .id("open-step")
            .test_support()
            .w_full()
            .gap_4()
            .p_4()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .children(
                other.into_iter().map(|why| {
                    div().text_sm().text_color(cx.theme().danger).child(why)
                }),
            )
            .child(about)
            .child(section("Settings", div(), fields.settings.clone()))
            .child(result)
            .child(Self::trial(shown, fields, cx))
            .into_any_element()
    }

    /// The steps that it can take from. The others say why they cannot, one that is chosen can always be
    /// taken out.
    fn sources(
        &self,
        shown: &Shown,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let Shown {
            number,
            draft,
            key,
            step,
            ..
        } = *shown;
        let from: Vec<_> = step["from"].as_array().cloned().unwrap_or_default();
        let id = text(step, "id");
        let others = draft.steps().filter(|(it, _)| *it != key);
        let others = others.map(|(_, it)| text(it, "id"));
        let rows = std::iter::once(RUN).chain(others).map(|name| {
            let is_chosen = from.iter().any(|it| it == name);
            let mut joints = draft.joints.iter();
            let joint = joints.find(|it| it.step == id && it.from == name);
            let problem = match joint {
                Some(joint) => joint.problem.clone(),
                None => Some("it is being checked".to_string()),
            };
            let changed = if is_chosen {
                from.iter().filter(|it| **it != name).cloned().collect()
            } else {
                let added = from.iter().cloned().chain([name.into()]);
                added.collect::<Vec<_>>()
            };
            let changed = (!changed.is_empty()).then_some(Value::Array(changed));
            let act =
                self.act(number, WorkflowChange::SetStep(key, "from", changed));
            let label = match name {
                RUN => "The input of the run",
                name => name,
            };
            h_flex()
                .gap_2()
                .child(
                    Checkbox::new(SharedString::from(format!("from-{name}")))
                        .small()
                        .label(label.to_string())
                        .checked(is_chosen)
                        .disabled(problem.is_some() && !is_chosen)
                        .tooltip(if is_chosen {
                            "Do not take from it, and do not wait for it"
                        } else {
                            "Wait for it and take from it"
                        })
                        .on_click(move |_, window, cx| act(window, cx)),
                )
                .children(problem.map(|why| {
                    div()
                        .id(SharedString::from(format!("why-not-{name}")))
                        .test_support()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(why)
                }))
        });
        v_flex().w_full().gap_1().children(rows)
    }

    /// Whether the output is kept as a record, and by which of its properties it is found again.
    fn record(&self, shown: &Shown, cx: &Context<Self>) -> impl IntoElement + use<> {
        let Shown {
            number,
            key,
            step,
            schemas,
            ..
        } = *shown;
        let record = step.get("record");
        let output = text(step, "output");
        let change = |value: Option<Value>| {
            let change = WorkflowChange::SetStep(key, "record", value);
            self.act(number, change)
        };
        let flip = change(match record {
            Some(_) => None,
            None => Some(json!({})),
        });
        let schema = schemas.iter().find(|it| it.name == output);
        let required = schema.and_then(|it| it.schema["required"].as_array());
        let required = required.into_iter().flatten().filter_map(Value::as_str);
        let chosen = record.and_then(|it| it["key"].as_str());
        let mut choices = vec![Choice::new(
            NO_KEY,
            chosen.is_none(),
            change(Some(json!({}))),
        )];
        choices.extend(required.map(|name| {
            let act = change(Some(json!({ "key": name })));
            Choice::new(name, chosen == Some(name), act)
        }));
        let label = chosen.unwrap_or(NO_KEY).to_string();
        h_flex()
            .gap_3()
            .child(
                Switch::new("step-record")
                    .small()
                    .checked(record.is_some())
                    .label(match output {
                        "" => "Keep the output as a record".to_string(),
                        output => format!("Keep the output as a record of {output}"),
                    })
                    .tooltip("Pages can show records")
                    .on_click(move |_, window, cx| flip(window, cx)),
            )
            .when(record.is_some(), |this| {
                this.child(message("found again by", cx)).child(choose(
                    "record-key",
                    label,
                    "A record with the same value of this is written over",
                    choices,
                ))
            })
    }

    /// The rows of the steps, under the open one is all of it.
    fn step_rows(
        &self,
        number: u32,
        draft: &WorkflowDraft,
        fields: &Fields,
        bricks: &[BrickInfo],
        schemas: &[SchemaInfo],
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let rows = draft.steps().enumerate().map(|(index, (key, step))| {
            let brick = brick_of(bricks, step);
            let is_open = fields.step == Some(key);
            let row =
                self.step_row(number, draft, index, key, step, brick, is_open, cx);
            let open = brick.filter(|_| is_open).and_then(|brick| {
                let shown = Shown {
                    number,
                    draft,
                    key,
                    step,
                    brick,
                    schemas,
                };
                Some(self.step(&shown, fields.steps.get(&key)?, cx))
            });
            v_flex().w_full().gap_1().child(row).children(open)
        });
        rows.collect()
    }

    /// The graph of the steps, a click opens one of them.
    fn outline(
        number: u32,
        draft: &WorkflowDraft,
        fields: &Fields,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let steps: Vec<_> = draft.steps().map(|(key, _)| key).collect();
        let selected = fields
            .step
            .and_then(|step| steps.iter().position(|it| *it == step));
        let editor = cx.entity();
        (steps.len() > 1).then(|| {
            graph(
                Graph {
                    workflow: &outline(draft),
                    run: None,
                    selected,
                },
                move |index, window, cx| {
                    let Some(key) = steps.get(index).copied() else {
                        return;
                    };
                    editor.update(cx, |this, cx| {
                        this.toggle_step(number, key, window, cx);
                    });
                },
                cx,
            )
        })
    }

    /// The step alone, when it costs nothing.
    fn trial(shown: &Shown, fields: &StepFields, cx: &Context<Self>) -> AnyElement {
        let Shown {
            number,
            draft,
            key,
            step,
            brick,
            ..
        } = *shown;
        if brick.is_paid {
            let why = "This step costs money, so only a run can try it.";
            let why = div()
                .id("only-a-run")
                .test_support()
                .child(message(why, cx));
            return section("Try it", div(), why).into_any_element();
        }
        let is_ready = !text(step, "output").is_empty();
        let trial = draft.trial.as_ref().filter(|(of, _)| *of == key);
        let is_tried = matches!(trial, Some((_, Loadable::Loading)));
        let input = fields.input.as_ref().map(|(_, form)| form.clone());
        let given = input.clone();
        let button = Button::new("try-step")
            .small()
            .outline()
            .icon(assets::IconName::Play)
            .label("Try")
            .loading(is_tried)
            .disabled(!is_ready || is_tried)
            .tooltip(if is_ready {
                "Really ask the server and show the answer"
            } else {
                "Choose what the step gives first"
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let given = given.as_ref().map(|it| it.read(cx));
                if let Some(why) = given.and_then(|it| it.unusable(cx)) {
                    this.tell_not_filled(number, key, why, cx);
                    return;
                }
                let given = given.and_then(|it| it.value(cx));
                this.state.update(cx, |state, cx| {
                    state.try_step(number, key, given, cx);
                });
            }));
        let fill = input.is_some().then(|| {
            Button::new("last-input")
                .small()
                .ghost()
                .label("From the last run")
                .tooltip("Fill in what the steps before it gave in the last run")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.fill_from_run(number, key, window, cx);
                }))
        });
        let result = trial.map(|(_, trial)| match trial {
            Loadable::Loading => loading(cx),
            Loadable::Failed(error) => div()
                .id("trial-error")
                .test_support()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(error.message.clone())
                .into_any_element(),
            Loadable::Ready(trial) => Self::answer(shown, fields, trial, cx),
        });
        let not_filled = fields.not_filled.clone();
        let content = v_flex()
            .w_full()
            .gap_3()
            .children(input)
            .children(not_filled.map(|why| message(why, cx)))
            .children(result);
        let actions = h_flex().gap_2().children(fill).child(button);
        section("Try it", actions, content).into_any_element()
    }

    fn tell_not_filled(
        &mut self,
        number: u32,
        key: StepKey,
        why: String,
        cx: &mut Context<Self>,
    ) {
        let fields = self.open.get_mut(&number);
        if let Some(fields) = fields.and_then(|it| it.steps.get_mut(&key)) {
            fields.not_filled = Some(why);
            cx.notify();
        }
    }

    fn fill_from_run(
        &mut self,
        number: u32,
        key: StepKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reading = self
            .state
            .update(cx, |state, cx| state.last_input(number, key, cx));
        let filling = cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let filled = this.update_in(cx, |this, window, cx| {
                let fields = this.open.get_mut(&number);
                let Some(fields) = fields.and_then(|it| it.steps.get_mut(&key))
                else {
                    return;
                };
                match (&fields.input, read) {
                    (Some((_, form)), Ok(input)) => {
                        fields.not_filled = None;
                        form.clone().update(cx, |form, cx| {
                            form.fill(Some(&input), window, cx);
                        });
                    }
                    (_, Err(error)) => fields.not_filled = Some(error.message),
                    (None, Ok(_)) => {}
                }
                cx.notify();
            });
            if let Err(error) = filled {
                tracing::debug!(%error, "the input came after its editor was closed");
            }
        });
        let fields = self.open.get_mut(&number);
        if let Some(fields) = fields.and_then(|it| it.steps.get_mut(&key)) {
            fields.filling = Some(filling);
        }
    }

    /// What the server has said, its parts and what the step would give.
    fn answer(
        shown: &Shown,
        fields: &StepFields,
        trial: &Trial,
        cx: &Context<Self>,
    ) -> AnyElement {
        let output = trial.output.as_ref().map(|output| {
            let output = code("trial-output".into(), "json", &format!("{output:#}"));
            section("The step gives", div(), output)
        });
        let parts = fields.parts.as_ref().map(|(_, parts)| parts);
        let parts = parts.filter(|it| !it.is_empty()).map(|parts| {
            let rows = parts.iter().enumerate();
            let rows = rows.map(|(index, part)| Self::part(shown, index, part, cx));
            let rows = v_flex().w_full().gap_1().children(rows);
            section("Parts of the answer", div(), rows)
        });
        let content = trial.content.as_ref().map(|content| {
            let start: String = content.chars().take(SHOWN).collect();
            let is_whole = start.len() == content.len();
            let title = if is_whole {
                "The whole answer"
            } else {
                "The beginning of the answer"
            };
            let language = match serde_json::from_str::<Value>(content) {
                Ok(_) => "json",
                Err(_) => "text",
            };
            section(title, div(), code("trial-content".into(), language, &start))
        });
        v_flex()
            .id("trial")
            .test_support()
            .w_full()
            .gap_4()
            .children(trial.error.clone().map(|error| {
                div()
                    .id("trial-error")
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error)
            }))
            .children(output)
            .children(parts)
            .children(content)
            .into_any_element()
    }

    /// A part of the answer, which can be made one of the properties of the output.
    fn part(
        shown: &Shown,
        index: usize,
        part: &Part,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let Shown {
            number,
            key,
            step,
            schemas,
            ..
        } = *shown;
        let output = text(step, "output");
        let schema = schemas.iter().find(|it| it.name == output);
        let properties = schema.and_then(|it| it.schema["properties"].as_object());
        let picks = &step["settings"]["pick"];
        let properties = properties.into_iter().flatten().map(|(name, schema)| {
            let pick = pick_of(part, schema);
            let is_chosen = picks[name] == pick;
            let (editor, name) = (cx.entity(), name.clone());
            Choice::new(name.clone(), is_chosen, move |window, cx| {
                editor.update(cx, |this, cx| {
                    this.pick(number, key, &name, &pick, window, cx);
                });
            })
        });
        let theme = cx.theme();
        h_flex()
            .w_full()
            .gap_3()
            .text_xs()
            .child(
                div()
                    .w(px(260.))
                    .flex_shrink_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .child(part.path.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(part.sample.clone()),
            )
            .child(choose(
                ("take-part", index),
                "Take as",
                "Choose which property of the output it is",
                properties.collect(),
            ))
    }

    fn pick(
        &mut self,
        number: u32,
        key: StepKey,
        name: &str,
        pick: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.read(cx).note("take a part of the answer", name);
        let fields = self.open.get(&number).and_then(|it| it.steps.get(&key));
        let Some(form) = fields.map(|it| it.settings.clone()) else {
            return;
        };
        let settings = form.read(cx).value(cx);
        let mut settings = settings.unwrap_or_else(|| Value::Object(Map::new()));
        if !settings["pick"].is_object() {
            settings["pick"] = json!({});
        }
        settings["pick"][name] = pick.clone();
        form.update(cx, |form, cx| form.fill(Some(&settings), window, cx));
    }
}

const NO_KEY: &str = "nothing, each run adds another";

/// How `fetch` takes the part for a property of this schema.
fn pick_of(part: &Part, schema: &Value) -> Value {
    let is_list = schema["type"] == "array";
    if is_list && part.is_many {
        json!({ "path": part.path, "all": true })
    } else {
        json!({ "path": part.path })
    }
}

pub(crate) fn price(most: f64) -> String {
    match most {
        most if most > 0.0 => format!("A run costs {} at most", dollars(most)),
        _ => "A run costs nothing".to_string(),
    }
}

/// The input so that a test finds it.
fn written(id: &'static str, field: &Entity<InputState>) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .w_full()
        .child(Input::new(field).small())
}

/// The row with what is wrong with the field, also inside of it.
fn with_problem(
    row: Field,
    draft: &WorkflowDraft,
    step: Option<StepKey>,
    name: &str,
) -> Field {
    let inside = format!("{name}/");
    let problems = draft
        .problems_of(step)
        .filter(|(field, _)| *field == name || field.starts_with(&inside))
        .map(|(_, why)| why);
    let unusable = match (step, name) {
        (Some(step), "id") => draft.unusable(step, "id"),
        _ => None,
    };
    let problems: Vec<_> = unusable.into_iter().chain(problems).collect();
    if problems.is_empty() {
        row
    } else {
        row.error(problems.join("; ")).child(
            // Only so that a test finds which field it is at.
            div()
                .id(SharedString::from(format!("problem-{name}")))
                .test_support()
                .size_0(),
        )
    }
}

/// The draft in the shape of the graph.
fn outline(draft: &WorkflowDraft) -> Workflow {
    let steps = draft.steps().map(|(_, step)| {
        let from = step["from"].as_array().into_iter().flatten();
        let from = from.filter_map(Value::as_str).filter(|it| *it != RUN);
        Step {
            name: text(step, "id").to_string(),
            description: text(step, "brick").to_string(),
            needs: from.map(str::to_string).collect(),
            agents: Vec::new(),
        }
    });
    Workflow {
        id: WorkflowId::new("draft"),
        name: draft.name().to_string(),
        description: String::new(),
        result: String::new(),
        project: None,
        input: None,
        steps: steps.collect(),
    }
}

impl Render for WorkflowEditor {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let page = div()
            .id("workflow-editor")
            .size_full()
            .overflow_y_scroll()
            .test_support();
        let Some((number, draft)) = state.active_draft() else {
            return page;
        };
        let definition = match &draft.definition {
            Loadable::Ready(definition) => definition,
            Loadable::Loading => return page.child(loading(cx)),
            // Another attempt is to close it and to open it again.
            Loadable::Failed(error) => {
                return page.child(message(error.message.clone(), cx));
            }
        };
        let Some(fields) = self.open.get(&number) else {
            // They are made with the change of the state that is just being told.
            return page.child(loading(cx));
        };
        if let Some(error) = state.bricks.error() {
            let state = self.state.clone();
            return page.child(failed("retry-bricks", error, move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.retry(app_state::Slot::Bricks, cx);
                });
            }));
        }
        let bricks = state.bricks.items();
        let schemas = state.schemas.items();
        let limits = draft
            .steps()
            .filter_map(|(_, step)| Some(limit_of(step, brick_of(bricks, step)?)));
        let most: f64 = limits.sum();

        let rows = self.step_rows(number, draft, fields, bricks, schemas, cx);
        let choices = bricks.iter().map(|brick| {
            let act = self.act(number, WorkflowChange::AddStep(brick.name.clone()));
            Choice::new(format!("{}: {}", brick.name, brick.description), false, act)
        });
        let add = choose(
            "add-step",
            "Add step",
            "Add a step to the end",
            choices.collect(),
        );
        let outline = Self::outline(number, draft, fields, cx);
        // Of the whole workflow, but not of one of its fields.
        let whole = draft
            .problems_of(None)
            .filter(|(field, _)| matches!(*field, "" | "steps"));
        let whole: Vec<_> = whole.map(|(_, why)| why.to_string()).collect();
        let about = self.workflow_fields(number, draft, definition, fields, schemas);

        page.child(
            v_flex()
                .w_full()
                .gap_4()
                .child(self.header(draft, most, cx))
                .child(about)
                .children(outline)
                .child(section(
                    "Steps",
                    add,
                    v_flex().w_full().gap_2().children(rows).children(
                        whole.into_iter().map(|why| {
                            div()
                                .id("problem-steps")
                                .test_support()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(why)
                        }),
                    ),
                )),
        )
    }
}

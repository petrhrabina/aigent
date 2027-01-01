//! A form made from a JSON Schema: a field for each property, and back the JSON that it was made from
//! with what the user has changed. What a form cannot show, such as a value of any kind or one that does
//! not fit its schema, is JSON in a field of its own, so nothing is lost.

use std::collections::BTreeSet;

use gpui_kit::component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    form::{Field as FieldRow, v_form},
    h_flex,
    input::{Input, InputEvent, InputState, NumberInput, Textarea, TextareaState},
    select::SelectEvent,
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Styled, Task, TestSupportExt,
    Window, assets, div, px,
};
use page::Names;
use serde_json::{Map, Value};
use window::WindowState;
use workflow::PAGE;

use crate::menu::{Choice, choose};
use crate::page_choice::{PageChoice, PageItem, page_choice, page_field, set_pages};

/// Something in the form is another than before.
pub(crate) struct FormChanged;

/// Deeper than this a schema has itself inside, the rest is JSON.
const DEEPEST: usize = 6;

/// A text of one of these kinds has more lines.
const LONG: [&str; 2] = ["text/markdown", "text/plain"];

pub(crate) struct SchemaForm {
    /// Before the ids of its elements.
    id: SharedString,
    known: Known,
    /// Of what the list of pages was made last, and the reading of it.
    listed: Option<(usize, Names)>,
    listing: Option<Task<()>>,
    /// Why some of the pages are not in the list.
    not_listed: Option<String>,
    node: Node,
    /// The places as in `context/0/page`, and why.
    problems: Vec<(String, String)>,
}

/// What the fields are made of.
struct Known {
    /// The whole schema, its references lead there.
    root: Value,
    /// Those that can be chosen, empty until they are read.
    pages: Vec<PageItem>,
}

/// One value.
struct Node {
    /// Without a reference.
    schema: Value,
    /// It is given back as it is until the user changes it.
    given: Option<Value>,
    depth: usize,
    kind: Kind,
}

enum Kind {
    Text(Entity<InputState>),
    Long(Entity<TextareaState>),
    Number(Entity<InputState>),
    /// The name of a page.
    Page(Entity<PageChoice>),
    Choice {
        options: Vec<Value>,
        chosen: Option<Value>,
    },
    YesNo(Option<bool>),
    /// Each of the options at most once.
    Several {
        options: Vec<Value>,
        chosen: Vec<Value>,
    },
    List(Vec<Node>),
    /// Any names with values of one kind.
    Map(Vec<(Entity<InputState>, Node)>),
    Fields(Vec<Field>),
    /// One of more kinds.
    Either {
        options: Vec<Value>,
        chosen: usize,
        node: Box<Node>,
    },
    Json(Entity<TextareaState>),
}

struct Field {
    name: String,
    is_required: bool,
    node: Node,
}

/// What a schema can be filled in by, without its value.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Text,
    Page,
    Number,
    Choice,
    YesNo,
    Several,
    List,
    Map,
    Fields,
    Either,
    Json,
}

/// What the user does, but for writing.
#[derive(Clone)]
enum Act {
    Choose(Option<Value>),
    Flip(bool),
    Toggle(Value),
    Add,
    Remove(usize),
    Variant(usize),
}

impl EventEmitter<FormChanged> for SchemaForm {}

fn text_of(value: Option<&Value>) -> String {
    match value {
        None => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
    }
}

fn json_of(value: Option<&Value>) -> String {
    value.map_or_default(|it| format!("{it:#}"))
}

fn list<'a>(schema: &'a Value, field: &str) -> &'a [Value] {
    schema[field].as_array().map_or(&[], Vec::as_slice)
}

fn options_of(schema: &Value) -> &[Value] {
    match list(schema, "anyOf") {
        [] => list(schema, "oneOf"),
        options => options,
    }
}

/// The schema that the references lead to.
fn resolved<'a>(root: &'a Value, mut schema: &'a Value) -> &'a Value {
    for _ in 0..DEEPEST {
        let reference = schema["$ref"].as_str();
        let target = reference
            .and_then(|it| it.strip_prefix('#'))
            .and_then(|it| root.pointer(it));
        match target {
            Some(target) => schema = target,
            None => break,
        }
    }
    schema
}

fn is_plain(value: &Value) -> bool {
    !value.is_object() && !value.is_array()
}

fn shape_of(root: &Value, schema: &Value) -> Shape {
    let of_enum = list(schema, "enum");
    if !of_enum.is_empty() {
        return if of_enum.iter().all(is_plain) {
            Shape::Choice
        } else {
            Shape::Json
        };
    }
    match schema["type"].as_str() {
        Some("string") if schema["format"] == PAGE => Shape::Page,
        Some("string") => Shape::Text,
        Some("integer" | "number") => Shape::Number,
        Some("boolean") => Shape::YesNo,
        Some("array") => {
            let items = resolved(root, &schema["items"]);
            let is_set = schema["uniqueItems"] == true;
            match shape_of(root, items) {
                Shape::Choice if is_set => Shape::Several,
                Shape::Json => Shape::Json,
                _ => Shape::List,
            }
        }
        Some("object") if schema["properties"].is_object() => Shape::Fields,
        Some("object") if schema["additionalProperties"].is_object() => Shape::Map,
        None if !options_of(schema).is_empty() => Shape::Either,
        _ => Shape::Json,
    }
}

/// Whether a field of this shape can show the value without losing a part of it.
fn can_show(root: &Value, schema: &Value, value: &Value) -> bool {
    match shape_of(root, schema) {
        Shape::Text | Shape::Page => value.is_string(),
        Shape::Number => value.is_number(),
        Shape::Choice => list(schema, "enum").contains(value),
        Shape::YesNo => value.is_boolean(),
        Shape::Several => value.as_array().is_some_and(|chosen| {
            let options = resolved(root, &schema["items"]);
            let options = list(options, "enum");
            chosen.iter().all(|it| options.contains(it))
        }),
        Shape::List => value.is_array(),
        Shape::Map | Shape::Fields => value.is_object(),
        Shape::Either => variant_of(root, schema, value).is_some(),
        Shape::Json => true,
    }
}

/// The first of the options that can show the value.
fn variant_of(root: &Value, schema: &Value, value: &Value) -> Option<usize> {
    options_of(schema).iter().position(|option| {
        let option = resolved(root, option);
        shape_of(root, option) != Shape::Json && can_show(root, option, value)
    })
}

/// How the option is called in the menu of them.
fn name_of_option(root: &Value, option: &Value) -> String {
    let option = resolved(root, option);
    if let Some(title) = option["title"].as_str() {
        return title.to_string();
    }
    match shape_of(root, option) {
        Shape::Text => "Text".to_string(),
        Shape::Page => "Page".to_string(),
        Shape::Number => "Number".to_string(),
        Shape::YesNo => "Yes or no".to_string(),
        Shape::Fields => {
            let first = list(option, "required").first();
            label_of(first.and_then(Value::as_str).unwrap_or("fields"))
        }
        Shape::List | Shape::Several => "List".to_string(),
        _ => "Other".to_string(),
    }
}

/// `max_cost_usd` as `Max cost USD`.
fn label_of(name: &str) -> String {
    let words = name.split(['_', '-']).map(|word| match word {
        "url" | "usd" | "id" => word.to_uppercase(),
        word => word.to_string(),
    });
    let words = words.collect::<Vec<_>>().join(" ");
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// What a person should know about the value: what it is for, its limits and what holds without it.
fn description_of(schema: &Value) -> String {
    let mut parts = Vec::new();
    parts.extend(schema["description"].as_str().map(str::to_string));
    let number = |name: &str| schema.get(name).map(Value::to_string);
    let least = number("minimum")
        .or_else(|| number("exclusiveMinimum").map(|it| format!("more than {it}")));
    let most = number("maximum")
        .or_else(|| number("exclusiveMaximum").map(|it| format!("less than {it}")));
    parts.extend(match (least, most) {
        (Some(least), Some(most)) => Some(format!("{least} to {most}")),
        (Some(least), None) if least.starts_with("more") => Some(least),
        (Some(least), None) => Some(format!("at least {least}")),
        (None, Some(most)) if most.starts_with("less") => Some(most),
        (None, Some(most)) => Some(format!("at most {most}")),
        (None, None) => None,
    });
    if let Some(default) = schema.get("default") {
        let default = match default {
            Value::Bool(true) => "yes".to_string(),
            Value::Bool(false) => "no".to_string(),
            default => text_of(Some(default)),
        };
        parts.push(format!("{default} when it is not said"));
    }
    parts.join(", ")
}

fn input(
    text: String,
    window: &mut Window,
    cx: &mut Context<SchemaForm>,
) -> Entity<InputState> {
    input_with(text, |input| input, window, cx)
}

fn input_with(
    text: String,
    with: impl FnOnce(InputState) -> InputState,
    window: &mut Window,
    cx: &mut Context<SchemaForm>,
) -> Entity<InputState> {
    let input = cx.new(|cx| with(InputState::new(window, cx)).default_value(text));
    cx.subscribe(&input, |_, _, event: &InputEvent, cx| written(event, cx))
        .detach();
    input
}

fn area(
    text: String,
    window: &mut Window,
    cx: &mut Context<SchemaForm>,
) -> Entity<TextareaState> {
    let area = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(3, 16)
            .default_value(text)
    });
    cx.subscribe(&area, |_, _, event: &InputEvent, cx| written(event, cx))
        .detach();
    area
}

fn written(event: &InputEvent, cx: &mut Context<SchemaForm>) {
    if matches!(event, InputEvent::Change) {
        cx.emit(FormChanged);
        cx.notify();
    }
}

/// The fields of an object. What must be there comes first, the rest keeps its order, and at the end is
/// what the schema does not know.
fn fields_of(
    schema: &Value,
    given: Option<&Value>,
    mut make: impl FnMut(&Value, Option<&Value>) -> Node,
) -> Vec<Field> {
    let required = list(schema, "required");
    let given = given.and_then(Value::as_object);
    let known = schema["properties"].as_object();
    let fields = known.into_iter().flatten().map(|(name, schema)| {
        let given = given.and_then(|it| it.get(name));
        Field {
            name: name.clone(),
            is_required: required.iter().any(|it| it == name),
            node: make(schema, given),
        }
    });
    let mut fields: Vec<_> = fields.collect();
    fields.sort_by_key(|it| !it.is_required);
    let is_known = |name: &str| known.is_some_and(|it| it.contains_key(name));
    let unknown = given.into_iter().flatten();
    let unknown = unknown.filter(|(name, _)| !is_known(name));
    fields.extend(unknown.map(|(name, value)| Field {
        name: name.clone(),
        is_required: false,
        node: make(&Value::Null, Some(value)),
    }));
    fields
}

/// The field of a number with the limits of its schema.
fn limited(schema: &Value, mut input: InputState) -> InputState {
    let limit = |name: &str| schema[name].as_f64();
    let (least, most) = (limit("minimum"), limit("maximum"));
    let step = if schema["type"] == "integer" {
        1.0
    } else {
        0.1
    };
    input = input.step(step);
    if let Some(least) = least {
        input = input.min(least);
    }
    match most {
        Some(most) => input.max(most),
        None => input,
    }
}

impl Node {
    fn new(
        known: &Known,
        schema: &Value,
        given: Option<&Value>,
        depth: usize,
        window: &mut Window,
        cx: &mut Context<SchemaForm>,
    ) -> Self {
        let root = &known.root;
        let schema = resolved(root, schema);
        let can_be_shown = given.is_none_or(|it| can_show(root, schema, it));
        let shape = if can_be_shown && depth < DEEPEST {
            shape_of(root, schema)
        } else {
            Shape::Json
        };
        let mut make = |schema: &Value, given: Option<&Value>| {
            Self::new(known, schema, given, depth + 1, window, cx)
        };
        let kind = match shape {
            Shape::Fields => Kind::Fields(fields_of(schema, given, make)),
            Shape::List => {
                let items = given.and_then(Value::as_array).into_iter().flatten();
                let items = items.map(|it| make(&schema["items"], Some(it)));
                Kind::List(items.collect())
            }
            Shape::Map => {
                let of = &schema["additionalProperties"];
                let entries = given.and_then(Value::as_object);
                let entries = entries.into_iter().flatten();
                let nodes =
                    entries.map(|(name, it)| (name.clone(), make(of, Some(it))));
                let nodes: Vec<_> = nodes.collect();
                let nodes = nodes.into_iter();
                Kind::Map(
                    nodes
                        .map(|(name, it)| (input(name, window, cx), it))
                        .collect(),
                )
            }
            Shape::Either => {
                let options = options_of(schema).to_vec();
                let chosen = given.and_then(|it| variant_of(root, schema, it));
                let chosen = chosen.unwrap_or(0);
                let node = Box::new(make(&options[chosen], given));
                Kind::Either {
                    options,
                    chosen,
                    node,
                }
            }
            Shape::Text => {
                let text = text_of(given);
                let media = schema["contentMediaType"].as_str();
                if text.contains('\n') || media.is_some_and(|it| LONG.contains(&it))
                {
                    Kind::Long(area(text, window, cx))
                } else {
                    Kind::Text(input(text, window, cx))
                }
            }
            Shape::Page => {
                let chosen = given.and_then(Value::as_str);
                let choice = page_choice(&known.pages, chosen, window, cx);
                cx.subscribe(&choice, |_, _, _: &SelectEvent<_>, cx| {
                    cx.emit(FormChanged);
                    cx.notify();
                })
                .detach();
                Kind::Page(choice)
            }
            Shape::Number => {
                let with = |input| limited(schema, input);
                Kind::Number(input_with(text_of(given), with, window, cx))
            }
            Shape::Choice => Kind::Choice {
                options: list(schema, "enum").to_vec(),
                chosen: given.cloned(),
            },
            Shape::YesNo => Kind::YesNo(given.and_then(Value::as_bool)),
            Shape::Several => Kind::Several {
                options: list(resolved(root, &schema["items"]), "enum").to_vec(),
                chosen: given.and_then(Value::as_array).cloned().unwrap_or_default(),
            },
            Shape::Json => Kind::Json(area(json_of(given), window, cx)),
        };
        Self {
            schema: schema.clone(),
            given: given.cloned(),
            depth,
            kind,
        }
    }

    /// `None` when it is not said.
    fn value(&self, is_required: bool, cx: &App) -> Option<Value> {
        let given = || self.given.clone();
        // An empty list says something else than none, so it is there only when it was or has to be.
        let filled = |is_empty: bool, value: Value| {
            let is_left_out =
                is_empty && !is_required && self.given.as_ref() != Some(&value);
            (!is_left_out).then_some(value)
        };
        let written = |text: &str| match text {
            text if text == text_of(self.given.as_ref()) => given(),
            "" if !is_required => None,
            text => Some(text.into()),
        };
        match &self.kind {
            Kind::Text(input) => written(&input.read(cx).value()),
            Kind::Long(area) => written(&area.read(cx).value()),
            Kind::Number(input) => {
                let text = input.read(cx).value();
                match text.trim() {
                    text if text == text_of(self.given.as_ref()) => given(),
                    "" => None,
                    text => Some(number_of(text)),
                }
            }
            Kind::Page(choice) => {
                let chosen = choice.read(cx).selected_value();
                chosen.map(|it| it.as_str().into())
            }
            Kind::Choice { chosen, .. } => chosen.clone(),
            Kind::YesNo(is_on) => is_on.map(Value::Bool),
            Kind::Several { chosen, .. } => {
                filled(chosen.is_empty(), Value::Array(chosen.clone()))
            }
            Kind::List(items) => {
                let values = items.iter().map(|it| it.filled(cx));
                filled(items.is_empty(), Value::Array(values.collect()))
            }
            Kind::Map(entries) => {
                let values = entries.iter().filter_map(|(name, it)| {
                    let name = name.read(cx).value().trim().to_string();
                    // One without a name keeps the form from being used, see `unusable`.
                    (!name.is_empty()).then(|| (name, it.filled(cx)))
                });
                let values: Map<_, _> = values.collect();
                filled(entries.is_empty(), Value::Object(values))
            }
            Kind::Fields(fields) => {
                let values = fields.iter().filter_map(|it| {
                    Some((it.name.clone(), it.node.value(it.is_required, cx)?))
                });
                let values: Map<_, _> = values.collect();
                filled(values.is_empty(), Value::Object(values))
            }
            Kind::Either { node, .. } => node.value(is_required, cx),
            Kind::Json(area) => {
                let text = area.read(cx).value();
                match text.trim() {
                    text if text == json_of(self.given.as_ref()) => given(),
                    "" => None,
                    // What cannot be read keeps the form from being used.
                    text => serde_json::from_str(text).ok().or_else(given),
                }
            }
        }
    }

    /// The value of an item, which cannot be left out.
    fn filled(&self, cx: &App) -> Value {
        self.value(true, cx).unwrap_or_else(|| match &self.kind {
            Kind::Text(_) | Kind::Long(_) | Kind::Page(_) => "".into(),
            Kind::Either { node, .. } => node.filled(cx),
            _ => Value::Null,
        })
    }

    /// Why what is written in it, or inside of it, is no value.
    fn unusable(&self, cx: &App) -> Option<String> {
        match &self.kind {
            Kind::Json(_) => {
                let why = self.broken(cx)?;
                Some(format!("There is something that is not JSON: {why}"))
            }
            Kind::List(items) => items.iter().find_map(|it| it.unusable(cx)),
            Kind::Fields(fields) => {
                fields.iter().find_map(|it| it.node.unusable(cx))
            }
            Kind::Either { node, .. } => node.unusable(cx),
            Kind::Map(entries) => {
                let mut names = BTreeSet::new();
                entries.iter().find_map(|(name, it)| {
                    let name = name.read(cx).value().trim().to_string();
                    if name.is_empty() {
                        return Some("A name is missing".to_string());
                    }
                    if names.insert(name.clone()) {
                        it.unusable(cx)
                    } else {
                        Some(format!("{name} is there twice"))
                    }
                })
            }
            _ => None,
        }
    }

    fn broken(&self, cx: &App) -> Option<String> {
        let Kind::Json(area) = &self.kind else {
            return None;
        };
        let text = area.read(cx).value();
        if text.trim().is_empty() {
            return None;
        }
        let read = serde_json::from_str::<Value>(&text);
        read.err().map(|error| error.to_string())
    }

    /// Gives the pages to all fields that choose one of them.
    fn set_pages(&self, pages: &[PageItem], window: &mut Window, cx: &mut App) {
        match &self.kind {
            Kind::Page(choice) => set_pages(choice, pages, window, cx),
            Kind::List(items) => {
                for item in items {
                    item.set_pages(pages, window, cx);
                }
            }
            Kind::Map(entries) => {
                for (_, item) in entries {
                    item.set_pages(pages, window, cx);
                }
            }
            Kind::Fields(fields) => {
                for field in fields {
                    field.node.set_pages(pages, window, cx);
                }
            }
            Kind::Either { node, .. } => node.set_pages(pages, window, cx),
            _ => {}
        }
    }

    fn child(&mut self, index: usize) -> Option<&mut Self> {
        match &mut self.kind {
            Kind::List(items) => items.get_mut(index),
            Kind::Map(entries) => entries.get_mut(index).map(|(_, it)| it),
            Kind::Fields(fields) => fields.get_mut(index).map(|it| &mut it.node),
            Kind::Either { node, .. } => node.child(index),
            _ => None,
        }
    }

    /// The names of the children in the places of problems.
    fn names(&self, cx: &App) -> Vec<String> {
        match &self.kind {
            Kind::List(items) => (0..items.len()).map(|it| it.to_string()).collect(),
            Kind::Map(entries) => {
                let names = entries.iter();
                names
                    .map(|(name, _)| name.read(cx).value().to_string())
                    .collect()
            }
            Kind::Fields(fields) => {
                fields.iter().map(|it| it.name.clone()).collect()
            }
            Kind::Either { node, .. } => node.names(cx),
            _ => Vec::new(),
        }
    }
}

/// A text that is no number stays a text, and the check says so at its field.
fn number_of(text: &str) -> Value {
    if let Ok(whole) = text.parse::<i64>() {
        return whole.into();
    }
    match text.replace(',', ".").parse::<f64>() {
        Ok(number) if number.is_finite() => number.into(),
        _ => text.into(),
    }
}

impl SchemaForm {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        schema: &Value,
        given: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let known = Known {
            root: schema.clone(),
            pages: Vec::new(),
        };
        Self {
            id: id.into(),
            node: Node::new(&known, schema, given, 0, window, cx),
            known,
            listed: None,
            listing: None,
            not_listed: None,
            problems: Vec::new(),
        }
    }

    pub(crate) fn schema(&self) -> &Value {
        &self.known.root
    }

    /// Reads the pages to choose from, when the form has some and they can be others than the last time.
    pub(crate) fn follow_pages(
        &mut self,
        state: &Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !workflow::has_page(&self.known.root) {
            return;
        }
        let listed = state.read(cx).pages_to_choose(cx);
        if self.listed == listed {
            return;
        }
        self.listed = listed;
        let Some(reading) = state.read(cx).list_pages(cx) else {
            return;
        };
        // A new reading takes the place of the last one.
        self.listing = Some(cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let told = this.update_in(cx, |this, window, cx| {
                let why = |error: &page::Error| {
                    format!("Some pages cannot be listed: {error}")
                };
                this.not_listed = match &read {
                    Ok(listing) => listing.problems.first().map(why),
                    Err(error) => Some(why(error)),
                };
                if let Ok(listing) = read {
                    let pages = listing.items.into_iter().map(PageItem::from);
                    this.known.pages = pages.collect();
                    this.node.set_pages(&this.known.pages, window, cx);
                }
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("the pages were listed after the form was closed");
            }
        }));
    }

    /// What is filled in.
    pub(crate) fn value(&self, cx: &App) -> Option<Value> {
        self.node.value(true, cx)
    }

    /// Why it cannot be used as it is, even if it would be wrong.
    pub(crate) fn unusable(&self, cx: &App) -> Option<String> {
        self.node.unusable(cx)
    }

    /// Fills it in anew.
    pub(crate) fn fill(
        &mut self,
        value: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.node = Node::new(&self.known, &self.known.root, value, 0, window, cx);
        cx.emit(FormChanged);
        cx.notify();
    }

    /// Shows each problem at the field of its place, or at the closest one around it.
    pub(crate) fn set_problems(
        &mut self,
        problems: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.problems != problems {
            self.problems = problems;
            cx.notify();
        }
    }

    fn act(
        &mut self,
        at: &[usize],
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut found = Some(&mut self.node);
        for index in at {
            found = found.and_then(|it| it.child(*index));
        }
        let Some(node) = found else {
            return;
        };
        let known = &self.known;
        let depth = node.depth + 1;
        let mut schema = node.schema.clone();
        let mut kind = &mut node.kind;
        // An option has the same place as what it is an option of.
        while !matches!(act, Act::Variant(_))
            && let Kind::Either { node, .. } = kind
        {
            schema = node.schema.clone();
            kind = &mut node.kind;
        }
        match (kind, act) {
            (Kind::Choice { chosen, .. }, Act::Choose(value)) => *chosen = value,
            (Kind::YesNo(is_on), Act::Flip(on)) => *is_on = Some(on),
            (Kind::Several { options, chosen }, Act::Toggle(value)) => {
                if let Some(index) = chosen.iter().position(|it| *it == value) {
                    chosen.remove(index);
                } else {
                    chosen.push(value);
                    chosen.sort_by_key(|it| options.iter().position(|o| o == it));
                }
            }
            (Kind::List(items), Act::Add) => {
                let of = &schema["items"];
                items.push(Node::new(known, of, None, depth, window, cx));
            }
            (Kind::Map(entries), Act::Add) => {
                let of = &schema["additionalProperties"];
                let node = Node::new(known, of, None, depth, window, cx);
                let name = input(String::new(), window, cx);
                name.update(cx, |name, cx| name.focus(window, cx));
                entries.push((name, node));
            }
            (Kind::List(items), Act::Remove(index)) => drop(items.remove(index)),
            (Kind::Map(entries), Act::Remove(index)) => drop(entries.remove(index)),
            (
                Kind::Either {
                    options,
                    chosen,
                    node,
                },
                Act::Variant(index),
            ) => {
                *chosen = index;
                **node = Node::new(known, &options[index], None, depth, window, cx);
            }
            _ => return,
        }
        cx.emit(FormChanged);
        cx.notify();
    }

    fn on(
        at: &[usize],
        act: Act,
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static + use<> {
        let (form, at) = (cx.entity(), at.to_vec());
        move |window, cx| {
            form.update(cx, |form, cx| form.act(&at, act.clone(), window, cx));
        }
    }

    fn id(&self, place: &str, part: &str) -> SharedString {
        let id = &self.id;
        format!("{id}/{place}{part}").into()
    }

    /// Those of the place that none of its children shows.
    fn problem_at(&self, place: &str, children: &[String]) -> Option<String> {
        let inside = |of: &str, it: &str| {
            it == of || of.is_empty() || it.starts_with(&format!("{of}/"))
        };
        let problems = self.problems.iter().filter(|(at, _)| {
            inside(place, at)
                && !children.iter().any(|name| inside(&join(place, name), at))
        });
        let problems: Vec<_> = problems.map(|(_, why)| why.as_str()).collect();
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    /// The fields of an object one below the other.
    fn fields(
        &self,
        fields: &[Field],
        at: &[usize],
        place: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = fields.iter().enumerate().map(|(index, field)| {
            let place = join(place, &field.name);
            let at = [at, &[index]].concat();
            let node = &field.node;
            let title = node.schema["title"].as_str().map(str::to_string);
            let row = FieldRow::new()
                .label(title.unwrap_or_else(|| label_of(&field.name)))
                .required(field.is_required)
                .child(self.control(node, field.is_required, &at, &place, cx));
            self.told(row, node, &place, cx)
        });
        v_form().small().children(rows).into_any_element()
    }

    /// The row with what is wrong, or else with what the value is for.
    fn told(
        &self,
        row: FieldRow,
        node: &Node,
        place: &str,
        cx: &Context<Self>,
    ) -> FieldRow {
        let description = description_of(&node.schema);
        let problem = node
            .broken(cx)
            .map(|why| format!("This is not JSON: {why}"))
            .or_else(|| self.problem_at(place, &node.names(cx)))
            .or_else(|| {
                let is_page = matches!(node.kind, Kind::Page(_));
                self.not_listed.clone().filter(|_| is_page)
            });
        let row =
            row.when(!description.is_empty(), |row| row.description(description));
        match problem {
            Some(problem) => row.error(problem).child(
                // Only so that a test finds which field it is at.
                div().id(self.id(place, "!")).test_support().size_0(),
            ),
            None => row,
        }
    }

    fn control(
        &self,
        node: &Node,
        is_required: bool,
        at: &[usize],
        place: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = self.id(place, "");
        let writes = |input: AnyElement| {
            div()
                .id(id.clone())
                .w_full()
                .when(matches!(node.kind, Kind::Number(_)), |it| it.w(px(160.)))
                .child(input)
                .test_support()
                .into_any_element()
        };
        match &node.kind {
            Kind::Text(input) => {
                writes(Input::new(input).small().into_any_element())
            }
            Kind::Page(choice) => writes(page_field(choice, is_required)),
            Kind::Number(input) => {
                writes(NumberInput::new(input).small().into_any_element())
            }
            Kind::Long(area) => {
                writes(Textarea::new(area).small().into_any_element())
            }
            Kind::Json(area) => writes(
                div()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(Textarea::new(area).small())
                    .into_any_element(),
            ),
            Kind::Choice { options, chosen } => {
                Self::choice(id, options, chosen.as_ref(), is_required, at, cx)
            }
            Kind::YesNo(is_on) => {
                let is_on = is_on.unwrap_or(node.schema["default"] == true);
                let flip = Self::on(at, Act::Flip(!is_on), cx);
                Switch::new(id)
                    .small()
                    .checked(is_on)
                    .tooltip(if is_on { "Turn it off" } else { "Turn it on" })
                    .on_click(move |_, window, cx| flip(window, cx))
                    .into_any_element()
            }
            Kind::Several { options, chosen } => {
                let boxes = options.iter().map(|option| {
                    let name = text_of(Some(option));
                    let toggle = Self::on(at, Act::Toggle(option.clone()), cx);
                    let is_chosen = chosen.contains(option);
                    Checkbox::new(self.id(place, &format!("/{name}")))
                        .small()
                        .label(name.clone())
                        .checked(is_chosen)
                        .tooltip(if is_chosen {
                            format!("Take {name} out")
                        } else {
                            format!("Add {name}")
                        })
                        .on_click(move |_, window, cx| toggle(window, cx))
                });
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .children(boxes)
                    .into_any_element()
            }
            Kind::List(items) => {
                let rows = items.iter().enumerate().map(|(index, item)| {
                    self.item(None, item, index, at, &index.to_string(), place, cx)
                });
                self.rows(rows.collect(), at, place, cx)
            }
            Kind::Map(entries) => {
                let rows =
                    entries.iter().enumerate().map(|(index, (name, item))| {
                        let of = name.read(cx).value().to_string();
                        self.item(Some(name), item, index, at, &of, place, cx)
                    });
                self.rows(rows.collect(), at, place, cx)
            }
            Kind::Fields(fields) => self.fields(fields, at, place, cx),
            Kind::Either {
                options,
                chosen,
                node,
            } => h_flex()
                .w_full()
                .items_start()
                .gap_2()
                .child(self.variants(options, *chosen, at, place, cx))
                .child(div().flex_1().min_w_0().child(self.control(
                    node,
                    is_required,
                    at,
                    place,
                    cx,
                )))
                .into_any_element(),
        }
    }

    fn choice(
        id: SharedString,
        options: &[Value],
        chosen: Option<&Value>,
        is_required: bool,
        at: &[usize],
        cx: &Context<Self>,
    ) -> AnyElement {
        const NOTHING: &str = "Not said";
        let name = |option: Option<&Value>| match option {
            Some(option) => text_of(Some(option)),
            None => NOTHING.to_string(),
        };
        let none = (!is_required).then_some(None);
        let options = none.into_iter().chain(options.iter().map(Some));
        let choices = options.map(|option| {
            let act = Self::on(at, Act::Choose(option.cloned()), cx);
            Choice::new(name(option), option == chosen, act)
        });
        let tooltip = "Choose another value";
        choose(id, name(chosen), tooltip, choices.collect()).into_any_element()
    }

    fn variants(
        &self,
        options: &[Value],
        chosen: usize,
        at: &[usize],
        place: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = |option: &Value| name_of_option(&self.known.root, option);
        let choices = options.iter().enumerate().map(|(index, option)| {
            let act = Self::on(at, Act::Variant(index), cx);
            Choice::new(name(option), index == chosen, act)
        });
        let tooltip = "Choose what kind of value it is";
        let choices = choices.collect();
        choose(
            self.id(place, "?"),
            name(&options[chosen]),
            tooltip,
            choices,
        )
    }

    /// One item of a list, or of a map with its name.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn item(
        &self,
        name: Option<&Entity<InputState>>,
        node: &Node,
        index: usize,
        at: &[usize],
        child: &str,
        place: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let remove = Self::on(at, Act::Remove(index), cx);
        let inner = join(place, child);
        let at = [at, &[index]].concat();
        let row = FieldRow::new().child(self.control(node, true, &at, &inner, cx));
        let name = name.map(|name| {
            div()
                .id(self.id(place, &format!("#{index}")))
                .test_support()
                .w(px(160.))
                .flex_shrink_0()
                .child(Input::new(name).small().aria_label("Name"))
        });
        h_flex()
            .w_full()
            .items_start()
            .gap_2()
            .children(name)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(v_form().small().child(self.told(row, node, &inner, cx))),
            )
            .child(
                Button::new(self.id(place, &format!("-{index}")))
                    .ghost()
                    .small()
                    .icon(assets::IconName::X)
                    .tooltip("Remove this one")
                    .on_click(move |_, window, cx| remove(window, cx)),
            )
            .into_any_element()
    }

    fn rows(
        &self,
        rows: Vec<AnyElement>,
        at: &[usize],
        place: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let add = Self::on(at, Act::Add, cx);
        v_flex()
            .w_full()
            .items_start()
            .gap_2()
            .children(rows)
            .child(
                Button::new(self.id(place, "+"))
                    .ghost()
                    .small()
                    .icon(assets::IconName::Plus)
                    .label("Add")
                    .tooltip("Add another one")
                    .on_click(move |_, window, cx| add(window, cx)),
            )
            .into_any_element()
    }
}

fn join(place: &str, name: &str) -> String {
    match place {
        "" => name.to_string(),
        place => format!("{place}/{name}"),
    }
}

impl Render for SchemaForm {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let node = &self.node;
        // The problems of the whole are above its fields.
        if let Kind::Fields(fields) = &node.kind {
            let problem = self.problem_at("", &node.names(cx));
            v_flex()
                .w_full()
                .gap_2()
                .children(problem.map(|problem| {
                    div()
                        .id(self.id("", "!"))
                        .test_support()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(problem)
                }))
                .child(self.fields(fields, &[], "", cx))
                .into_any_element()
        } else {
            let row = FieldRow::new().child(self.control(node, true, &[], "", cx));
            v_form()
                .small()
                .child(self.told(row, node, "", cx))
                .into_any_element()
        }
    }
}

#[cfg(test)]
#[path = "form/tests.rs"]
mod tests;

//! The components, their attributes, and how they are read from an element of MDX.

use std::collections::BTreeMap;

use markdown::mdast::{AttributeContent, AttributeValue};

/// The attribute with the SQL of a component.
const QUERY: &str = "query";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Component {
    Section,
    Table,
    List,
    Value,
    Details,
}

/// The attributes that a component takes.
struct Spec {
    component: Component,
    name: &'static str,
    /// Texts that it needs.
    texts: &'static [&'static str],
    /// Texts that can be left out.
    optional: &'static [&'static str],
    /// Words without a value, they are there or not.
    words: &'static [&'static str],
}

const fn spec(
    component: Component,
    name: &'static str,
    texts: &'static [&'static str],
    optional: &'static [&'static str],
    words: &'static [&'static str],
) -> Spec {
    Spec {
        component,
        name,
        texts,
        optional,
        words,
    }
}

const ALL: [Spec; 5] = [
    spec(Component::Section, "Section", &["title"], &["id"], &[]),
    spec(Component::Table, "Table", &[QUERY], &[], &[]),
    spec(Component::List, "List", &[QUERY], &[], &["ordered"]),
    spec(Component::Value, "Value", &[QUERY], &[], &[]),
    spec(Component::Details, "Details", &["title"], &[], &["open"]),
];

impl Component {
    /// The component of an element, or what is wrong with its name.
    pub(crate) fn find(name: Option<&str>) -> Result<Self, String> {
        let name = name.unwrap_or_default();
        let known = ALL.iter().find(|it| it.name == name);
        known.map(|it| it.component).ok_or_else(|| {
            let names: Vec<_> = ALL.iter().map(|it| it.name).collect();
            format!("there is no component <{name}>, only {}", names.join(", "))
        })
    }

    pub(crate) fn name(self) -> &'static str {
        self.spec().name
    }

    fn spec(self) -> &'static Spec {
        let of = ALL.iter().find(|it| it.component == self);
        of.expect("each component is in the table")
    }

    /// Whether it has other text and components inside.
    pub(crate) fn has_children(self) -> bool {
        matches!(self, Self::Section | Self::Details)
    }

    /// Reads the attributes, and says all that is wrong with them.
    pub(crate) fn attributes(
        self,
        given: &[AttributeContent],
    ) -> (Attributes, Vec<String>) {
        let Spec {
            name: component,
            texts,
            optional,
            words,
            ..
        } = self.spec();
        let mut read = Attributes::default();
        let mut problems = Vec::new();
        // One whose value is wrong is not missing too.
        let mut wrong = Vec::new();
        for attribute in given {
            let attribute = match attribute {
                AttributeContent::Property(attribute) => attribute,
                AttributeContent::Expression(it) => {
                    problems.push(no_script(&it.value));
                    continue;
                }
            };
            let name = attribute.name.as_str();
            let is_optional = optional.contains(&name);
            let is_text = is_optional || texts.contains(&name);
            if !is_text && !words.contains(&name) {
                let all = texts.iter().chain(*optional).chain(*words);
                let known: Vec<_> = all.copied().collect();
                problems.push(format!(
                    "<{component}> has no attribute {name}, only {}",
                    known.join(", ")
                ));
                continue;
            }
            let value = match &attribute.value {
                Some(AttributeValue::Expression(it)) => {
                    problems.push(no_script(&it.value));
                    wrong.push(name);
                    continue;
                }
                Some(AttributeValue::Literal(value)) => Some(value.trim()),
                None => None,
            };
            let value = match (is_text, value) {
                (true, Some(value)) if !value.is_empty() => value,
                (true, _) if is_optional => {
                    problems.push(format!(
                        "the attribute {name} of <{component}> is empty"
                    ));
                    continue;
                }
                // It is missing, which is said below.
                (true, _) => continue,
                (false, None) => "",
                (false, Some(_)) => {
                    problems.push(format!(
                        "the attribute {name} of <{component}> has no value, it is there or not"
                    ));
                    continue;
                }
            };
            if read.0.insert(name.to_string(), value.to_string()).is_some() {
                problems.push(format!("<{component}> has {name} twice"));
            }
        }
        for name in *texts {
            if !read.has(name) && !wrong.contains(name) {
                problems.push(format!("<{component}> needs the attribute {name}"));
            }
        }
        (read, problems)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Attributes(BTreeMap<String, String>);

impl Attributes {
    pub(crate) fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub(crate) fn title(&self) -> Option<String> {
        self.0.get("title").cloned()
    }

    pub(crate) fn id(&self) -> Option<String> {
        self.0.get("id").cloned()
    }

    pub(crate) fn query(&self) -> Option<String> {
        self.0.get(QUERY).cloned()
    }
}

/// A comment is the only thing that can be in curly brackets.
pub(crate) fn is_comment(script: &str) -> bool {
    let inside = script
        .trim()
        .strip_prefix("/*")
        .and_then(|it| it.strip_suffix("*/"));
    inside.is_some_and(|it| !it.contains("*/"))
}

pub(crate) fn no_script(script: &str) -> String {
    let first = script.trim().lines().next().unwrap_or_default();
    let short: String = first.chars().take(40).collect();
    format!(
        "a template has no JavaScript: {{{short}}}. Data come by a query in SQL, and the bracket \
         itself is written as \\{{"
    )
}

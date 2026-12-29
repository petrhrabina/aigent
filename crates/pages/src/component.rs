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

/// What each component takes: texts, which it needs, and words, which can be left out.
const ALL: [(Component, &str, &[&str], &[&str]); 5] = [
    (Component::Section, "Section", &["title"], &[]),
    (Component::Table, "Table", &[QUERY], &[]),
    (Component::List, "List", &[QUERY], &["ordered"]),
    (Component::Value, "Value", &[QUERY], &[]),
    (Component::Details, "Details", &["title"], &["open"]),
];

impl Component {
    /// The component of an element, or what is wrong with its name.
    pub(crate) fn find(name: Option<&str>) -> Result<Self, String> {
        let name = name.unwrap_or_default();
        let known = ALL.iter().find(|(_, known, ..)| *known == name);
        known.map(|(component, ..)| *component).ok_or_else(|| {
            let names: Vec<_> = ALL.iter().map(|(_, name, ..)| *name).collect();
            format!("there is no component <{name}>, only {}", names.join(", "))
        })
    }

    pub(crate) fn name(self) -> &'static str {
        self.spec().0
    }

    fn spec(
        self,
    ) -> (
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    ) {
        let of = ALL.iter().find(|(component, ..)| *component == self);
        let (_, name, texts, words) = of.expect("each component is in the table");
        (name, texts, words)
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
        let (component, texts, words) = self.spec();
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
            let is_text = texts.contains(&name);
            if !is_text && !words.contains(&name) {
                let known: Vec<_> = texts.iter().chain(words).copied().collect();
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
        for name in texts {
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

//! What a template says about itself, in YAML between two `---` at its start.

use markdown::mdast::Yaml;
use serde::Deserialize;

use domain::PageProblem;

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrontMatter {
    pub(crate) title: Option<String>,
    pub(crate) icon: Option<String>,
    pub(crate) order: Option<i64>,
}

pub(crate) fn read(yaml: &Yaml) -> Result<FrontMatter, PageProblem> {
    let start = yaml.position.as_ref().map_or(1, |it| it.start.line);
    yaml_serde::from_str::<Option<FrontMatter>>(&yaml.value)
        .map(Option::unwrap_or_default)
        .map_err(|error| {
            // Its first line is the one after `---`.
            let line = error.location().map_or(0, |it| it.line());
            PageProblem {
                line: start + line,
                message: format!("the head of the template cannot be read: {error}"),
                query: None,
            }
        })
}

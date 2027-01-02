//! The pages that agents get: those in the context of a step, and those that a run is given. Each is read by its
//! name as Claude has it in threads, see [`Names`]. The files are read anew each time.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use page::{Block, Names, PROJECTS, Problem, Scope, Template};
use record::{Owner, Records};
use serde_json::Value;
use workspace::WorkspaceId;

use crate::given;

/// The most letters that all pages of one run have together, about fifty thousand tokens. Each agent that gets
/// them pays for them, and a page that was cut would mislead it.
const LETTERS: usize = 200_000;

/// What the user can do about a name without its project, as workflows had them before.
const NO_PROJECT: &str = "A run has no project of its own, so the name has to say it, as in \
projects/Invoice export/testing.mdx";

pub(crate) struct Pages {
    pub(crate) records: Records,
    /// The folder of the templates.
    pub(crate) folder: PathBuf,
    pub(crate) workspaces: workspace::LocalStore,
    pub(crate) projects: project::LocalStore,
}

/// The pages that a run was given, as they were at its start.
#[derive(Debug, Default)]
pub(crate) struct Given {
    /// The property of the input that has the page, also deep inside of it, with the name of the page.
    places: Vec<(String, String)>,
    /// By their names, in Markdown.
    pub(crate) texts: BTreeMap<String, String>,
}

impl Given {
    /// The names and the texts of those in these properties, each once.
    pub(crate) fn of(&self, has: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        let places = self.places.iter().filter(|(property, _)| has(property));
        let names: std::collections::BTreeSet<_> =
            places.map(|(_, it)| it).collect();
        let texts = names
            .into_iter()
            .filter_map(|it| self.texts.get_key_value(it));
        texts
            .map(|(name, text)| (name.clone(), text.clone()))
            .collect()
    }
}

/// What is wrong with the name by itself, before it is looked for.
pub(crate) fn problem_of(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("no page is chosen".to_string());
    }
    let id = match Names::split(name) {
        Ok((_, id)) => id,
        Err(error) => return Some(format!("{error}. {NO_PROJECT}")),
    };
    // It is a path on the disk, which must not lead out of the folder.
    let is_plain = |it: &str| !it.is_empty() && !it.starts_with('.');
    let is_template = Path::new(id).extension().is_some_and(|it| it == "mdx");
    let is_page = is_template && id.split('/').all(is_plain);
    (!is_page).then(|| format!("{name} is no name of a page, such as testing.mdx"))
}

impl Pages {
    /// The template of the page, or of its section, and for whom it is.
    pub(crate) fn template(
        &self,
        workspace: &WorkspaceId,
        name: &str,
        section: Option<&str>,
    ) -> Result<(Template, Owner), String> {
        if let Some(problem) = problem_of(name) {
            return Err(problem);
        }
        let names = Names::of(&self.workspaces, &self.projects, workspace);
        let names = names.map_err(|error| in_words(&error))?;
        let (scope, id) = names
            .find(name)
            .map_err(|error| format!("{error}, or it is archived. {NO_PROJECT}"))?;
        let (folder, project) = match scope {
            Scope::Workspace(_) => (self.folder.clone(), None),
            Scope::Project(project) => (self.folder.join(PROJECTS), Some(project)),
        };
        let owner = Owner {
            workspace: workspace.clone(),
            project,
        };
        let source = fs::read_to_string(folder.join(&id));
        let source = source.map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => format!("there is no page {name}"),
            _ => format!("the page {name} cannot be read: {error}"),
        })?;
        let stem = Path::new(&id).file_stem().unwrap_or_default();
        let template = Template::parse(&stem.to_string_lossy(), &source);
        let template = match section {
            Some(id) => template
                .section(id)
                .ok_or_else(|| format!("the page {name} has no section {id}"))?,
            None => template,
        };
        Ok((template, owner))
    }

    /// The page with the data of now, as Claude gets it. One with a mistake is an error, it would be paid for in
    /// vain.
    pub(crate) fn markdown(
        &self,
        workspace: &WorkspaceId,
        name: &str,
        section: Option<&str>,
    ) -> Result<String, String> {
        let (template, owner) = self.template(workspace, name, section)?;
        let queries = self.records.queries(owner);
        let mut queries = queries.map_err(|error| in_words(&error))?;
        let (page, _) = template.evaluate(&mut queries);
        if let Some(problem) = problem_in(&page.blocks) {
            return Err(format!(
                "The page {name} has a mistake on the line {}: {}",
                problem.line, problem.message
            ));
        }
        let text = page::markdown(&page);
        Ok(if page.blocks.is_empty() {
            format!("{text}\n_Nothing is known here yet._")
        } else {
            text
        })
    }

    /// The pages that the input of a run names by its `schema`.
    pub(crate) fn given(
        &self,
        workspace: &WorkspaceId,
        schema: &Value,
        input: &Value,
    ) -> Result<Given, String> {
        let places = given::pages_in(schema, input);
        let (mut texts, mut letters) = (BTreeMap::new(), 0);
        for (_, name) in &places {
            if texts.contains_key(name) {
                continue;
            }
            let text = self.markdown(workspace, name, None);
            let text = text.map_err(|why| {
                // The reason need not say which one it is about.
                format!("The run cannot be given {name}: {why}")
            })?;
            letters += text.chars().count();
            if letters > LETTERS {
                return Err(format!(
                    "The run cannot be given {name}: its pages would have {letters} letters together, and \
                     {LETTERS} is the most"
                ));
            }
            texts.insert(name.clone(), text);
        }
        Ok(Given { places, texts })
    }
}

/// An error with its causes in one sentence.
fn in_words(error: &dyn std::error::Error) -> String {
    let causes = loadable::causes(error);
    let parts = std::iter::once(error.to_string()).chain(causes);
    parts.collect::<Vec<_>>().join(": ")
}

fn problem_in(blocks: &[Block]) -> Option<&Problem> {
    blocks.iter().find_map(|block| match block {
        Block::Problem(problem) => Some(problem),
        Block::Section { blocks, .. } | Block::Details { blocks, .. } => {
            problem_in(blocks)
        }
        _ => None,
    })
}

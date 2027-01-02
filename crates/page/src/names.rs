//! How a page is called outside of the window: by Claude in its tools and by workflows. The page `guides/a.mdx` of
//! a workspace has that as its name, the same one of the project Invoice export is
//! `projects/Invoice export/guides/a.mdx`.

use loadable::Listing;
use project::{ProjectId, Store as _};
use workspace::WorkspaceId;

use crate::{Error, Page, Scope, Source};

/// The first folder in the names of pages of projects. No page of a workspace begins so: on the disk that folder
/// has the templates of projects.
pub const PROJECTS: &str = "projects";

/// Who can be named: a workspace with its projects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Names {
    /// That of the repository.
    pub workspace: WorkspaceId,
    /// With their names, those that are not put away.
    pub projects: Vec<(ProjectId, String)>,
}

/// A page with what it is called by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedPage {
    /// For [`Names::find`].
    pub name: String,
    /// What the user sees.
    pub title: String,
    /// The name of its project, `None` is a page of the workspace.
    pub project: Option<String>,
}

/// The name of a project as one folder in the name of a page. What would end the folder or the quotes around it
/// is written as in an address, and so is `%`, so that two projects never have the same one. Letters outside of
/// ASCII stay as they are, for people and Claude to read them.
fn folder_of(project: &str) -> String {
    let mut folder = String::new();
    for (at, letter) in project.char_indices() {
        let is_hidden = at == 0 && letter == '.';
        if is_hidden || matches!(letter, '/' | '%' | '`') || letter.is_control() {
            let mut bytes = [0; 4];
            let bytes = letter.encode_utf8(&mut bytes).bytes();
            folder.extend(bytes.map(percent_encoding::percent_encode_byte));
        } else {
            folder.push(letter);
        }
    }
    folder
}

impl Names {
    /// Those of the workspace as they are now.
    ///
    /// # Errors
    ///
    /// Fails when there is no such workspace, or when its projects cannot be read.
    pub fn of(
        workspaces: &workspace::LocalStore,
        projects: &project::LocalStore,
        workspace: &WorkspaceId,
    ) -> Result<Self, Error> {
        let main = workspaces.find(workspace)?.cwd;
        let projects = projects.list(&main)?.into_iter();
        let projects = projects.filter(|it| !it.archived);
        Ok(Self {
            workspace: workspace.clone(),
            projects: projects.map(|it| (it.id, it.name)).collect(),
        })
    }

    /// What the names of all pages of this project begin with.
    #[must_use]
    pub fn prefix_of(project: &str) -> String {
        format!("{PROJECTS}/{}/", folder_of(project))
    }

    /// The name of the project in the name of a page, and the id of the page there. It does not say whether there
    /// are such ones.
    ///
    /// # Errors
    ///
    /// [`Error::WhichProject`] when it is a page of a project and does not say which one.
    pub fn split(name: &str) -> Result<(Option<String>, &str), Error> {
        let inner = name.strip_prefix(PROJECTS);
        let Some(inner) = inner.and_then(|it| it.strip_prefix('/')) else {
            return Ok((None, name));
        };
        let (folder, id) = inner
            .split_once('/')
            .ok_or_else(|| Error::WhichProject(name.to_string()))?;
        let project = percent_encoding::percent_decode_str(folder);
        Ok((Some(project.decode_utf8_lossy().into_owned()), id))
    }

    /// Of this name whose page it is, and the id it has there. Whether there is such a page is not known here.
    ///
    /// # Errors
    ///
    /// [`Error::NoProject`], and that of [`Self::split`].
    pub fn find(&self, name: &str) -> Result<(Scope, String), Error> {
        let (wanted, id) = Self::split(name)?;
        let Some(wanted) = wanted else {
            let workspace = Scope::Workspace(self.workspace.clone());
            return Ok((workspace, id.to_string()));
        };
        let projects = self.projects.iter();
        let same = projects.clone().find(|(_, it)| *it == wanted);
        // No two names differ only in the case of letters of ASCII.
        let similar = || {
            let mut projects = projects;
            projects.find(|(_, it)| it.eq_ignore_ascii_case(&wanted))
        };
        let found = same.or_else(similar);
        let (project, _) = found.ok_or(Error::NoProject(wanted))?;
        Ok((Scope::Project(project.clone()), id.to_string()))
    }

    /// All pages that have something to show, those of the workspace first. A project whose pages cannot be read
    /// does not hide the others.
    ///
    /// # Errors
    ///
    /// Fails when the pages of the workspace cannot be read.
    pub fn pages(
        &self,
        source: &dyn Source,
    ) -> Result<Listing<NamedPage, Error>, Error> {
        let named = |pages: Vec<Page>, prefix: &str, project: Option<&String>| {
            let pages = pages.into_iter().map(|page| NamedPage {
                name: format!("{prefix}{}", page.id),
                title: page.title,
                project: project.cloned(),
            });
            pages.collect::<Vec<_>>()
        };
        let workspace = Scope::Workspace(self.workspace.clone());
        let mut found =
            Listing::from(named(source.search(&workspace, "")?, "", None));
        for (id, name) in &self.projects {
            match source.search(&Scope::Project(id.clone()), "") {
                Ok(pages) => {
                    let prefix = Self::prefix_of(name);
                    found.items.extend(named(pages, &prefix, Some(name)));
                }
                Err(error) => found.problems.push(error),
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_a_page_leads_to_one_project() {
        let names = [
            "Invoice export",
            "projects",
            "guides",
            "guides/a",
            "guides%2Fa",
            "Faktury č. 5",
            "..",
            "`a`\nb",
            "100 %",
            "Ž",
            "ž",
        ];
        let id = |name: &str| ProjectId::new(format!("of {name}"));
        let all = Names {
            workspace: WorkspaceId::new("w"),
            projects: names.map(|it| (id(it), it.to_string())).to_vec(),
        };
        let mut folders = std::collections::HashSet::new();
        for name in names {
            let folder = folder_of(name);
            assert!(!folder.contains(['/', '`', '\n']), "{folder}");
            let page = format!("{}a/b.mdx", Names::prefix_of(name));
            let (scope, page) = all.find(&page).unwrap();
            assert_eq!(scope, Scope::Project(id(name)));
            assert_eq!(page, "a/b.mdx");
            assert!(folders.insert(folder), "{name}");
        }
        assert_eq!(folder_of("Faktury č. 5/b"), "Faktury č. 5%2Fb");
        let of = |name: &str| all.find(name).map(|(scope, _)| scope);
        let export = Scope::Project(id("Invoice export"));
        assert_eq!(of("projects/invoice EXPORT/a.mdx").unwrap(), export);
        assert_eq!(of("projects/Invoice%20export/a.mdx").unwrap(), export);
        let workspace = Scope::Workspace(WorkspaceId::new("w"));
        assert_eq!(of("guides/a.mdx").unwrap(), workspace);
        for unknown in ["projects/a.mdx", "projects/nobody/a.mdx"] {
            let error = of(unknown).unwrap_err().to_string();
            assert!(error.contains("no project"), "{error}");
        }
    }
}

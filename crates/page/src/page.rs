//! Pages: what is known of a workspace or a project, drawn by templates of the user.
//!
//! A [`Template`] is a file in MDX: Markdown with components, whose data are queries in SQL. There is
//! no JavaScript in it. For one owner it makes a page as plain data, from which the window makes its
//! views and an agent gets [`markdown()`]. How to write a template is in `docs/pages.md`.
//!
//! A [`Library`] has all templates of one kind, and knows which of their pages have something to show and
//! which may be others after a change. [`LocalPages`] is a [`Source`] over the files of the user and the
//! records, and [`Pages`] has the pages that are in sight.

#![deny(missing_docs)]

mod component;
mod content;
mod error;
mod escape;
mod evaluate;
mod front_matter;
mod library;
mod local;
mod markdown_form;
mod state;
mod template;
mod templates;

use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;
use project::ProjectId;
use workspace::WorkspaceId;

pub use content::{Block, Content, Problem};
pub use error::Error;
pub use escape::escape;
pub use evaluate::{Answers, Reads};
pub use library::{Changed, Library};
pub use local::{Folders, LocalPages};
pub use markdown_form::markdown;
pub use state::{Event, Pages};
pub use template::Template;
pub use templates::Templates;

/// Whose documentation it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Of this workspace.
    Workspace(WorkspaceId),
    /// Of this project.
    Project(ProjectId),
}

/// A page or a folder in a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The path from the root of the documentation, such as `guides/testing.mdx`.
    pub id: String,
    /// What the user sees.
    pub title: String,
    /// The name of an icon of Lucide, if the template says one. It need not exist.
    pub icon: Option<String>,
    /// It has pages in it and is none itself.
    pub is_folder: bool,
}

/// A page that an agent working on the project gets.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextPage {
    /// Whose it is.
    pub scope: Scope,
    /// Never a folder.
    pub page: Page,
}

/// What a source says by itself.
#[derive(Clone, Debug)]
pub enum News {
    /// [`Source::folder`] can have another answer, also for the projects.
    List {
        /// The only workspace whose pages those are, `None` when it can be more of them.
        workspace: Option<WorkspaceId>,
    },
    /// [`Source::follow`] can have another answer than the last time. It comes once, until the page is
    /// asked for again.
    Page {
        /// Whose it is.
        scope: Scope,
        /// That of the page.
        id: String,
    },
    /// Something is wrong with the files as a whole: a schema that cannot be used, records that do not
    /// fit it. Each problem comes once, until it is gone. A mistake in a template is on its page.
    Problems(Vec<Error>),
}

/// Has the pages. Its calls wait for the disk and the database, so they belong to a background thread.
pub trait Source: Send + Sync {
    /// The news from now on. The first who listens hears also of the problems from before.
    fn changed(&self) -> UnboundedReceiver<News>;

    /// The contents of one folder, the root has an empty id. Pages that have nothing to show are left
    /// out, and so are folders of only such pages.
    ///
    /// # Errors
    ///
    /// [`Error::NoFolder`] when there is no such folder. Fails when the data cannot be read.
    fn folder(&self, scope: &Scope, folder: &str) -> Result<Vec<Page>, Error>;

    /// The pages of all folders that have all the words in their titles.
    ///
    /// # Errors
    ///
    /// Fails when the data cannot be read.
    fn search(&self, scope: &Scope, query: &str) -> Result<Vec<Page>, Error>;

    /// The page with the data of now. When it may be another one, [`News::Page`] says so, once for each
    /// call of this.
    ///
    /// # Errors
    ///
    /// [`Error::NoPage`] when there is no such page. Fails when its template or the data cannot be
    /// read.
    fn follow(&self, scope: &Scope, id: &str) -> Result<Content, Error>;

    /// What an agent working on a project gets: the pages of the workspace and then of the project.
    ///
    /// # Errors
    ///
    /// Fails when the pages of the workspace or of the project cannot be read. A subfolder that cannot
    /// be is a problem of the listing.
    fn context(
        &self,
        workspace: &WorkspaceId,
        project: &ProjectId,
    ) -> Result<Listing<ContextPage, Error>, Error> {
        let mut context = Listing::default();
        for scope in [
            Scope::Workspace(workspace.clone()),
            Scope::Project(project.clone()),
        ] {
            let mut folders = vec![String::new()];
            while let Some(folder) = folders.pop() {
                let pages = match self.folder(&scope, &folder) {
                    Ok(pages) => pages,
                    // It was removed since its name was read.
                    Err(Error::NoFolder(_)) if !folder.is_empty() => continue,
                    // A subfolder that cannot be read must not hide the rest of the context.
                    Err(error) if !folder.is_empty() => {
                        context.problems.push(error);
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let mut inner = Vec::new();
                for page in pages {
                    if page.is_folder {
                        inner.push(page.id);
                    } else {
                        let scope = scope.clone();
                        context.items.push(ContextPage { scope, page });
                    }
                }
                // The stack is taken from its end, reversing keeps the order of the tree.
                folders.extend(inner.into_iter().rev());
            }
        }
        Ok(context)
    }
}

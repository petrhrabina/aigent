//! Joins the documentation and the files of the workspace to the common tree.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use diagnostics::Call;
use window::WindowState;

use explorer::{Explorer, Files};
use gpui_kit::App;
use loadable::Listing;
use page::{Page, Scope};
use project::ProjectId;
use search::Searcher;
use workspace::WorkspaceId;

use crate::tree_panel::{Error, Node, NodeIcon, TreeSource};

/// The pages of a workspace and of its projects as one tree. The pages of the workspace have their own ids.
/// Those of a project are in the folder [`folder_of`], and no path of a page begins as that does.
pub struct PageSource {
    /// `None` when the window cannot show them.
    pub source: Option<Arc<dyn page::Source>>,
    /// `None` until a workspace is selected.
    pub workspace: Option<WorkspaceId>,
    /// The projects that are in the tree, with their names.
    pub projects: Vec<(ProjectId, String)>,
}

/// The folder of the project in the tree.
pub fn folder_of(project: &ProjectId) -> String {
    format!("/{project}")
}

/// The project whose folder it is.
pub(crate) fn project_of(folder: &str) -> Option<ProjectId> {
    let project = folder.strip_prefix('/')?;
    (!project.contains('/')).then(|| ProjectId::new(project))
}

/// The row of a page.
pub(crate) fn row_of(scope: &Scope, page: &str) -> String {
    match scope {
        Scope::Workspace(_) => page.to_string(),
        Scope::Project(project) => format!("{}/{page}", folder_of(project)),
    }
}

/// Whose page or folder the row is, and its id there.
pub(crate) fn page_of<'a>(
    workspace: &WorkspaceId,
    row: &'a str,
) -> (Scope, &'a str) {
    let Some(inner) = row.strip_prefix('/') else {
        return (Scope::Workspace(workspace.clone()), row);
    };
    let (project, page) = inner.split_once('/').unwrap_or((inner, ""));
    (Scope::Project(ProjectId::new(project)), page)
}

impl PageSource {
    fn read(
        &self,
        operation: &'static str,
        params: &str,
        scope: &Scope,
        read: impl FnOnce(&dyn page::Source) -> Result<Vec<Page>, page::Error>,
    ) -> Result<Vec<Page>, Error> {
        let Some(source) = &self.source else {
            return Ok(Vec::new());
        };
        let pages = Call::new("page", operation, &format!("{scope:?} {params}"))
            .observe(|| read(source.as_ref()))?;
        Ok(pages)
    }
}

impl TreeSource for PageSource {
    fn read_folder(&self, folder: &str) -> Result<Listing<Node, Error>, Error> {
        let Some(workspace) = &self.workspace else {
            return Ok(Listing::default());
        };
        let (scope, inner) = page_of(workspace, folder);
        let pages =
            self.read("pages", inner, &scope, |it| it.folder(&scope, inner))?;
        let nodes = pages.into_iter().map(|it| page_node(&scope, it, None));
        Ok(nodes.collect::<Vec<_>>().into())
    }

    /// The pages of a project are found by its name too. One project that cannot be read does not hide the
    /// pages of the others.
    fn search(&self, query: &str) -> Result<Listing<Node, Error>, Error> {
        let Some(workspace) = &self.workspace else {
            return Ok(Listing::default());
        };
        let scope = Scope::Workspace(workspace.clone());
        let operation = "search_pages";
        let pages =
            self.read(operation, query, &scope, |it| it.search(&scope, query))?;
        let nodes = pages.into_iter().map(|it| page_node(&scope, it, None));
        let mut found = Listing::from(nodes.collect::<Vec<_>>());

        let query = query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        for (project, name) in &self.projects {
            let scope = Scope::Project(project.clone());
            let pages = self.read(operation, "", &scope, |it| it.search(&scope, ""));
            match pages {
                Ok(pages) => {
                    let pages = pages.into_iter().filter(|it| {
                        let text = format!("{} {name}", it.title).to_lowercase();
                        words.iter().all(|word| text.contains(word))
                    });
                    let nodes = pages.map(|it| page_node(&scope, it, Some(name)));
                    found.items.extend(nodes);
                }
                Err(error) => found.problems.push(error),
            }
        }
        Ok(found)
    }
}

/// How many files a search gives, the best ones.
const MOST_FILES: usize = 200;

/// The files of the main folder of the workspace. Without a workspace the tree is empty.
pub struct FileExplorerSource {
    /// `None` when the window cannot show them.
    files: Option<Arc<dyn Files>>,
    /// Who lists all of them. `None` when the window cannot search.
    searcher: Option<Arc<dyn Searcher>>,
    /// What the user wants to see in no list of files.
    left_out: Vec<String>,
    cwd: Option<PathBuf>,
    /// The paths of all files, from the first search until a file comes or goes.
    paths: Mutex<Option<Arc<Vec<String>>>>,
}

impl FileExplorerSource {
    pub fn new(state: &WindowState, cx: &App) -> Self {
        let explorer = state.explorer().map(|it| it.read(cx));
        let searcher = state.search().map(|it| it.names.read(cx).searcher());
        Self {
            files: explorer.map(Explorer::files),
            searcher,
            left_out: explorer.map_or_default(|it| it.left_out().to_vec()),
            cwd: explorer.and_then(|it| it.cwd().map(PathBuf::from)),
            paths: Mutex::default(),
        }
    }
}

impl TreeSource for FileExplorerSource {
    fn read_folder(&self, folder: &str) -> Result<Listing<Node, Error>, Error> {
        let (Some(cwd), Some(files)) = (&self.cwd, &self.files) else {
            return Ok(Listing::default());
        };
        let params = format!("{} {folder}", cwd.display());
        let read = Call::new("explorer", "files", &params).observe(|| {
            match files.entries(cwd, folder, &self.left_out) {
                // A folder can go after the one above it was read. That is no error: what has made it go
                // is told soon, and then it is not in the tree.
                Err(explorer::Error::NotFound(_)) if !folder.is_empty() => {
                    Ok(Listing::default())
                }
                read => read,
            }
        })?;
        Ok(nodes(read, |file| Node {
            id: file.path,
            title: file.name,
            from: None,
            icon: NodeIcon::OfFile,
            is_folder: file.is_folder,
        }))
    }

    fn search(&self, query: &str) -> Result<Listing<Node, Error>, Error> {
        let (Some(cwd), Some(searcher)) = (&self.cwd, &self.searcher) else {
            return Ok(Listing::default());
        };
        // A search does not wait for another one that reads them.
        let known = || self.paths.lock().unwrap_or_else(PoisonError::into_inner);
        let paths = known().clone();
        let (paths, problems) = if let Some(paths) = paths {
            (paths, Vec::new())
        } else {
            let params = cwd.display().to_string();
            let listing = Call::new("search", "file_paths", &params)
                .observe(|| searcher.paths(cwd, &self.left_out))?;
            let paths = Arc::new(listing.items);
            *known() = Some(paths.clone());
            (
                paths,
                listing.problems.into_iter().map(Error::from).collect(),
            )
        };
        let texts = paths.iter().map(String::as_str);
        let best = fuzzy::best(query.trim(), texts, MOST_FILES);
        Ok(Listing {
            items: best.into_iter().map(|at| found_file(&paths[at])).collect(),
            problems,
        })
    }

    fn forget(&self) {
        *self.paths.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

fn nodes<T, E: Into<Error>>(
    listing: Listing<T, E>,
    node: impl FnMut(T) -> Node,
) -> Listing<Node, Error> {
    Listing {
        items: listing.items.into_iter().map(node).collect(),
        problems: listing.problems.into_iter().map(E::into).collect(),
    }
}

fn page_node(scope: &Scope, page: Page, project: Option<&String>) -> Node {
    Node {
        id: row_of(scope, &page.id),
        from: project.cloned(),
        // A folder has the arrow there.
        icon: if page.is_folder {
            NodeIcon::OfFile
        } else {
            NodeIcon::OfPage(page.icon)
        },
        title: page.title,
        is_folder: page.is_folder,
    }
}

/// There are often more files of one name, so a result shows the folder too.
fn found_file(path: &str) -> Node {
    let title = match path.rsplit_once('/') {
        Some((folder, name)) => format!("{name} – {folder}"),
        None => path.to_string(),
    };
    Node {
        id: path.to_string(),
        title,
        from: None,
        icon: NodeIcon::OfFile,
        is_folder: false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use explorer::Entry;
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};

    use super::*;

    /// Files whose folders have all just gone.
    struct Gone;

    impl Files for Gone {
        fn changed(&self) -> UnboundedReceiver<PathBuf> {
            unbounded().1
        }

        fn watch(&self, _: Option<&Path>) {}

        fn entries(
            &self,
            cwd: &Path,
            folder: &str,
            _: &[String],
        ) -> Result<Listing<Entry, explorer::Error>, explorer::Error> {
            Err(explorer::Error::NotFound(cwd.join(folder)))
        }

        fn lines(
            &self,
            cwd: &Path,
            path: &str,
            _: &[usize],
        ) -> Result<Vec<String>, explorer::Error> {
            Err(explorer::Error::NotFound(cwd.join(path)))
        }
    }

    #[test]
    fn a_folder_that_goes_while_the_tree_is_read_is_no_error() {
        let source = FileExplorerSource {
            files: Some(Arc::new(Gone)),
            searcher: None,
            left_out: Vec::new(),
            cwd: Some("/a".into()),
            paths: Mutex::default(),
        };
        assert!(source.read_folder("src").unwrap().items.is_empty());
        // The folder that is worked over is another matter.
        assert!(source.read_folder("").is_err());
    }
}

//! Joins the documentation and the files of the workspace to the common tree.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use diagnostics::Call;
use window::WindowState;

use explorer::{Explorer, Files};
use gpui_kit::App;
use loadable::Listing;
use page::{Page, Scope};
use search::Searcher;

use crate::tree_panel::{Error, Node, NodeIcon, TreeSource};

pub struct PageSource {
    /// `None` when the window cannot show them.
    pub source: Option<Arc<dyn page::Source>>,
    /// `None` until a workspace or a project is selected.
    pub scope: Option<Scope>,
}

impl PageSource {
    fn read(
        &self,
        operation: &'static str,
        params: &str,
        read: impl FnOnce(&dyn page::Source, &Scope) -> Result<Vec<Page>, page::Error>,
    ) -> Result<Listing<Node, Error>, Error> {
        let (Some(source), Some(scope)) = (&self.source, &self.scope) else {
            return Ok(Listing::default());
        };
        let pages = Call::new("page", operation, &format!("{scope:?} {params}"))
            .observe(|| read(source.as_ref(), scope))?;
        let nodes = pages.into_iter().map(page_node).collect::<Vec<_>>();
        Ok(nodes.into())
    }
}

impl TreeSource for PageSource {
    fn read_folder(&self, folder: &str) -> Result<Listing<Node, Error>, Error> {
        self.read("pages", folder, |it, scope| it.folder(scope, folder))
    }

    fn search(&self, query: &str) -> Result<Listing<Node, Error>, Error> {
        self.read("search_pages", query, |it, scope| it.search(scope, query))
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

fn page_node(page: Page) -> Node {
    Node {
        id: page.id,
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

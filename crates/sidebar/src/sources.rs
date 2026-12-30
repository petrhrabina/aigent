//! Joins the documentation and the files of the backend to the common tree.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use app_state::{AppState, observe};
use diagnostics::Call;
use domain::{Backend, BackendError, ErrorKind, Listing, Page, PageScope};

use explorer::{Explorer, Files};
use gpui_kit::App;
use search::Searcher;

use crate::tree_panel::{Node, NodeIcon, TreeSource};

pub struct PageSource {
    pub backend: Arc<dyn Backend>,
    /// `None` until a workspace or a project is selected.
    pub scope: Option<PageScope>,
}

impl TreeSource for PageSource {
    fn read_folder(&self, folder: &str) -> Result<Listing<Node>, BackendError> {
        let Some(scope) = &self.scope else {
            return Ok(Listing::default());
        };
        let params = format!("{scope:?} {folder}");
        observe(self.backend.as_ref(), "pages", &params, false, |it| {
            it.pages(scope, folder)
        })
        .map(|pages| nodes(pages, page_node))
    }

    fn search(&self, query: &str) -> Result<Listing<Node>, BackendError> {
        let Some(scope) = &self.scope else {
            return Ok(Listing::default());
        };
        let params = format!("{scope:?} {query}");
        observe(
            self.backend.as_ref(),
            "search_pages",
            &params,
            false,
            |it| it.search_pages(scope, query),
        )
        .map(|pages| nodes(pages, page_node))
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
    pub fn new(state: &AppState, cx: &App) -> Self {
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
    fn read_folder(&self, folder: &str) -> Result<Listing<Node>, BackendError> {
        let (Some(cwd), Some(files)) = (&self.cwd, &self.files) else {
            return Ok(Listing::default());
        };
        let params = format!("{} {folder}", cwd.display());
        let read = Call::new("explorer", "files", &params)
            .observe(|| files.entries(cwd, folder, &self.left_out));
        read.map_err(of_files).map(|listing| {
            let files = Listing {
                items: listing.items,
                problems: listing.problems.into_iter().map(of_files).collect(),
            };
            nodes(files, |file| Node {
                id: file.path,
                title: file.name,
                icon: NodeIcon::OfFile,
                is_folder: file.is_folder,
            })
        })
    }

    fn search(&self, query: &str) -> Result<Listing<Node>, BackendError> {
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
                .observe(|| searcher.paths(cwd, &self.left_out))
                .map_err(of_search)?;
            let paths = Arc::new(listing.items);
            *known() = Some(paths.clone());
            (paths, listing.problems.into_iter().map(of_search).collect())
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

/// The tree has one kind of errors for all that it shows.
fn of_files(error: explorer::Error) -> BackendError {
    let message = error.to_string();
    match error {
        explorer::Error::NotFound(_) => {
            BackendError::new(ErrorKind::NotFound, message)
        }
        explorer::Error::Unreadable { source, .. } => {
            BackendError::failed(message, source)
        }
        explorer::Error::NameNotText(_) => {
            BackendError::new(ErrorKind::Failed, message)
        }
    }
}

/// As [`of_files`].
fn of_search(error: search::Error) -> BackendError {
    let message = error.to_string();
    match error {
        search::Error::NoFolder(_) => {
            BackendError::new(ErrorKind::NotFound, message)
        }
        search::Error::Unreadable { source, .. } => {
            BackendError::failed(message, source)
        }
        search::Error::NameNotText(_) => {
            BackendError::new(ErrorKind::Failed, message)
        }
    }
}

fn nodes<T>(listing: Listing<T>, node: impl FnMut(T) -> Node) -> Listing<Node> {
    Listing {
        items: listing.items.into_iter().map(node).collect(),
        problems: listing.problems,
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

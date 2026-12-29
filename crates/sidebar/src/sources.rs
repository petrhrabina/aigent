//! Joins the documentation and the files of the backend to the common tree.

use std::path::PathBuf;
use std::sync::Arc;

use app_state::observe;
use domain::{Backend, BackendError, FileEntry, Listing, Page, PageScope};

use crate::tree_panel::{Node, TreeSource};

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

/// The files of the main folder of the workspace. Without a workspace the tree is empty.
pub struct FileExplorerSource {
    pub backend: Arc<dyn Backend>,
    pub cwd: Option<PathBuf>,
}

impl TreeSource for FileExplorerSource {
    fn read_folder(&self, folder: &str) -> Result<Listing<Node>, BackendError> {
        let Some(cwd) = &self.cwd else {
            return Ok(Listing::default());
        };
        let params = format!("{} {folder}", cwd.display());
        observe(self.backend.as_ref(), "files", &params, false, |it| {
            it.files(cwd, folder)
        })
        .map(|files| {
            nodes(files, |file| Node {
                id: file.path,
                title: file.name,
                is_folder: file.is_folder,
            })
        })
    }

    fn search(&self, query: &str) -> Result<Listing<Node>, BackendError> {
        let Some(cwd) = &self.cwd else {
            return Ok(Listing::default());
        };
        let params = format!("{} {query}", cwd.display());
        observe(
            self.backend.as_ref(),
            "search_files",
            &params,
            false,
            |it| it.search_files(cwd, query),
        )
        .map(|files| nodes(files, found_file))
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
        title: page.title,
        is_folder: page.is_folder,
    }
}

/// There are often more files of one name, so a result shows the folder too.
fn found_file(file: FileEntry) -> Node {
    let title = match file.path.rsplit_once('/') {
        Some((folder, _)) => format!("{} – {folder}", file.name),
        None => file.name,
    };
    Node {
        id: file.path,
        title,
        is_folder: false,
    }
}

//! Where a link in a page or in a Markdown document leads.

use std::path::{Path, PathBuf};

use app_types::markdown_preview::{MarkdownPreviewSource, is_markdown_path};
use markdown::LinkTarget;
use markdown_view::ScrollPlace;

use crate::markdown_host::{line_of_fragment, resolve_path};

/// The folder of the sources of pages in a project.
const SOURCES: &str = "assets/docs";
/// The folder of the files made of them for agents.
const OUTPUT: &str = "docs";

/// What following a link does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Goal {
    /// Shows another document or page, or another place of this one.
    Preview {
        source: MarkdownPreviewSource,
        place: Option<ScrollPlace>,
    },
    /// Opens a file in the editor, at a line counted from 0.
    File { path: PathBuf, line: Option<usize> },
    /// Hands the URL to the operating system.
    Uri(String),
    /// Nothing: the link leads nowhere, or is not opened.
    Nothing,
}

/// What a link is looked up in.
pub(crate) struct Links<'a> {
    /// What has the link.
    pub from: &'a MarkdownPreviewSource,
    /// The folder of its file.
    pub base_dir: Option<&'a Path>,
    pub workspace: Option<&'a Path>,
    /// Whether there is a page with the route.
    pub is_page: &'a dyn Fn(&str) -> bool,
    pub is_file: &'a dyn Fn(&Path) -> bool,
}

impl Links<'_> {
    pub(crate) fn resolve(&self, target: &LinkTarget) -> Goal {
        match target {
            LinkTarget::External { url } => match url.strip_prefix("//") {
                // The system needs a scheme to open it with.
                Some(rest) => Goal::Uri(format!("https://{rest}")),
                None => Goal::Uri(url.clone()),
            },
            LinkTarget::Anchor { fragment } => Goal::Preview {
                source: self.from.clone(),
                place: Some(ScrollPlace::Anchor(fragment.clone())),
            },
            LinkTarget::File { path, fragment } => {
                self.resolve_path(path, fragment.as_deref())
            }
            LinkTarget::Other { .. } | LinkTarget::Empty => Goal::Nothing,
        }
    }

    fn resolve_path(&self, path: &str, fragment: Option<&str>) -> Goal {
        let fragment = fragment.filter(|fragment| !fragment.is_empty());
        let line = fragment.and_then(line_of_fragment);
        let place = match line {
            Some(line) => Some(ScrollPlace::Line(line)),
            None => fragment.map(|anchor| ScrollPlace::Anchor(anchor.to_string())),
        };
        let page = |route: &str| Goal::Preview {
            source: MarkdownPreviewSource::Page(route.to_string()),
            place: place.clone(),
        };
        let from_page = matches!(self.from, MarkdownPreviewSource::Page(_));

        if path.starts_with('/') {
            let route = match path.trim_end_matches('/') {
                "" => "/",
                route => route,
            };
            let is_file = (self.is_file)(Path::new(path));
            // A route nobody knows is asked for all the same: the answer says what is wrong.
            if (self.is_page)(route) || (from_page && !is_file) {
                return page(route);
            }
        }
        // In a page a path can also be one in the project.
        let folders = [self.base_dir, self.workspace.filter(|_| from_page)];
        for folder in folders.into_iter().flatten() {
            let Some(path) = resolve_path(path, Some(folder)) else {
                continue;
            };
            if let Some(workspace) = self.workspace
                && from_page
                && let Some(route) = route_of(workspace, &path)
                && (self.is_page)(&route)
            {
                return page(&route);
            }
            if (self.is_file)(&path) {
                return if is_markdown_path(&path) {
                    Goal::Preview {
                        source: MarkdownPreviewSource::File(path),
                        place,
                    }
                } else {
                    Goal::File { path, line }
                };
            }
        }
        Goal::Nothing
    }
}

/// The route of the page `path` is the source of, by its place in the project. `None` for the
/// source of more pages, whose name has a parameter: `[key].mdx`.
pub(crate) fn route_of_source(workspace: &Path, path: &Path) -> Option<String> {
    let path = path.strip_prefix(workspace.join(SOURCES)).ok()?;
    route_from(path, "mdx").filter(|route| !route.contains('['))
}

/// Where the source of the page with `route` is, unless it is made from a template.
pub(crate) fn source_of_route(workspace: &Path, route: &str) -> PathBuf {
    workspace
        .join(SOURCES)
        .join(format!("{}.mdx", route.trim_start_matches('/')))
}

/// The route `path` stands for in a link: that of a source, with the extension or without, or
/// that of a file made for agents.
fn route_of(workspace: &Path, path: &Path) -> Option<String> {
    if let Ok(source) = path.strip_prefix(workspace.join(SOURCES)) {
        return match source.extension() {
            Some(_) => {
                route_from(source, "mdx").or_else(|| route_from(source, "md"))
            }
            None => Some(format!("/{}", source.to_str()?)),
        };
    }
    route_from(path.strip_prefix(workspace.join(OUTPUT)).ok()?, "md")
}

fn route_from(path: &Path, extension: &str) -> Option<String> {
    let is_one = path.extension().is_some_and(|its| its == extension);
    let route = path.with_extension("");
    is_one.then(|| Some(format!("/{}", route.to_str()?)))?
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use app_types::markdown_preview::MarkdownPreviewSource;
    use markdown::classify_link;
    use markdown_view::ScrollPlace;

    use super::{Goal, Links, route_of_source, source_of_route};

    const FILES: [&str; 5] = [
        "/w/assets/docs/server/storage.mdx",
        "/w/README.md",
        "/w/src/main.ts",
        "/w/notes/a.md",
        "/w/notes/b.md",
    ];

    fn resolve(from: &MarkdownPreviewSource, link: &str) -> Goal {
        let base_dir = match from {
            MarkdownPreviewSource::Page(_) => Path::new("/w/assets/docs/server"),
            _ => Path::new("/w/notes"),
        };
        Links {
            from,
            base_dir: Some(base_dir),
            workspace: Some(Path::new("/w")),
            is_page: &|route| {
                ["/server", "/server/storage", "/workflow", "/tasks/A-1"]
                    .contains(&route)
            },
            is_file: &|path| FILES.iter().any(|file| path == Path::new(file)),
        }
        .resolve(&classify_link(link))
    }

    fn page(route: &str, anchor: Option<&str>) -> Goal {
        Goal::Preview {
            source: MarkdownPreviewSource::Page(route.to_string()),
            place: anchor.map(|anchor| ScrollPlace::Anchor(anchor.to_string())),
        }
    }

    fn document(path: &str) -> Goal {
        Goal::Preview {
            source: MarkdownPreviewSource::File(PathBuf::from(path)),
            place: None,
        }
    }

    #[test]
    fn links_of_a_page_lead_to_pages_and_files_of_the_project() {
        let from = MarkdownPreviewSource::Page("/server/storage".to_string());
        let main = Goal::File {
            path: PathBuf::from("/w/src/main.ts"),
            line: Some(9),
        };
        for (link, goal) in [
            ("/server#ports", page("/server", Some("ports"))),
            ("/tasks/A-1", page("/tasks/A-1", None)),
            ("/server/", page("/server", None)),
            // As its source, as the file for agents, and without an extension.
            ("../workflow.mdx#b%C4%9Bh", page("/workflow", Some("běh"))),
            ("../../../docs/workflow.md", page("/workflow", None)),
            ("storage", page("/server/storage", None)),
            ("#here", page("/server/storage", Some("here"))),
            ("/no/such", page("/no/such", None)),
            ("../../../README.md", document("/w/README.md")),
            ("README.md", document("/w/README.md")),
            ("src/main.ts#L10", main),
            ("no/such.md", Goal::Nothing),
            ("ftp://a", Goal::Nothing),
            ("//a.b/c", Goal::Uri("https://a.b/c".to_string())),
            ("mailto:a@b.c", Goal::Uri("mailto:a@b.c".to_string())),
        ] {
            assert_eq!(resolve(&from, link), goal, "{link}");
        }
    }

    #[test]
    fn links_of_a_document_lead_to_files_beside_it() {
        let from = MarkdownPreviewSource::File(PathBuf::from("/w/notes/a.md"));
        let at_line = Goal::Preview {
            source: MarkdownPreviewSource::File(PathBuf::from("/w/notes/b.md")),
            place: Some(ScrollPlace::Line(2)),
        };
        for (link, goal) in [
            ("b.md", document("/w/notes/b.md")),
            ("b.md#L3", at_line),
            ("/w/README.md", document("/w/README.md")),
            ("/server", page("/server", None)),
            ("/no/such", Goal::Nothing),
            // Only a page looks in the whole project.
            ("src/main.ts", Goal::Nothing),
        ] {
            assert_eq!(resolve(&from, link), goal, "{link}");
        }
    }

    #[test]
    fn a_source_and_its_route_name_each_other() {
        let workspace = Path::new("/w");
        let route = |path: &str| route_of_source(workspace, Path::new(path));
        let source = "/w/assets/docs/server/storage.mdx";
        assert_eq!(route(source).as_deref(), Some("/server/storage"));
        assert_eq!(
            source_of_route(workspace, "/server/storage"),
            Path::new(source)
        );
        assert_eq!(route("/w/assets/docs/tasks/[key].mdx"), None);
        assert_eq!(route("/w/assets/docs/a.md"), None);
        assert_eq!(route("/w/docs/a.mdx"), None);
    }
}

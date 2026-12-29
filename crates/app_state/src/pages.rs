//! The open page: how it is read, how it follows its data, and where its links lead.

use std::error::Error;
use std::sync::Arc;

use diagnostics::BACKEND;
use domain::{BackendError, Feature, Page, PageScope, WorkspaceId};
use gpui_kit::Context;

use crate::data::View;
use crate::{AppState, NoticeLevel, Slot};

/// The end of the names of pages.
const PAGE: &str = ".mdx";

/// The folder of the pages of projects, next to those of workspaces.
const PROJECTS: &str = "projects";

#[derive(Default)]
pub(crate) struct PageRead {
    is_running: bool,
    /// The page has changed since the read began.
    is_stale: bool,
}

/// Where a link in a page leads.
#[derive(Debug, PartialEq)]
enum Target {
    Web,
    /// The path of a page from the folder of all pages.
    Page(String),
    /// The path of a file from the folder that the tools work over, and a line.
    File(String, Option<usize>),
}

/// `from` is the path of the page with the link. `None` is a link that leads nowhere.
fn target_of(link: &str, from: &str) -> Option<Target> {
    if link.contains("://") || link.starts_with("mailto:") {
        return Some(Target::Web);
    }
    // A place in a page or in a file is not looked for, they open at the top.
    let path = link.split('#').next().unwrap_or_default();
    if !path.ends_with(PAGE) {
        let (path, line) = match path.rsplit_once(':') {
            Some((path, line)) => (path, Some(line.parse().ok()?)),
            None => (path, None),
        };
        let path = path.trim_start_matches("./");
        return (!path.is_empty()).then(|| Target::File(path.to_string(), line));
    }
    let mut parts: Vec<_> = from.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(Target::Page(parts.join("/")))
}

impl AppState {
    pub fn open_page(
        &mut self,
        scope: PageScope,
        page: Page,
        cx: &mut Context<Self>,
    ) {
        self.note("open page", format!("{scope:?} {}", page.id));
        self.set_view(View::Page {
            scope,
            id: page.id,
            title: page.title,
        });
        self.reload(Slot::Page, cx);
    }

    /// Opens what a link in the open page leads to: the web, a page by its path from this one, or a file by
    /// its path from the folder that the tools work over.
    pub fn open_link(&mut self, link: &str, cx: &mut Context<Self>) {
        let View::Page { scope, id, .. } = self.data.view.clone() else {
            return;
        };
        self.note("open link", link);
        let from = match &scope {
            PageScope::Workspace(_) => id,
            PageScope::Project(_) => format!("{PROJECTS}/{id}"),
        };
        let target = target_of(link, &from).filter(|target| {
            !matches!(target, Target::File(..)) || self.offers(Feature::Files)
        });
        match target {
            Some(Target::Web) => cx.open_url(link),
            Some(Target::File(path, None)) => self.open_file(path, cx),
            Some(Target::File(path, Some(line))) => {
                self.open_file_at(path, line, cx);
            }
            Some(Target::Page(path)) => {
                let inner = path
                    .strip_prefix(PROJECTS)
                    .and_then(|it| it.strip_prefix('/'));
                let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
                let (scope, id) = match (inner, scope, workspace) {
                    (Some(id), scope @ PageScope::Project(_), _) => {
                        (scope, id.to_string())
                    }
                    (None, _, Some(workspace)) => {
                        (PageScope::Workspace(workspace), path)
                    }
                    // A page of a workspace does not know of which project it would be.
                    _ => return self.leads_nowhere(link, cx),
                };
                let name = id.rsplit('/').next().unwrap_or(&id);
                let page = Page {
                    title: name.trim_end_matches(PAGE).to_string(),
                    id,
                    icon: None,
                    is_folder: false,
                };
                self.open_page(scope, page, cx);
            }
            None => self.leads_nowhere(link, cx),
        }
    }

    fn leads_nowhere(&mut self, link: &str, cx: &mut Context<Self>) {
        let message = format!("{link} is no page, file or address");
        self.show(NoticeLevel::Warning, "The link leads nowhere", message, cx);
    }

    /// Reads the open page. What is in sight stays there until it is done.
    pub(crate) fn read_page(&mut self, cx: &mut Context<Self>) {
        let View::Page { scope, id, .. } = self.data.view.clone() else {
            return;
        };
        self.page_read = PageRead {
            is_running: true,
            is_stale: false,
        };
        let params = format!("{scope:?} {id}");
        self.load(
            Slot::Page,
            "page",
            params,
            false,
            move |backend| backend.page(&scope, &id).map(Arc::new),
            |this, result, cx| {
                let is_stale = this.page_read.is_stale;
                this.page_read = PageRead::default();
                this.data.page = this.loadable("page", result, cx);
                if is_stale {
                    this.read_page(cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn on_page_changed(
        &mut self,
        scope: &PageScope,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let is_open = matches!(
            &self.data.view,
            View::Page { scope: open, id: shown, .. } if open == scope && shown == id
        );
        if !is_open {
            return;
        }
        // A read that runs is not cut off, or a page that changes all the time would never come.
        match self.page_read.is_running {
            true => self.page_read.is_stale = true,
            false => self.read_page(cx),
        }
    }

    pub(crate) fn on_pages_changed(
        &mut self,
        workspace: Option<&WorkspaceId>,
        cx: &mut Context<Self>,
    ) {
        let shown = self.data.workspace.as_ref().map(|it| &it.id);
        if shown.is_none() || workspace.is_some_and(|it| Some(it) != shown) {
            return;
        }
        // The trees of pages load themselves, they see by it that they are old.
        self.data.pages_version += 1;
        if self.data.project.is_some() {
            self.reload(Slot::Context, cx);
        }
        self.changed(cx);
    }

    /// The backend tells each of them once.
    pub(crate) fn on_page_problems(
        &mut self,
        problems: &[BackendError],
        cx: &mut Context<Self>,
    ) {
        for problem in problems {
            let cause = problem as &(dyn Error + 'static);
            tracing::warn!(target: BACKEND, error = cause, "the files of pages have a problem");
            let title = "The pages are not complete";
            self.show(NoticeLevel::Warning, title, problem.message.clone(), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_leads_by_the_folders_of_the_files() {
        let page = |path: &str| Some(Target::Page(path.to_string()));
        let file = |path: &str, line| Some(Target::File(path.to_string(), line));
        for (link, from, expected) in [
            ("https://a.example/b.mdx", "a.mdx", Some(Target::Web)),
            ("mailto:a@b.example", "a.mdx", Some(Target::Web)),
            ("b.mdx", "a.mdx", page("b.mdx")),
            ("./b.mdx#part", "guides/a.mdx", page("guides/b.mdx")),
            ("../b.mdx", "projects/a.mdx", page("b.mdx")),
            ("../../b.mdx", "projects/a.mdx", None),
            ("src/main.rs", "guides/a.mdx", file("src/main.rs", None)),
            ("./src/main.rs:12", "a.mdx", file("src/main.rs", Some(12))),
            ("src/main.rs:x", "a.mdx", None),
            ("#part", "a.mdx", None),
        ] {
            assert_eq!(target_of(link, from), expected, "{link}");
        }
    }
}

//! What the window decides about pages: which is open, and where its links lead.

use std::error::Error;
use std::sync::Arc;

use diagnostics::CALL;
use gpui_kit::{App, Context, Entity};
use loadable::Loadable;
use page::{Content, ContextPage, Page, Pages, Scope};
use serde_json::{Value, json};

use crate::data::View;
use crate::{NoticeLevel, WindowState};

/// The end of the names of pages.
const PAGE: &str = ".mdx";

/// The folder of the pages of projects, next to those of workspaces.
const PROJECTS: &str = "projects";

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
        let (place, number) = match path.rsplit_once(':') {
            Some((place, number)) => (place, Some(number.parse().ok()?)),
            None => (path, None),
        };
        let place = place.trim_start_matches("./");
        return (!place.is_empty()).then(|| Target::File(place.to_string(), number));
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

impl WindowState {
    /// Draws the pages, and tells what is wrong with them.
    pub(crate) fn follow_pages(pages: &Entity<Pages>, cx: &mut Context<Self>) {
        cx.observe(pages, |this, _, cx| this.changed(cx)).detach();
        cx.subscribe(pages, |this, _, event, cx| match event {
            page::Event::Changed => this.schemas_changed(cx),
            page::Event::Problem(problem) => {
                let cause = problem as &(dyn Error + 'static);
                tracing::warn!(target: CALL, error = cause, "the files of pages have a problem");
                let title = "The pages are not complete";
                Self::show(NoticeLevel::Warning, title, problem.to_string(), cx);
            }
            page::Event::Incomplete(problem) => {
                this.report_once("context of agents", problem, cx);
            }
            page::Event::Failed { what, error } => this.report(what, error, cx),
        })
        .detach();
    }

    /// The pages that are in sight. `None` when the window cannot show any.
    #[must_use]
    pub fn pages(&self) -> Option<&Entity<Pages>> {
        self.pages.as_ref()
    }

    /// Whether there is a workspace whose pages can be seen.
    #[must_use]
    pub fn offers_pages(&self) -> bool {
        self.pages.is_some() && self.data.workspace.is_some()
    }

    /// The contents of the open page, `None` when none is open.
    #[must_use]
    pub fn page<'a>(
        &self,
        cx: &'a App,
    ) -> Option<&'a Loadable<Arc<Content>, page::Error>> {
        self.pages.as_ref()?.read(cx).content()
    }

    /// The pages that an agent working on the project gets.
    #[must_use]
    pub fn context<'a>(
        &self,
        cx: &'a App,
    ) -> Option<&'a Loadable<Vec<ContextPage>, page::Error>> {
        Some(self.pages.as_ref()?.read(cx).context())
    }

    /// The pages follow what is in the window.
    pub(crate) fn show_pages(&self, cx: &mut Context<Self>) {
        let Some(pages) = &self.pages else { return };
        let workspace = self.data.workspace.as_ref().map(|it| it.owner().clone());
        let project = self.data.project.clone();
        let open = match &self.data.view {
            View::Page { scope, id, .. } => Some((scope.clone(), id.clone())),
            _ => None,
        };
        pages.update(cx, |pages, cx| {
            pages.show(workspace, project, cx);
            pages.open(open, cx);
        });
    }

    /// For the journal.
    pub(crate) fn pages_snapshot(&self, cx: &App) -> Value {
        let Some(pages) = &self.pages else {
            return Value::Null;
        };
        let pages = pages.read(cx);
        json!({
            "version": pages.version(),
            "open": pages.content().map(Loadable::status),
            "context": pages.context().status(),
        })
    }

    /// Opens a page in the center.
    pub fn open_page(&mut self, scope: Scope, page: Page, cx: &mut Context<Self>) {
        self.note("open page", format!("{scope:?} {}", page.id));
        self.set_view(View::Page {
            scope,
            id: page.id,
            title: page.title,
        });
        self.changed(cx);
    }

    /// Opens what a link in the open page leads to: the web, a page by its path from this one, or a file by
    /// its path from the folder that the tools work over.
    pub fn open_link(&mut self, link: &str, cx: &mut Context<Self>) {
        let View::Page { scope, id, .. } = self.data.view.clone() else {
            return;
        };
        self.note("open link", link);
        let from = match &scope {
            Scope::Workspace(_) => id,
            Scope::Project(_) => format!("{PROJECTS}/{id}"),
        };
        let target = target_of(link, &from).filter(|target| {
            !matches!(target, Target::File(..)) || self.offers_documents()
        });
        match target {
            Some(Target::Web) => cx.open_url(link),
            Some(Target::File(file, None)) => self.open_file(file, cx),
            Some(Target::File(file, Some(number))) => {
                self.open_file_at(file, number, cx);
            }
            Some(Target::Page(path)) => {
                let inner = path
                    .strip_prefix(PROJECTS)
                    .and_then(|it| it.strip_prefix('/'));
                let workspace =
                    self.data.workspace.as_ref().map(|it| it.owner().clone());
                let (scope, id) = match (inner, scope, workspace) {
                    (Some(id), scope @ Scope::Project(_), _) => {
                        (scope, id.to_string())
                    }
                    (None, _, Some(workspace)) => {
                        (Scope::Workspace(workspace), path)
                    }
                    // A page of a workspace does not know of which project it would be.
                    _ => return Self::leads_nowhere(link, cx),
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
            None => Self::leads_nowhere(link, cx),
        }
    }

    fn leads_nowhere(link: &str, cx: &mut Context<Self>) {
        let message = format!("{link} is no page, file or address");
        Self::show(NoticeLevel::Warning, "The link leads nowhere", message, cx);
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

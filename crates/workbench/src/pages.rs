//! The pages of a project, which the bridge makes of their MDX sources: the list of them, and the
//! requests for their content. See `docs/pages.md`.

pub(crate) mod blocks;
pub(crate) mod icon;
pub(crate) mod link;
pub(crate) mod tree;

use std::{
    cell::{Cell, RefCell},
    fmt,
    path::{Path, PathBuf},
    rc::Rc,
};

use app_types::markdown_preview::MarkdownPreviewSource;
use bridge::{
    Method, RpcError,
    docs::{Audience, Changed, Page, PageInfo, Pages, Render},
};
use common::CommonData;
use floem::reactive::{
    Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use serde_json::Value;

use crate::bridge::BridgeData;

/// The service of the bridge.
const DOCS: &str = "docs";
/// The code of the answer about a page that does not exist.
const DOES_NOT_EXIST: i64 = -32001;

/// Why there is no page to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// The settings name no program for the bridge.
    NotSetUp,
    /// The bridge runs and has no pages for this project.
    NotOffered,
    /// There is no page with the route.
    NoSuchPage(String),
    /// The bridge could not be started, ended or refused; the text says why.
    Failed(String),
}

impl Trouble {
    pub(crate) fn title(&self) -> &'static str {
        match self {
            Self::NotSetUp => "The bridge is not set up",
            Self::NotOffered => "This project has no pages",
            Self::NoSuchPage(_) => "There is no such page",
            Self::Failed(_) => "The bridge did not answer",
        }
    }

    /// What happened and what to do about it.
    pub(crate) fn advice(&self) -> String {
        match self {
            Self::NotSetUp => "Pages are made by the bridge, a program of the project \
                 Builders. Set its command in the settings, in [bridge]."
                .to_string(),
            Self::NotOffered => "The bridge runs and offers no pages here. They are made \
                 of the MDX files in assets/docs of a project that has a generator for them."
                .to_string(),
            Self::NoSuchPage(message) => message.clone(),
            Self::Failed(message) => {
                format!("{message}\nTry it again once the cause is gone.")
            }
        }
    }
}

impl From<RpcError> for Trouble {
    fn from(err: RpcError) -> Self {
        if err.code == DOES_NOT_EXIST {
            Self::NoSuchPage(err.message)
        } else {
            Self::Failed(err.message)
        }
    }
}

/// What is known of the list of pages.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum List {
    /// Nobody has needed it yet.
    NotAsked,
    Loading,
    Ready(Rc<Vec<PageInfo>>),
    Failed(Trouble),
}

type OnList = Box<dyn FnOnce(Result<Rc<Vec<PageInfo>>, Trouble>)>;

/// The pages of the project of a window tab.
#[derive(Clone)]
pub struct PagesData {
    common: Rc<CommonData>,
    bridge: BridgeData,
    /// Whether the settings name a program for the bridge.
    pub(crate) set_up: Memo<bool>,
    pub(crate) list: RwSignal<List>,
    /// The titles by route, of the list and of the pages that were shown.
    titles: RwSignal<im::HashMap<String, String>>,
    /// How many times each page has changed.
    changes: RwSignal<im::HashMap<String, u64>>,
    waiting: Rc<RefCell<Vec<OnList>>>,
    is_list_old: Rc<Cell<bool>>,
}

impl fmt::Debug for PagesData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PagesData").finish_non_exhaustive()
    }
}

impl PagesData {
    pub(crate) fn new(
        cx: Scope,
        common: Rc<CommonData>,
        bridge: BridgeData,
    ) -> Self {
        let set_up = {
            let bridge = bridge.clone();
            cx.create_memo(move |_| bridge.is_set_up())
        };
        let pages = Self {
            common,
            bridge,
            set_up,
            list: cx.create_rw_signal(List::NotAsked),
            titles: cx.create_rw_signal(im::HashMap::new()),
            changes: cx.create_rw_signal(im::HashMap::new()),
            waiting: Rc::default(),
            is_list_old: Rc::default(),
        };
        {
            let this = pages.clone();
            pages
                .bridge
                .on_docs_changed(move |changed| this.changed(changed));
        }
        pages
    }

    /// Whether the project can have pages, as far as is known. Tracked.
    pub(crate) fn may_have_pages(&self) -> bool {
        self.set_up.get() && self.bridge.offers(DOCS) != Some(false)
    }

    /// Whether the bridge runs and has said that it offers no pages here.
    pub(crate) fn are_not_offered(&self) -> bool {
        self.bridge.offers(DOCS) == Some(false)
    }

    /// How many times the bridge has ended without being asked to. What it had made does not
    /// follow the sources any more. Tracked.
    pub(crate) fn bridge_ended(&self) -> u32 {
        self.bridge.ended.get()
    }

    pub(crate) fn workspace(&self) -> Option<&Path> {
        self.common.workspace.path.as_deref()
    }

    /// Sends a request of the service `docs`, once the bridge has said that it has it.
    fn ask<M: Method + 'static>(
        &self,
        params: M,
        done: impl FnOnce(Result<M::Result, Trouble>) + 'static,
    ) {
        if !self.set_up.get_untracked() {
            return done(Err(Trouble::NotSetUp));
        }
        let bridge = self.bridge.clone();
        // The first time this starts the bridge. Then it costs nothing: the answer is what it
        // said at its start.
        self.bridge.introduce(move |info| match info {
            Err(err) => done(Err(Trouble::Failed(err.message))),
            Ok(info) if !info.services.iter().any(|service| service == DOCS) => {
                done(Err(Trouble::NotOffered))
            }
            Ok(_) => bridge
                .request(&params, move |answer| done(answer.map_err(Trouble::from))),
        });
    }

    /// Asks for the page with `route` as `audience` gets it.
    pub(crate) fn render(
        &self,
        route: &str,
        audience: Audience,
        done: impl FnOnce(Result<Page, Trouble>) + 'static,
    ) {
        let titles = self.titles;
        let params = Render {
            route: route.to_string(),
            audience,
        };
        let route = route.to_string();
        self.ask(params, move |answer| {
            done(answer.map(|rendered| {
                let title = rendered.page.title.clone();
                if titles.with_untracked(|titles| titles.get(&route) != Some(&title))
                {
                    titles.update(|titles| {
                        titles.insert(route, title);
                    });
                }
                rendered.page
            }))
        });
    }

    /// Sends the request of an action of a page. Those of other services are refused: a page is
    /// content, and must not reach the agent.
    pub(crate) fn act(
        &self,
        method: &str,
        params: &str,
        done: impl FnOnce(Result<(), String>) + 'static,
    ) {
        if !is_allowed_in_action(method) {
            tracing::warn!("a page asks for `{method}`, which it may not");
            return done(Err(format!("A page may not ask for “{method}”.")));
        }
        let params: Value = match serde_json::from_str(params) {
            Ok(params) => params,
            Err(err) => return done(Err(err.to_string())),
        };
        self.bridge.request_by_name(method, params, move |answer| {
            done(answer.map(|_| ()).map_err(|err| err.message))
        });
    }

    /// Asks for the list of pages, if nobody has yet.
    pub(crate) fn need_list(&self) {
        if self.list.with_untracked(|list| *list == List::NotAsked) {
            self.load_list(|_| {});
        }
    }

    /// Asks for the list of pages and calls `done` with it. The list there was stays until the
    /// answer.
    pub(crate) fn load_list(
        &self,
        done: impl FnOnce(Result<Rc<Vec<PageInfo>>, Trouble>) + 'static,
    ) {
        self.waiting.borrow_mut().push(Box::new(done));
        if self.waiting.borrow().len() > 1 {
            return;
        }
        if !self
            .list
            .with_untracked(|list| matches!(list, List::Ready(_)))
        {
            self.list.set(List::Loading);
        }
        self.ask_for_list();
    }

    fn ask_for_list(&self) {
        self.is_list_old.set(false);
        let pages = self.clone();
        self.ask(Pages {}, move |answer| {
            if pages.is_list_old.get() {
                return pages.ask_for_list();
            }
            let answer = answer.map(|list| Rc::new(list.pages));
            match &answer {
                Ok(list) => {
                    pages.titles.update(|titles| {
                        for page in list.iter() {
                            titles.insert(page.route.clone(), page.title.clone());
                        }
                    });
                    pages.list.set(List::Ready(list.clone()));
                }
                Err(trouble) => pages.list.set(List::Failed(trouble.clone())),
            }
            for done in pages.waiting.take() {
                done(answer.clone());
            }
        });
    }

    fn changed(&self, changed: Changed) {
        self.changes.update(|changes| {
            for route in changed.routes {
                *changes.entry(route).or_default() += 1;
            }
        });
        if changed.pages_changed {
            if self.waiting.borrow().is_empty() {
                self.load_list(|_| {});
            } else {
                // The answer on its way can be from before the change.
                self.is_list_old.set(true);
            }
        }
    }

    /// How many times the page has changed. Tracked.
    pub(crate) fn changes_of(&self, route: &str) -> u64 {
        self.changes
            .with(|changes| changes.get(route).copied().unwrap_or(0))
    }

    /// The title of the page, once it is known. Tracked.
    pub(crate) fn title(&self, route: &str) -> Option<String> {
        self.titles.with(|titles| titles.get(route).cloned())
    }

    /// The icon of the page. Tracked.
    pub(crate) fn icon(&self, route: &str) -> &'static str {
        self.list.track();
        icon::page_icon(self.info(route).and_then(|page| page.icon).as_deref())
    }

    /// What the list says of the page, untracked.
    pub(crate) fn info(&self, route: &str) -> Option<PageInfo> {
        self.list.with_untracked(|list| match list {
            List::Ready(list) => {
                list.iter().find(|page| page.route == route).cloned()
            }
            _ => None,
        })
    }

    /// The file the page is made of. Untracked.
    pub(crate) fn source_of(&self, route: &str) -> Option<PathBuf> {
        match self.info(route) {
            Some(info) => Some(info.source),
            None => Some(link::source_of_route(self.workspace()?, route)),
        }
    }

    /// What the preview of a document shows: its page for the source of one, otherwise the
    /// document. Tracked.
    pub(crate) fn preview_of(
        &self,
        source: MarkdownPreviewSource,
    ) -> MarkdownPreviewSource {
        let route = match &source {
            MarkdownPreviewSource::File(path) => self.route_of_file(path),
            _ => None,
        };
        route.map_or(source, MarkdownPreviewSource::Page)
    }

    fn route_of_file(&self, path: &Path) -> Option<String> {
        let route = link::route_of_source(self.workspace()?, path)?;
        // Told by the path, for the list can be older than the file.
        self.may_have_pages().then_some(route)
    }

    /// Tracks what [`Self::render`] depends on besides the page: the settings of the bridge.
    pub(crate) fn track_settings(&self) {
        self.set_up.track();
    }
}

/// Whether an action of a page may send `method`.
fn is_allowed_in_action(method: &str) -> bool {
    ["workflow/", "docs/"]
        .iter()
        .any(|service| method.starts_with(service))
}

#[cfg(test)]
mod tests {
    use bridge::RpcError;

    use super::{Trouble, is_allowed_in_action};

    #[test]
    fn an_action_reaches_the_workflows_and_the_pages_only() {
        for method in ["workflow/start", "docs/build"] {
            assert!(is_allowed_in_action(method), "{method}");
        }
        for method in ["agent/prompt", "initialize", "docs", "workflows/a", ""] {
            assert!(!is_allowed_in_action(method), "{method}");
        }
    }

    #[test]
    fn a_page_that_does_not_exist_is_told_from_a_failure() {
        let trouble = |code| Trouble::from(RpcError::new(code, "Why"));
        assert_eq!(trouble(-32001), Trouble::NoSuchPage("Why".to_string()));
        assert_eq!(trouble(-32000), Trouble::Failed("Why".to_string()));
    }
}

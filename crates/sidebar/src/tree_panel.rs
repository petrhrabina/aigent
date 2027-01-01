//! A tree with search, common to the documentation and the files. The contents of a folder are
//! loaded when it is first expanded, and only the rows in sight are drawn.

use loadable::Listing;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use diagnostics::Failure;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt, h_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    menu::PopupMenu,
    tree::{TreeEntry, TreeEvent, TreeItem, TreeState, tree},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, IntoElement,
    ParentElement, Render, ScrollStrategy, SharedString, Styled, Task, Window, div,
    px,
};
use window::update;

/// The id of the root folder.
const ROOT: &str = "";

/// How long it waits for the next letter before it searches.
const SEARCH_DELAY: Duration = Duration::from_millis(150);

/// The folder that `path` is in.
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or(ROOT, |(folder, _)| folder)
}

/// What is before the title.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeIcon {
    /// The one of the kind of the file, a folder has the arrow there.
    OfFile,
    /// The one with this name, `None` is the usual one of a page.
    OfPage(Option<String>),
}

/// A row of the tree.
pub struct Node {
    /// The path from the root, it is unique.
    pub id: String,
    pub title: String,
    /// Of what it is, when a result of a search does not say it by its title.
    pub from: Option<String>,
    pub icon: NodeIcon,
    pub is_folder: bool,
}

impl Node {
    fn label(&self) -> String {
        match &self.from {
            Some(from) => format!("{} – {from}", self.title),
            None => self.title.clone(),
        }
    }
}

type Draw = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type Menu =
    Rc<dyn Fn(&str, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// A part of the tree with a title, below the root of the source. Its folders are known, what is in them gives
/// the source.
pub struct Section {
    pub title: &'static str,
    /// The buttons at the end of the title.
    pub buttons: Draw,
    /// What can be done with the folder of this id.
    pub menu: Menu,
    /// Folders of the root.
    pub folders: Vec<Node>,
    /// What is said in place of the folders. The user can retry what has failed.
    pub instead: Option<Result<&'static str, String>>,
}

/// Why a tree could not be read, in the words of whose data it shows.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Files(#[from] explorer::Error),
    #[error(transparent)]
    Search(#[from] search::Error),
    #[error(transparent)]
    Pages(#[from] page::Error),
}

impl Failure for Error {
    fn is_refusal(&self) -> bool {
        match self {
            Self::Files(error) => error.is_refusal(),
            Self::Search(error) => error.is_refusal(),
            Self::Pages(error) => error.is_refusal(),
        }
    }
}

/// Where the tree takes its data from. Is called in the background, so it may read the disk. TS:
/// `interface TreeSource`.
pub trait TreeSource: Send + Sync {
    /// The contents of one folder, the root has an empty id.
    fn read_folder(&self, folder: &str) -> Result<Listing<Node, Error>, Error>;
    /// The pages or files of all folders.
    fn search(&self, query: &str) -> Result<Listing<Node, Error>, Error>;
    /// The data have changed, so what it keeps of them is old.
    fn forget(&self) {}
}

pub enum TreePanelEvent {
    /// The user clicked on the main page above the tree.
    OpenHome,
    /// The user clicked on the error in place of the folders of the section.
    RetrySection,
    /// The user clicked on a row that is no folder.
    Open { id: String, title: String },
    /// The user expanded or collapsed a folder or searches for something, only for the record of
    /// actions.
    Used {
        action: &'static str,
        detail: String,
    },
    /// Something could not be read.
    Failed(Error),
}

/// The end of the id of a row that stands in place of the contents of a folder that cannot be read.
const FAILED: &str = "#failed";

/// The ids of the rows of the section that are no folders.
const TITLE: &str = "#section";
const INSTEAD: &str = "#instead";

pub struct TreePanel {
    source: Arc<dyn TreeSource>,
    search: Entity<InputState>,
    is_searchable: bool,
    /// The results of a search. `None` when nothing is searched for and the tree is shown.
    results: Option<Vec<Node>>,
    /// The search that runs, a new one takes its place and that ends it.
    searching: Option<Task<()>>,
    tree: Entity<TreeState>,
    /// The icons of the rows by their ids.
    icons: Rc<HashMap<SharedString, Icon>>,
    /// The contents of the folders already loaded. They are loaded again only once they are old.
    folders: HashMap<String, Vec<Node>>,
    /// The folders that were loaded before the last change of the data. They stay in sight until
    /// they are loaded again.
    old: HashSet<String>,
    /// The folders that could not be loaded.
    failed: HashSet<String>,
    /// Why the root could not be loaded, as the user was told. It is loaded again after each change of the
    /// data, and the same reason is no news until it could be loaded or the user has asked again.
    told: Option<String>,
    /// The search failed, so the results are not complete.
    search_error: Option<String>,
    /// The folders that are being loaded.
    loading: HashMap<String, Task<()>>,
    expanded: HashSet<String>,
    /// The id of the open page or file.
    selected: Option<String>,
    section: Option<Section>,
    /// The title of the main page, which stands above the tree and is not from `source`.
    home: Option<&'static str>,
    is_home_open: bool,
}

impl EventEmitter<TreePanelEvent> for TreePanel {}

impl TreePanel {
    pub fn new(
        placeholder: &'static str,
        source: Arc<dyn TreeSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let tree = cx.new(|cx| TreeState::new(cx));

        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.start_search(cx);
            }
        })
        .detach();

        cx.subscribe(&tree, |this, _, event: &TreeEvent, cx| match event {
            TreeEvent::Expanded(folder) => {
                Self::used("expand folder", folder, cx);
                this.expanded.insert(folder.to_string());
                this.load(folder.to_string(), cx);
            }
            TreeEvent::Collapsed(folder) => {
                Self::used("collapse folder", folder, cx);
                this.expanded.remove(folder.as_ref());
                // The click has marked the folder.
                this.mark(cx);
            }
        })
        .detach();

        Self {
            source,
            search,
            is_searchable: true,
            results: None,
            searching: None,
            tree,
            icons: Rc::default(),
            folders: HashMap::new(),
            old: HashSet::new(),
            failed: HashSet::new(),
            told: None,
            search_error: None,
            loading: HashMap::new(),
            expanded: HashSet::new(),
            selected: None,
            section: None,
            home: None,
            is_home_open: false,
        }
    }

    /// Without the field, for a source that cannot search.
    pub(crate) fn searchable(mut self, is_searchable: bool) -> Self {
        self.is_searchable = is_searchable;
        self
    }

    pub(crate) fn with_home(mut self, title: &'static str) -> Self {
        self.home = Some(title);
        self
    }

    /// Marks the main page.
    pub(crate) fn set_home_open(&mut self, is_open: bool, cx: &mut Context<Self>) {
        if self.is_home_open == is_open {
            return;
        }
        self.is_home_open = is_open;
        cx.notify();
    }

    /// Marks the row of what is in the center, `None` marks none.
    pub(crate) fn set_open(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.selected != id {
            self.selected = id;
            self.mark(cx);
        }
    }

    fn mark(&self, cx: &mut Context<Self>) {
        let selected = self.selected.clone().map(SharedString::from);
        self.tree.update(cx, |tree, cx| {
            let index = selected.and_then(|id| tree.index_of(&id));
            tree.set_selected_index(index, cx);
        });
    }

    /// Shows this section in place of the one before, over a source that knows its folders.
    pub(crate) fn set_section(
        &mut self,
        source: Arc<dyn TreeSource>,
        section: Section,
        cx: &mut Context<Self>,
    ) {
        self.source = source;
        self.section = Some(section);
        self.load_inner(ROOT, cx);
        if self.results.is_some() {
            self.start_search(cx);
        }
        self.update_tree(cx);
    }

    /// Expands a folder of the section and scrolls to it. A search ends.
    pub(crate) fn unfold(
        &mut self,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search.read(cx).value().is_empty() {
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
        }
        self.searching = None;
        self.results = None;
        self.search_error = None;
        self.expanded.insert(folder.to_string());
        self.load(folder.to_string(), cx);
        self.update_tree(cx);
        let folder = SharedString::from(folder.to_string());
        self.tree.update(cx, |tree, _| {
            if let Some(index) = tree.index_of(&folder) {
                tree.scroll_to_item(index, ScrollStrategy::Top);
            }
        });
    }

    /// The row of the main page, it looks like the rows of the tree below it.
    fn home_row(
        &self,
        title: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        ListItem::new("home")
            .w_full()
            .rounded(cx.theme().radius)
            .text_sm()
            .px_2()
            .when(self.is_home_open, |this| this.bg(cx.theme().sidebar_accent))
            .child(
                h_flex()
                    .gap_1()
                    .child(Icon::new(IconName::LayoutDashboard).size_4())
                    .child(title),
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(TreePanelEvent::OpenHome)))
    }

    /// Loads the root when the panel is shown for the first time. One that failed waits for the user
    /// to retry it: this is called after each change of the state, which the failure is too.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if !self.failed.contains(ROOT) {
            self.load(ROOT.to_string(), cx);
        }
    }

    /// Changes the data, such as after a switch of the workspace. The tree begins from the root
    /// again.
    pub(crate) fn set_source(
        &mut self,
        source: Arc<dyn TreeSource>,
        cx: &mut Context<Self>,
    ) {
        self.source = source;
        self.folders.clear();
        self.old.clear();
        self.failed.clear();
        self.told = None;
        // Dropping the tasks ends them, so the old workspace does not overwrite the new one.
        self.loading.clear();
        self.expanded.clear();
        self.selected = None;
        self.start_search(cx);
    }

    /// Loads again what is seen of the tree, because the data have changed. The expanded folders and
    /// the selection stay. A folder that is closed is loaded when the user expands it.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.source.forget();
        // What is being loaded could have been read before the change.
        self.loading.clear();
        let expanded = &self.expanded;
        self.folders
            .retain(|folder, _| folder == ROOT || expanded.contains(folder));
        self.old = self.folders.keys().cloned().collect();
        // The others follow once the folder above them says that they are still there.
        self.load(ROOT.to_string(), cx);
    }

    /// After the contents of `folder` were read: forgets the folders in it that are gone, and loads
    /// those that are expanded.
    fn load_inner(&mut self, folder: &str, cx: &mut Context<Self>) {
        let is_inner = |path: &str| parent(path) == folder && path != ROOT;
        // The root need not be read yet, or cannot be.
        let is_read = self.folders.contains_key(folder);
        let of_section = self.section.iter().flat_map(|it| &it.folders);
        let of_section: HashSet<_> = of_section.map(|it| it.id.clone()).collect();
        let nodes = self.folders.get(folder).map_or(&[][..], Vec::as_slice);
        let there: HashSet<String> = nodes
            .iter()
            .filter(|node| node.is_folder)
            .map(|node| node.id.clone())
            .collect();
        let is_gone = |path: &str| {
            let mut above = Some(path);
            while let Some(path) = above.filter(|path| *path != ROOT) {
                if is_inner(path) {
                    return !there.contains(path) && !of_section.contains(path);
                }
                above = Some(parent(path));
            }
            false
        };
        if is_read {
            self.folders.retain(|path, _| !is_gone(path));
            self.old.retain(|path| !is_gone(path));
            self.failed.retain(|path| !is_gone(path));
            self.expanded.retain(|path| !is_gone(path));
        }

        // One that failed waits for the user to retry it, or each change would report it again.
        let inner: Vec<_> = self
            .expanded
            .iter()
            .filter(|path| is_inner(path) && !self.failed.contains(*path))
            .filter(|path| is_read || of_section.contains(*path))
            .cloned()
            .collect();
        for folder in inner {
            self.load(folder, cx);
        }
    }

    fn load(&mut self, folder: String, cx: &mut Context<Self>) {
        let is_new =
            self.folders.contains_key(&folder) && !self.old.contains(&folder);
        if is_new || self.loading.contains_key(&folder) {
            return;
        }

        self.failed.remove(&folder);
        let source = self.source.clone();
        let task = cx.spawn({
            let folder = folder.clone();
            async move |this, cx| {
                let nodes = cx
                    .background_spawn({
                        let folder = folder.clone();
                        async move { source.read_folder(&folder) }
                    })
                    .await;

                update(&this, cx, |this, cx| {
                    this.loading.remove(&folder);
                    this.old.remove(&folder);
                    match nodes {
                        Ok(nodes) => {
                            if folder == ROOT {
                                this.told = None;
                            }
                            Self::report(nodes.problems, cx);
                            this.folders.insert(folder.clone(), nodes.items);
                            this.load_inner(&folder, cx);
                        }
                        Err(error) => {
                            let why = Some(error.to_string());
                            if folder != ROOT || this.told != why {
                                Self::report([error], cx);
                            }
                            this.folders.remove(&folder);
                            this.failed.insert(folder.clone());
                            if folder == ROOT {
                                this.told = why;
                                // The section does not need it.
                                this.load_inner(ROOT, cx);
                            }
                        }
                    }
                    this.update_tree(cx);
                });
            }
        });
        self.loading.insert(folder, task);
        self.update_tree(cx);
    }

    /// Searches in the background by the text of the field. With an empty field the tree comes
    /// back.
    fn start_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        if query.trim().is_empty() {
            self.searching = None;
            self.results = None;
            self.search_error = None;
            self.update_tree(cx);
            return;
        }

        let source = self.source.clone();
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let results = cx
                .background_spawn(async move { source.search(&query) })
                .await;

            update(&this, cx, |this, cx| {
                this.searching = None;
                // What the user searches for is not written down.
                Self::used("search", "", cx);
                this.search_error = results.as_ref().err().map(Error::to_string);
                let results = results.unwrap_or_else(|error| Listing {
                    items: Vec::new(),
                    problems: vec![error],
                });
                Self::report(results.problems, cx);
                this.results = Some(results.items);
                this.update_tree(cx);
            });
        }));
    }

    /// Makes the tree of the loaded folders, or a flat list of results when searching.
    fn update_tree(&mut self, cx: &mut Context<Self>) {
        let items = match &self.results {
            None => {
                let mut items = self.tree_items(ROOT);
                items.extend(self.section_items());
                items
            }
            Some(results) => results
                .iter()
                .map(|node| TreeItem::new(node.id.clone(), node.label()))
                .collect(),
        };

        let nodes = self.folders.values().flatten();
        let nodes = nodes.chain(self.results.iter().flatten());
        let icons = nodes.filter_map(|node| {
            let name = match &node.icon {
                NodeIcon::OfFile => return None,
                NodeIcon::OfPage(name) => name.as_deref(),
            };
            let icon = ui::icon_named(name, IconName::File, cx);
            Some((SharedString::from(node.id.clone()), icon))
        });
        let failed = Icon::new(IconName::TriangleAlert);
        let failed = [(SharedString::from(INSTEAD), failed)];
        self.icons = Rc::new(icons.chain(failed).collect());

        let selected = self.selected.clone().map(SharedString::from);
        self.tree.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            // New items clear the selection, we return it by the id.
            let index = selected.and_then(|id| tree.index_of(&id));
            tree.set_selected_index(index, cx);
        });
        cx.notify();
    }

    fn used(action: &'static str, detail: &str, cx: &mut Context<Self>) {
        cx.emit(TreePanelEvent::Used {
            action,
            detail: detail.to_string(),
        });
    }

    fn report(errors: impl IntoIterator<Item = Error>, cx: &mut Context<Self>) {
        for error in errors {
            cx.emit(TreePanelEvent::Failed(error));
        }
    }

    fn section_items(&self) -> Vec<TreeItem> {
        let Some(section) = &self.section else {
            return Vec::new();
        };
        let title = TreeItem::new(TITLE, section.title).disabled(true);
        let instead = section.instead.as_ref().map(|it| match it {
            Ok(why) => TreeItem::new(INSTEAD, *why).disabled(true),
            Err(error) => TreeItem::new(INSTEAD, format!("{error}, click to retry")),
        });
        let folders = section.folders.iter().map(|it| self.item(it));
        [title].into_iter().chain(instead).chain(folders).collect()
    }

    fn tree_items(&self, folder: &str) -> Vec<TreeItem> {
        if self.failed.contains(folder) {
            let id = format!("{folder}{FAILED}");
            return vec![TreeItem::new(id, "Cannot be read, click to retry")];
        }
        let Some(nodes) = self.folders.get(folder) else {
            let id = format!("{folder}#loading");
            return vec![TreeItem::new(id, "Loading…").disabled(true)];
        };

        if nodes.is_empty() && folder != ROOT && self.section.is_some() {
            let id = format!("{folder}#empty");
            return vec![TreeItem::new(id, "No pages").disabled(true)];
        }
        nodes.iter().map(|it| self.item(it)).collect()
    }

    fn item(&self, node: &Node) -> TreeItem {
        let item = TreeItem::new(node.id.clone(), node.title.clone());
        if !node.is_folder {
            return item;
        }
        let is_expanded = self.expanded.contains(&node.id);
        let item = item.folder(true).expanded(is_expanded);
        // A closed folder that is not loaded stays empty, it gets its contents when it is expanded.
        if is_expanded || self.folders.contains_key(&node.id) {
            item.children(self.tree_items(&node.id))
        } else {
            item
        }
    }

    fn select(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        if id == INSTEAD {
            return cx.emit(TreePanelEvent::RetrySection);
        }
        if let Some(folder) = id.strip_suffix(FAILED) {
            Self::used("retry folder", folder, cx);
            self.told = None;
            return self.load(folder.to_string(), cx);
        }
        let nodes = self.folders.values().flatten();
        let mut nodes = nodes.chain(self.results.iter().flatten());
        let Some(node) = nodes.find(|it| it.id == **id) else {
            return;
        };
        cx.emit(TreePanelEvent::Open {
            id: node.id.clone(),
            title: node.title.clone(),
        });
    }
}

/// A folder only expands, and the kit does that.
fn is_clicked(entry: &TreeEntry) -> bool {
    !entry.is_folder() && !entry.is_disabled()
}

/// The title of the section with its buttons.
fn title_row(ix: usize, title: SharedString, buttons: AnyElement) -> ListItem {
    ListItem::new(ix).w_full().text_sm().px_2().child(
        h_flex()
            .justify_between()
            .child(div().font_semibold().child(title))
            .child(buttons),
    )
}

/// A page, a file or a folder. `icon` is that of a page. What is open in the center is marked as the main page is,
/// the mark of the kit is only where the user has clicked.
fn row(
    ix: usize,
    entry: &TreeEntry,
    icon: Option<Icon>,
    is_open: bool,
    cx: &App,
) -> ListItem {
    let theme = cx.theme();
    let mark = div()
        .absolute()
        .inset_0()
        .rounded(theme.radius)
        .bg(theme.sidebar_accent);
    let item = entry.item();
    let chevron = if entry.is_expanded() {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let icon = if entry.is_folder() {
        Some(Icon::new(chevron))
    } else {
        icon
    };
    let icon = icon.map(|icon| icon.text_color(cx.theme().muted_foreground));
    let icon =
        icon.or_else(|| is_clicked(entry).then(|| ui::file_icon(&item.id, cx)));
    // A row without an icon has a space, so that the titles are aligned.
    let icon = div()
        .size_4()
        .flex_shrink_0()
        .children(icon.map(Styled::size_4));
    let label = div().flex_1().min_w_0().truncate();
    ListItem::new(ix)
        .w_full()
        .rounded(cx.theme().radius)
        .text_sm()
        .px_2()
        .pl(px(14.) * entry.depth() + px(8.))
        .children(is_open.then_some(mark))
        .child(
            h_flex()
                .relative()
                .gap_1()
                .child(icon)
                .child(label.child(item.label.clone())),
        )
}

impl Render for TreePanel {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        let (icons, open) = (self.icons.clone(), self.selected.clone());
        let section = self.section.as_ref();
        let buttons = section.map(|it| it.buttons.clone());
        let menu = section.map(|it| it.menu.clone());
        let is_empty = self.results.as_ref().is_some_and(Vec::is_empty);
        let nothing = self
            .search_error
            .clone()
            .unwrap_or_else(|| "Nothing found".to_string());

        v_flex()
            .size_full()
            .gap_2()
            .when(self.is_searchable, |this| {
                this.child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                )
            })
            .children(
                self.home
                    .filter(|_| self.results.is_none())
                    .map(|title| self.home_row(title, cx)),
            )
            .when(is_empty, |this| {
                this.child(
                    div()
                        .p_2()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(nothing),
                )
            })
            .child(
                div().flex_1().min_h_0().child(
                    tree(&self.tree, move |ix, entry, _is_selected, window, cx| {
                        let item = entry.item();
                        if let Some(buttons) = &buttons
                            && item.id == TITLE
                        {
                            let buttons = buttons(window, cx);
                            return title_row(ix, item.label.clone(), buttons);
                        }
                        let icon = icons.get(&item.id).cloned();
                        let is_open = open.as_deref() == Some(&*item.id);
                        let row = row(ix, entry, icon, is_open, cx);
                        if !is_clicked(entry) {
                            return row;
                        }
                        let (view, id) = (view.clone(), item.id.clone());
                        row.on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.select(&id, cx));
                        })
                    })
                    .context_menu(
                        move |_, entry, built, window, cx| match &menu {
                            Some(menu) => menu(&entry.item().id, built, window, cx),
                            None => built,
                        },
                    ),
                ),
            )
    }
}

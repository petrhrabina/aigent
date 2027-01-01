//! Pages in the window: the tree, the open page and how they follow the files and the records. What holds
//! for both worlds runs over both.

use diagnostics::capture_all_threads;
use gpui_kit::App;
use gpui_kit::ElementId;
use loadable::Loadable;
use page::Source as _;
use page::{Block, Scope};
use project::Store as _;
use record::{Cell, Rows};
use record::{Owner, Record, Records};
use serde_json::json;
use window::LocalParts;
use window::Notice;
use workspace::Store as _;
use workspace::WorkspaceId;

use super::real::{Disk, open_again, open_store};
use super::*;

/// A page that is hidden until there is a price, with a link and details.
const PRICES: &str = r#"---
title: Prices
icon: receipt
---
<Section title="Prices">
  <Table query="select name as [Name], price as [Price] from price where workspace = :workspace" />
</Section>

<Section title="About">
  <Details title="The first">
    It is <Value query="select name from price where workspace = :workspace" />.
  </Details>
  <List query="select name from price where workspace = :workspace" />
</Section>
"#;

/// A page that is always there.
const LINKS: &str =
    "---\ntitle: Links\norder: 1\n---\n[prices](prices.mdx)\n\n[file](CLAUDE.md)\n";

/// What a test needs of a world besides its trait.
trait World: Sized + 'static {
    /// A window over a workspace with nothing but these two pages, and with the file `CLAUDE.md`.
    fn start(name: &str, cx: &mut TestAppContext) -> Start<Self>;
}

type AddPrice<B> = Box<dyn Fn(&B, &Scope, &str)>;
type WriteTemplate<B> = Box<dyn Fn(&B, &Scope, &str, Option<&str>)>;

struct Start<B> {
    test: Test<B>,
    scope: Scope,
    /// Adds a price for the owner of the scope.
    add_price: AddPrice<B>,
    /// Writes a template of the scope, `None` removes it.
    write: WriteTemplate<B>,
    _disk: Option<Disk>,
}

fn workspace_of<B>(test: &Test<B>, cx: &TestAppContext) -> WorkspaceId {
    test.read(cx, |state| state.workspace.as_ref().unwrap().id.clone())
}

impl World for FakeWorld {
    fn start(name: &str, cx: &mut TestAppContext) -> Start<Self> {
        // Nothing runs in this workspace, so the window comes to rest.
        let test = open(name, 4, cx);
        let scope = Scope::Workspace(workspace_of(&test, cx));
        let prices = std::cell::RefCell::new(Vec::new());
        let rows = |rows: Vec<Vec<Cell>>| Rows {
            columns: vec!["name".into(), "price".into()],
            rows,
            has_more: false,
        };
        let world = &test.world;
        world.write_records(&scope, "price", rows(vec![])).unwrap();
        for page in world.search(&scope, "").unwrap() {
            world.write_template(&scope, &page.id, None).unwrap();
        }
        for (id, source) in [("prices.mdx", PRICES), ("links.mdx", LINKS)] {
            world.write_template(&scope, id, Some(source)).unwrap();
        }
        test.draw(cx);
        Start {
            test,
            scope,
            add_price: Box::new(move |world, scope, name| {
                let row = vec![Cell::Text(name.into()), Cell::Integer(5)];
                prices.borrow_mut().push(row);
                let all = rows(prices.borrow().clone());
                world.write_records(scope, "price", all).unwrap();
            }),
            write: Box::new(|world, scope, id, source| {
                world.write_template(scope, id, source).unwrap();
            }),
            _disk: None,
        }
    }
}

/// The folders for pages in the home folder of the test.
pub(super) fn folders() -> page::Folders {
    page::Folders {
        pages: paths::Directory::pages_directory().unwrap(),
        of_projects: paths::Directory::PROJECT_PAGES.into(),
        schemas: paths::Directory::schema_directory().unwrap(),
    }
}

fn write_price(records: &Records, owner: Owner, name: &str) {
    let record = Record {
        kind: "price".into(),
        owner,
        key: None,
        data: json!({ "name": name, "price": 5 }),
        run: None,
    };
    records.write(vec![record]).unwrap();
}

const PRICE: &str = r#"{ "type": "object", "properties": {
    "name": { "type": "string" }, "price": { "type": "number" } } }"#;

impl World for LocalParts {
    fn start(name: &str, cx: &mut TestAppContext) -> Start<Self> {
        let disk = Disk::new();
        let cwd = disk.folder("app", &["CLAUDE.md"]);
        let folders = folders();
        fs::write(folders.schemas.join("price.json"), PRICE).unwrap();
        fs::write(folders.pages.join("prices.mdx"), PRICES).unwrap();
        fs::write(folders.pages.join("links.mdx"), LINKS).unwrap();
        let world = LocalParts::new(open_store());
        let world = world.with_pages(folders.clone()).unwrap();
        let records = world.records().clone();
        world.workspaces().add(&cwd).unwrap();
        let test = open_again(capture_all_threads(name), world, cx);
        let workspace = workspace_of(&test, cx);
        Start {
            test,
            scope: Scope::Workspace(workspace.clone()),
            add_price: Box::new(move |_, scope, name| {
                let project = match scope {
                    Scope::Workspace(_) => None,
                    Scope::Project(project) => Some(project.clone()),
                };
                let workspace = workspace.clone();
                write_price(&records, Owner { workspace, project }, name);
            }),
            write: Box::new(move |_, _, id, source| {
                let path = folders.pages.join(id);
                match source {
                    Some(source) => fs::write(path, source).unwrap(),
                    None => fs::remove_file(path).unwrap(),
                }
            }),
            _disk: Some(disk),
        }
    }
}

impl<B: 'static> Test<B> {
    /// Draws until it is so. The mock tells of changes at once, the real one in its time.
    pub(super) async fn settle(
        &self,
        cx: &mut TestAppContext,
        mut is_so: impl FnMut(&gpui_kit::Window, &WindowState, &App) -> bool,
    ) {
        use gpui_kit::test::TestAppContextExt as _;
        let state = self.state.clone();
        cx.wait_for(self.window, Duration::from_secs(20), move |window, cx| {
            is_so(window, state.read(cx), cx)
        })
        .await;
    }

    /// The titles of the pages in the open tree.
    fn page_titles(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update_window(self.window, |_, window, _| titles_in(window))
            .unwrap()
    }

    /// The rows of the first table of the open page.
    fn table(&self, cx: &TestAppContext) -> usize {
        self.read_with(cx, table_of)
    }
}

fn titles_in(window: &gpui_kit::Window) -> Vec<String> {
    let rows = window.find_all_by_role(gpui_kit::Role::TreeItem);
    // The list of projects is below the tree.
    let is_project = |id: &ElementId| *id == ElementId::from("projects");
    let rows = rows.iter().filter(|row| !row.path().iter().any(is_project));
    let labels = rows.filter_map(|row| row.label());
    labels.map(std::string::ToString::to_string).collect()
}

pub(super) fn table_of(state: &WindowState, cx: &App) -> usize {
    let Some(page) = state.page(cx).and_then(Loadable::ready) else {
        return 0;
    };
    let Some(Block::Section { blocks, .. }) = page.blocks.first() else {
        return 0;
    };
    match blocks.first() {
        Some(Block::Table(rows)) => rows.rows.len(),
        _ => 0,
    }
}

async fn a_page_appears_and_follows_its_data_in_its_place<B: World>(
    name: &str,
    cx: &mut TestAppContext,
) {
    let start = B::start(name, cx);
    let (test, scope) = (&start.test, &start.scope);
    test.act(cx, |state, cx| state.open_panel(Panel::Pages, cx));
    assert_eq!(test.page_titles(cx), ["Links"]);

    (start.add_price)(&test.world, scope, "Apple");
    test.settle(cx, |window, _, _| titles_in(window) == ["Links", "Prices"])
        .await;
    test.click_label("Prices", cx);
    assert_eq!(test.table(cx), 1);
    assert_eq!(test.count("page", cx), 1);
    // Details that the user has opened stay so when the data change.
    let details = |cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, _| {
            let ids = 1..20_usize;
            ids.map(|id| ElementId::from(("page-details", id)))
                .find(|id| !window.find_all(id.clone()).is_empty())
        })
        .unwrap()
    };
    let button = details(cx).unwrap();
    let parts = |cx: &mut TestAppContext| -> usize {
        let ids = 1..20_usize;
        ids.map(|id| test.count(("page-part", id), cx)).sum()
    };
    let closed = parts(cx);
    test.click(button, cx);
    let opened = parts(cx);
    assert!(opened > closed, "{opened} parts, before it was {closed}");
    test.expect_rest(cx);

    (start.add_price)(&test.world, scope, "Bread");
    test.settle(cx, |_, state, cx| table_of(state, cx) == 2)
        .await;
    test.draw(cx);
    assert_eq!(parts(cx), opened);
    assert!(!test.read(cx, |state| state.back.is_empty()));
    let history = test.read(cx, |state| state.back.len());

    // Another template of the same page.
    let renamed = PRICES.replace("title: Prices", "title: Goods");
    (start.write)(&test.world, scope, "prices.mdx", Some(&renamed));
    test.settle(cx, |window, state, cx| {
        let page = state.page(cx).and_then(Loadable::ready);
        page.is_some_and(|it| it.title == "Goods")
            && titles_in(window) == ["Links", "Goods"]
    })
    .await;
    test.draw(cx);
    assert_eq!(parts(cx), opened);
    assert_eq!(test.read(cx, |state| state.back.len()), history);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_page_follows_its_data_in_the_mock(cx: &mut TestAppContext) {
    a_page_appears_and_follows_its_data_in_its_place::<FakeWorld>(
        "pages-follow",
        cx,
    )
    .await;
}

#[gpui_kit::test]
async fn a_page_follows_its_data_on_the_disk(cx: &mut TestAppContext) {
    a_page_appears_and_follows_its_data_in_its_place::<LocalParts>(
        "pages-follow-real",
        cx,
    )
    .await;
}

async fn a_broken_template_says_where_and_the_next_one_repairs_it<B: World>(
    name: &str,
    cx: &mut TestAppContext,
) {
    let start = B::start(name, cx);
    let (test, scope) = (&start.test, &start.scope);
    test.act(cx, |state, cx| state.open_panel(Panel::Pages, cx));
    test.click_label("Links", cx);
    let broken = "---\ntitle: Links\n---\n\nText\n\n<Section title=\"A\">\n";
    (start.write)(&test.world, scope, "links.mdx", Some(broken));
    let ready = |state: &WindowState, cx: &App| {
        state.page(cx).and_then(Loadable::ready).cloned()
    };
    let problems = |state: &WindowState, cx: &App| {
        let page = ready(state, cx);
        let blocks = page.as_ref().map_or(&[][..], |it| &it.blocks);
        let problems = blocks.iter().filter_map(|it| match it {
            Block::Problem(problem) => Some(problem.line),
            _ => None,
        });
        problems.collect::<Vec<_>>()
    };
    test.settle(cx, |_, state, cx| {
        problems(state, cx).iter().any(|it| *it >= 7)
    })
    .await;
    test.draw(cx);
    let seen = |cx: &mut TestAppContext| -> usize {
        let ids = 1..20_usize;
        ids.map(|id| test.count(("page-problem", id), cx)).sum()
    };
    assert_eq!(seen(cx), 1);
    (start.write)(&test.world, scope, "links.mdx", Some(LINKS));
    test.settle(cx, |_, state, cx| {
        ready(state, cx).is_some() && problems(state, cx).is_empty()
    })
    .await;
    test.draw(cx);
    assert_eq!(seen(cx), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_broken_template_in_the_mock(cx: &mut TestAppContext) {
    a_broken_template_says_where_and_the_next_one_repairs_it::<FakeWorld>(
        "pages-broken",
        cx,
    )
    .await;
}

#[gpui_kit::test]
async fn a_broken_template_on_the_disk(cx: &mut TestAppContext) {
    a_broken_template_says_where_and_the_next_one_repairs_it::<LocalParts>(
        "pages-broken-real",
        cx,
    )
    .await;
}

#[gpui_kit::test]
fn links_lead_to_pages_files_and_the_web(cx: &mut TestAppContext) {
    let start = <FakeWorld as World>::start("pages-links", cx);
    let (test, scope) = (&start.test, &start.scope);
    (start.add_price)(&test.world, scope, "Apple");
    let links = Page {
        id: "links.mdx".into(),
        title: "Links".into(),
        icon: None,
        is_folder: false,
    };
    let open_links = |cx: &mut TestAppContext| {
        test.act(cx, |state, cx| {
            state.open_page(scope.clone(), links.clone(), cx);
        });
    };
    let follow = |link: &str, cx: &mut TestAppContext| {
        test.act(cx, |state, cx| state.open_link(link, cx));
    };
    open_links(cx);
    follow("prices.mdx", cx);
    assert_eq!(test.read_with(cx, WindowState::title), "Prices");
    test.act(cx, window::WindowState::go_back);
    assert_eq!(test.read_with(cx, WindowState::title), "Links");
    follow("CLAUDE.md", cx);
    let path = test.read(cx, |state| state.active_tab().map(|it| it.path.clone()));
    assert_eq!(path.as_deref(), Some("CLAUDE.md"));

    test.act(cx, window::WindowState::select_page_tab);
    follow("https://a.example", cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://a.example"));
    let told = Rc::new(std::cell::Cell::new(0));
    cx.update(|cx| {
        let told = told.clone();
        cx.subscribe(&test.state, move |_, _: &Notice, _| {
            told.set(told.get() + 1);
        })
        .detach();
    });
    // A page of a workspace does not lead to one of a project.
    for nowhere in ["#part", "projects/a.mdx", "../a.mdx"] {
        follow(nowhere, cx);
        assert_eq!(test.read_with(cx, WindowState::title), "Links");
    }
    assert_eq!(told.get(), 3);
    test.capture.expect_errors(&[]);
}

/// The page of the project is the only way to them.
#[gpui_kit::test]
fn a_project_lists_all_its_pages(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["CLAUDE.md"]);
    let folders = folders();
    for number in 0..20 {
        let path = folders.pages.join(format!("projects/links-{number}.mdx"));
        fs::write(path, LINKS).unwrap();
    }
    let world = LocalParts::new(open_store());
    let world = world.with_pages(folders).unwrap();
    let workspace = world.workspaces().add(&cwd).unwrap();
    let shop = world.projects().add(&workspace.cwd, "Shop", "");
    let project = shop.unwrap().id;
    let test = open_again(capture_all_threads("pages-many"), world, cx);
    test.act(cx, |state, cx| state.open_project(project, cx));
    for number in 0..20 {
        let id = format!("From the project-links-{number}.mdx");
        assert_eq!(test.count(SharedString::from(id), cx), 1, "{number}");
    }
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_project_has_pages_of_its_own_and_its_page_lists_them(
    cx: &mut TestAppContext,
) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["CLAUDE.md"]);
    let folders = folders();
    fs::write(folders.schemas.join("price.json"), PRICE).unwrap();
    fs::write(folders.schemas.join("wrong.json"), "{").unwrap();
    fs::write(folders.pages.join("links.mdx"), LINKS).unwrap();
    let of_project = PRICES
        .replace("workspace = :workspace", "project = :project")
        .replace("title: Prices", "title: Prices of the project");
    let path = folders.pages.join("projects/prices.mdx");
    fs::write(path, of_project).unwrap();
    let world = LocalParts::new(open_store());
    let world = world.with_pages(folders).unwrap();
    let records = world.records().clone();
    let workspace = world.workspaces().add(&cwd).unwrap();
    let shop = world.projects().add(&workspace.cwd, "Shop", "");
    let project = shop.unwrap().id;
    let test = open_again(capture_all_threads("pages-project"), world, cx);
    // The broken schema is told by itself, whatever is open.
    let diagnostics = test.capture.diagnostics.clone();
    let told = move || {
        let problems = diagnostics.problems();
        let summaries = problems.iter().map(|it| it.summary());
        summaries.filter(|it| it.contains("files of pages")).count()
    };
    test.settle(cx, |_, _, _| told() == 1).await;

    test.act(cx, |state, cx| state.open_project(project.clone(), cx));
    let context = |state: &WindowState, cx: &App| -> Vec<String> {
        let pages = state.context(cx).map_or(&[][..], Loadable::items).iter();
        pages.map(|it| it.page.title.clone()).collect()
    };
    assert_eq!(test.read_with(cx, context), ["Links"]);
    let owner = Owner {
        workspace: workspace.id,
        project: Some(project),
    };
    write_price(&records, owner, "Cake");
    test.settle(cx, |_, state, cx| context(state, cx).len() == 2)
        .await;
    test.draw(cx);
    test.click("From the project-prices.mdx", cx);
    assert_eq!(
        test.read_with(cx, WindowState::title),
        "Prices of the project"
    );
    assert_eq!(test.table(cx), 1);
    test.act(cx, |state, cx| state.open_link("../links.mdx", cx));
    assert_eq!(test.read_with(cx, WindowState::title), "Links");
    test.expect_rest(cx);
    assert_eq!(told(), 1);
    test.capture.expect_errors(&[]);
}

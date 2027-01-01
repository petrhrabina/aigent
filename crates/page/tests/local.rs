//! The pages over real files and a real database.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use db::Database;
use page::{Block, Content, Error, Folders, LocalPages, News, Scope, Source as _};
use project::{ProjectId, Store as _};
use record::{Owner, Record, Records};
use serde_json::{Value, json};
use workspace::{Store as _, WorkspaceId};

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(30);

const PRICES: &str = r#"---
title: Prices
icon: receipt
---
<Section title="What we sell">
  <Table query="select name, price from price
                where workspace = :workspace and project :project_or_none order by name" />
</Section>
"#;

fn prices(is_of_project: bool) -> String {
    let project = if is_of_project {
        "= :project"
    } else {
        "is null"
    };
    PRICES.replace(":project_or_none", project)
}

const PRICE: &str = r#"{ "type": "object", "required": ["name", "price"], "properties": {
    "name": { "type": "string" }, "price": { "type": "number" } } }"#;

/// The page that Aigent brings for projects.
const OF_PROJECT: &str = "pages/projects/project.mdx";

struct World {
    root: PathBuf,
    _folder: tempfile::TempDir,
}

struct Test {
    database: Database,
    pages: Arc<LocalPages>,
    records: Records,
    projects: project::LocalStore,
    main: PathBuf,
    workspace: WorkspaceId,
    news: mpsc::Receiver<News>,
}

impl World {
    /// A home folder without any page, and the folder `app` for a workspace.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        paths::Directory::set_home(&root.join("home")).unwrap();
        fs::create_dir(root.join("app")).unwrap();
        Self {
            root,
            _folder: folder,
        }
    }

    /// One with a page, so that Aigent adds none.
    fn with_prices() -> Self {
        let world = Self::new();
        world.write("schema/price.json", PRICE);
        world.write("pages/prices.mdx", &prices(false));
        world.write("pages/projects/prices.mdx", &prices(true));
        world
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join("home").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn remove(&self, path: &str) {
        fs::remove_file(self.root.join("home").join(path)).unwrap();
    }

    fn has(&self, path: &str) -> bool {
        self.root.join("home").join(path).exists()
    }

    fn folders() -> Folders {
        Folders {
            pages: paths::Directory::pages_directory().unwrap(),
            of_projects: paths::Directory::PROJECT_PAGES.into(),
            schemas: paths::Directory::schema_directory().unwrap(),
        }
    }

    fn open(&self) -> Test {
        let path = paths::Directory::database_path().unwrap();
        let database = Database::open(&path).unwrap();
        let records = Records::new(database.clone());
        let pages = LocalPages::start(&database, &records, Self::folders()).unwrap();
        let workspaces = workspace::LocalStore::new(database.clone());
        let known = workspaces.list().unwrap().pop();
        let workspace =
            known.unwrap_or_else(|| workspaces.add(&self.root.join("app")).unwrap());
        let (sender, news) = mpsc::channel();
        let heard = pages.changed();
        thread::spawn(move || {
            for event in futures::executor::block_on_stream(heard) {
                if sender.send(event).is_err() {
                    return;
                }
            }
        });
        let test = Test {
            pages,
            records,
            projects: project::LocalStore::new(database.clone()),
            database,
            main: workspace.cwd,
            workspace: workspace.id,
            news,
        };
        // Until the files are read, so that a test does not write in the middle of it.
        test.titles();
        test
    }
}

impl Test {
    fn scope(&self) -> Scope {
        Scope::Workspace(self.workspace.clone())
    }

    fn titles(&self) -> Vec<String> {
        self.titles_of(&self.scope())
    }

    fn titles_of(&self, scope: &Scope) -> Vec<String> {
        let pages = self.pages.folder(scope, "").unwrap();
        pages.into_iter().map(|it| it.title).collect()
    }

    fn page(&self, id: &str) -> Content {
        self.pages.follow(&self.scope(), id).unwrap()
    }

    fn write_price(&self, project: Option<&ProjectId>, name: &str) {
        self.write_record(project, "price", json!({ "name": name, "price": 5 }));
    }

    fn write_record(&self, project: Option<&ProjectId>, kind: &str, data: Value) {
        let record = Record {
            kind: kind.into(),
            owner: Owner {
                workspace: self.workspace.clone(),
                project: project.cloned(),
            },
            key: None,
            data,
            run: None,
        };
        self.records.write(vec![record]).unwrap();
    }

    fn project(&self, name: &str) -> ProjectId {
        self.projects.add(&self.main, name, "").unwrap().id
    }

    /// Waits for the first news that are one of those.
    fn wait_for<T>(&self, wanted: impl Fn(News) -> Option<T>) -> T {
        loop {
            let event = self.news.recv_timeout(LIMIT).unwrap();
            if let Some(found) = wanted(event) {
                return found;
            }
        }
    }

    /// Asks again only after it was said that the list is another.
    fn wait_for_titles(&self, scope: &Scope, titles: &[&str]) {
        while self.titles_of(scope) != titles {
            self.wait_for(|event| matches!(event, News::List { .. }).then_some(()));
        }
    }

    fn wait_for_page(&self, wanted: &str) {
        self.wait_for(|event| match event {
            News::Page { id, .. } if id == wanted => Some(()),
            _ => None,
        });
    }

    fn problems(&self) -> Vec<String> {
        self.wait_for(|event| match event {
            News::Problems(problems) => {
                Some(problems.iter().map(Error::to_string).collect())
            }
            _ => None,
        })
    }
}

#[test]
fn a_page_comes_with_its_first_record_and_follows_its_data() {
    let world = World::with_prices();
    let test = world.open();
    assert_eq!(test.titles(), [] as [&str; 0]);

    test.write_price(None, "Apple");
    test.wait_for_titles(&test.scope(), &["Prices"]);
    let page = test.page("prices.mdx");
    let markdown = page::markdown(&page);
    assert!(markdown.contains("| Apple | 5 |"), "{markdown}");

    test.write_price(None, "Bread");
    test.wait_for_page("prices.mdx");
    assert!(page::markdown(&test.page("prices.mdx")).contains("Bread"));

    // The project has pages and records of its own.
    let project = test.project("Shop");
    let scope = Scope::Project(project.clone());
    assert_eq!(test.titles_of(&scope), [] as [&str; 0]);
    test.write_price(Some(&project), "Cake");
    test.wait_for_titles(&scope, &["Prices"]);
    let page = test.pages.follow(&scope, "prices.mdx").unwrap();
    let markdown = page::markdown(&page);
    assert!(markdown.contains("Cake") && !markdown.contains("Apple"));
}

#[test]
fn a_change_of_a_file_is_seen_without_a_restart() {
    let world = World::with_prices();
    let test = world.open();
    test.write_price(None, "Apple");
    test.wait_for_titles(&test.scope(), &["Prices"]);
    test.page("prices.mdx");

    world.write(
        "pages/prices.mdx",
        &prices(false).replace("Prices", "Goods"),
    );
    // The word of the record can come only now. It is told once, so the page is read again after it.
    while test.page("prices.mdx").title != "Goods" {
        test.wait_for_page("prices.mdx");
    }
    assert_eq!(test.titles(), ["Goods"]);

    // A mistake says its line, and the other pages stay.
    world.write(
        "pages/broken.mdx",
        "---\ntitle: Broken\n---\n\n<Section title=\"A\">\n",
    );
    test.wait_for_titles(&test.scope(), &["Broken", "Goods"]);
    let broken = test.page("broken.mdx");
    let [Block::Problem(problem)] = &broken.blocks[..] else {
        panic!("{broken:?}");
    };
    assert!(problem.line >= 5, "{problem:?}");

    // A column that the schema did not have.
    let query = "select name as [Name], stock from price";
    let content = format!("<Table query=\"{query}\"/>");
    world.write("pages/stock.mdx", &content);
    test.wait_for_titles(&test.scope(), &["Broken", "Goods", "stock"]);
    let has_problem = |page: &Content| {
        page.blocks.iter().any(|it| matches!(it, Block::Problem(_)))
    };
    assert!(has_problem(&test.page("stock.mdx")));
    let stock = r#""properties": { "stock": { "type": "number" }, "#;
    let schema = PRICE.replacen(r#""properties": {"#, stock, 1);
    world.write("schema/price.json", &schema);
    test.wait_for_page("stock.mdx");
    assert!(!has_problem(&test.page("stock.mdx")));

    world.remove("pages/broken.mdx");
    test.wait_for_page("broken.mdx");
    assert_eq!(test.titles(), ["Goods", "stock"]);
    test.pages.follow(&test.scope(), "broken.mdx").unwrap_err();
}

#[test]
fn a_problem_of_schemas_is_told_once_also_one_from_before_the_window() {
    let world = World::with_prices();
    world.write("schema/wrong.json", "{");
    let test = world.open();
    let problems = test.problems();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("wrong"), "{problems:?}");

    // The next read finds the same one and a new one.
    world.write("schema/Another.json", PRICE);
    let problems = test.problems();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("Another"), "{problems:?}");
    // The good one holds all the while.
    test.write_price(None, "Apple");
    test.wait_for_titles(&test.scope(), &["Prices"]);
}

#[test]
fn an_empty_home_gets_two_pages_and_only_once() {
    let world = World::new();
    let test = world.open();
    assert!(world.has("pages/decisions.mdx") && world.has("schema/decision.json"));
    // The example waits for its first record.
    assert_eq!(test.titles(), ["Workspace"]);
    test.project("Returns");
    let page = test.page("workspace.mdx");
    let markdown = page::markdown(&page);
    assert!(markdown.contains("| Returns |"), "{markdown}");
    assert!(markdown.contains("app"), "{markdown}");
    let decision = json!({ "title": "Rust", "reason": "Fast", "day": "2026-12-29" });
    test.write_record(None, "decision", decision);
    test.wait_for_titles(&test.scope(), &["Workspace", "Decisions"]);
    let markdown = page::markdown(&test.page("decisions.mdx"));
    assert!(
        markdown.contains("| 2026-12-29 | Rust | Fast |"),
        "{markdown}"
    );
    assert!(!markdown.contains("Line"), "{markdown}");

    world.remove("pages/workspace.mdx");
    world.remove("pages/decisions.mdx");
    drop(test);
    let test = world.open();
    assert_eq!(test.titles(), [] as [&str; 0]);
    assert!(!world.has("pages/workspace.mdx"));
}

#[test]
fn a_page_of_a_project_comes_once_also_to_who_has_had_the_others() {
    let world = World::new();
    world.write("pages/mine.mdx", "Mine");
    let test = world.open();
    // So it is after a version that has known only the pages of a workspace.
    test.database
        .write(|it| {
            let sql = "DELETE FROM ui_state WHERE key = 'default_project_pages'";
            Ok::<_, db::Error>(it.execute(sql, [])?)
        })
        .unwrap();
    assert!(test.database.state("default_pages").unwrap().is_some());
    world.remove(OF_PROJECT);
    drop(test);

    let test = world.open();
    assert_eq!(test.titles(), ["mine"]);
    let main = &test.main;
    let project = test.projects.add(main, "Returns", "Goods that came back");
    let scope = Scope::Project(project.unwrap().id);
    assert_eq!(test.titles_of(&scope), ["About the project"]);
    let page = test.pages.follow(&scope, "project.mdx").unwrap();
    let markdown = page::markdown(&page);
    assert!(
        markdown.contains("## Returns\n\nGoods that came back"),
        "{markdown}"
    );

    // One that the user has deleted does not come back.
    world.remove(OF_PROJECT);
    drop(test);
    let test = world.open();
    assert!(!world.has(OF_PROJECT));
    assert_eq!(test.titles_of(&scope), [] as [&str; 0]);
}

#[test]
fn a_home_with_a_page_of_projects_gets_no_other() {
    let world = World::with_prices();
    world.open();
    assert!(!world.has(OF_PROJECT));
}

#[test]
fn a_home_with_a_page_of_the_user_gets_none() {
    let world = World::new();
    world.write("pages/mine.mdx", "Mine");
    let test = world.open();
    assert_eq!(test.titles(), ["mine"]);
    assert!(!world.has("pages/workspace.mdx") && !world.has("schema/decision.json"));
}

/// A schema of this name that the user has written is not that of the example.
#[test]
fn the_example_does_not_come_over_a_schema_of_the_user() {
    let world = World::new();
    world.write("schema/decision.json", PRICE);
    let test = world.open();
    assert_eq!(test.titles(), ["Workspace"]);
    assert!(!world.has("pages/decisions.mdx"));
}

//! Pages over real files and a real database, and the tools by which Claude reads them. Claude Code is
//! played by `StandInClaude`.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "support/stand_in.rs"]
mod stand_in;

use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use worktree::{New, Store as _, Worktree};

use backend::{LocalBackend, PageFolders};
use domain::{
    Backend, BackendEvent, Feature, ItemContent, NewThread, PageBlock, PageContent,
    PageScope, ProfileId, ProjectId, ThreadId, ThreadStatus, WorkspaceId,
};
use project::Store as _;
use serde_json::{Value, json};
use stand_in::StandIn;
use store::{Owner, Record, Store};
use workspace::Store as _;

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

struct World {
    root: PathBuf,
    _folder: tempfile::TempDir,
}

struct Test {
    backend: LocalBackend,
    store: Store,
    workspace: WorkspaceId,
    events: mpsc::Receiver<BackendEvent>,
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

    fn folders() -> PageFolders {
        PageFolders {
            pages: paths::Directory::pages_directory().unwrap(),
            of_projects: paths::Directory::PROJECT_PAGES.into(),
            schemas: paths::Directory::schema_directory().unwrap(),
        }
    }

    fn open(&self) -> Test {
        self.open_by(|backend| backend)
    }

    fn open_by(&self, with: impl FnOnce(LocalBackend) -> LocalBackend) -> Test {
        let path = paths::Directory::database_path().unwrap();
        let store = Store::open(&path).unwrap();
        let backend = LocalBackend::new(store.clone());
        let backend = with(backend).with_pages(Self::folders()).unwrap();
        let known = backend.workspaces().list().unwrap().pop();
        let workspace = known.unwrap_or_else(|| {
            backend.workspaces().add(&self.root.join("app")).unwrap()
        });
        let (sender, events) = mpsc::channel();
        let heard = backend.events();
        thread::spawn(move || {
            for event in futures::executor::block_on_stream(heard) {
                if sender.send(event).is_err() {
                    return;
                }
            }
        });
        let test = Test {
            backend,
            store,
            workspace: workspace.id,
            events,
        };
        // Until the files are read, so that a test does not write in the middle of it.
        test.titles();
        test
    }
}

impl Test {
    fn scope(&self) -> PageScope {
        PageScope::Workspace(self.workspace.clone())
    }

    fn titles(&self) -> Vec<String> {
        self.titles_of(&self.scope())
    }

    fn titles_of(&self, scope: &PageScope) -> Vec<String> {
        let listing = self.backend.pages(scope, "").unwrap();
        listing.items.into_iter().map(|it| it.title).collect()
    }

    fn page(&self, id: &str) -> PageContent {
        self.backend.page(&self.scope(), id).unwrap()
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
        self.store.write_records(vec![record]).unwrap();
    }

    fn project(&self, name: &str) -> ProjectId {
        let main = self.backend.workspaces().find(&self.workspace).unwrap().cwd;
        self.backend.projects().add(&main, name, "").unwrap().id
    }

    fn worktree(&self, project: ProjectId) -> Worktree {
        let new = New {
            project,
            branch: "cakes".into(),
            from: None,
            folder: None,
        };
        self.backend.worktrees().add(&new).unwrap()
    }

    /// Waits for the first event that is one of those.
    fn wait_for<T>(&self, wanted: impl Fn(BackendEvent) -> Option<T>) -> T {
        loop {
            let event = self.events.recv_timeout(LIMIT).unwrap();
            if let Some(found) = wanted(event) {
                return found;
            }
        }
    }

    /// Asks again only after the backend has said that the list is another.
    fn wait_for_titles(&self, scope: &PageScope, titles: &[&str]) {
        while self.titles_of(scope) != titles {
            self.wait_for(|event| {
                matches!(event, BackendEvent::PagesChanged { .. }).then_some(())
            });
        }
    }

    fn wait_for_page(&self, wanted: &str) {
        self.wait_for(|event| match event {
            BackendEvent::PageChanged { id, .. } if id == wanted => Some(()),
            _ => None,
        });
    }

    fn problems(&self) -> Vec<String> {
        self.wait_for(|event| match event {
            BackendEvent::PageProblems(problems) => {
                Some(problems.into_iter().map(|it| it.message).collect())
            }
            _ => None,
        })
    }
}

#[test]
fn a_page_comes_with_its_first_record_and_follows_its_data() {
    let world = World::with_prices();
    let test = world.open();
    assert!(test.backend.offers(Feature::Pages));
    assert_eq!(test.titles(), [] as [&str; 0]);

    test.write_price(None, "Apple");
    test.wait_for_titles(&test.scope(), &["Prices"]);
    let page = test.page("prices.mdx");
    let markdown = pages::markdown(&page);
    assert!(markdown.contains("| Apple | 5 |"), "{markdown}");

    test.write_price(None, "Bread");
    test.wait_for_page("prices.mdx");
    assert!(pages::markdown(&test.page("prices.mdx")).contains("Bread"));

    // The project has pages and records of its own.
    let project = test.project("Shop");
    let scope = PageScope::Project(project.clone());
    assert_eq!(test.titles_of(&scope), [] as [&str; 0]);
    test.write_price(Some(&project), "Cake");
    test.wait_for_titles(&scope, &["Prices"]);
    let page = test.backend.page(&scope, "prices.mdx").unwrap();
    let markdown = pages::markdown(&page);
    assert!(markdown.contains("Cake") && !markdown.contains("Apple"));
    let context = test.backend.agent_context(&test.workspace, &project);
    let context = context.unwrap().items;
    assert_eq!(context.len(), 2);
    assert_eq!(context[1].scope, scope);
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
    test.wait_for_page("prices.mdx");
    assert_eq!(test.titles(), ["Goods"]);
    assert_eq!(test.page("prices.mdx").title, "Goods");

    // A mistake says its line, and the other pages stay.
    world.write(
        "pages/broken.mdx",
        "---\ntitle: Broken\n---\n\n<Section title=\"A\">\n",
    );
    test.wait_for_titles(&test.scope(), &["Broken", "Goods"]);
    let broken = test.page("broken.mdx");
    let [PageBlock::Problem(problem)] = &broken.blocks[..] else {
        panic!("{broken:?}");
    };
    assert!(problem.line >= 5, "{problem:?}");

    // A column that the schema did not have.
    let query = "select name as [Name], stock from price";
    let content = format!("<Table query=\"{query}\"/>");
    world.write("pages/stock.mdx", &content);
    test.wait_for_titles(&test.scope(), &["Broken", "Goods", "stock"]);
    let has_problem = |page: &PageContent| {
        page.blocks
            .iter()
            .any(|it| matches!(it, PageBlock::Problem(_)))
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
    test.backend.page(&test.scope(), "broken.mdx").unwrap_err();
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
    let markdown = pages::markdown(&page);
    assert!(markdown.contains("| Returns |"), "{markdown}");
    assert!(markdown.contains("app"), "{markdown}");
    let decision = json!({ "title": "Rust", "reason": "Fast", "day": "2026-12-29" });
    test.write_record(None, "decision", decision);
    test.wait_for_titles(&test.scope(), &["Workspace", "Decisions"]);
    let markdown = pages::markdown(&test.page("decisions.mdx"));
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

impl Test {
    /// What Claude says to a message, which is a command of the stand-in.
    fn ask(&self, thread: &ThreadId, message: &str) -> String {
        self.backend.send_message(thread, message).unwrap();
        let started = Instant::now();
        loop {
            let detail = self.backend.thread(thread).unwrap();
            assert_ne!(detail.thread.status, ThreadStatus::Waiting, "it asks");
            if detail.thread.status == ThreadStatus::Idle {
                let mut items = detail.items.iter().rev();
                let said = items.find_map(|item| match &item.content {
                    ItemContent::Assistant(text) => Some(text.clone()),
                    _ => None,
                });
                return said.unwrap();
            }
            assert!(started.elapsed() < LIMIT, "{detail:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn claude_reads_pages_by_tools_for_the_workspace_and_the_project_of_its_thread() {
    for variable in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        #[expect(
            unsafe_code,
            clippy::disallowed_methods,
            reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own"
        )]
        // SAFETY: nextest gives each test a process of its own, and nothing else runs in it yet.
        unsafe {
            std::env::set_var(variable, "/dev/null");
        };
    }
    let world = World::with_prices();
    world.write("pages/long.mdx", &"A line of a long page.\n\n".repeat(3000));
    let main = world.root.join("app");
    let mut options = git2::RepositoryInitOptions::new();
    options.initial_head("main");
    let repository = git2::Repository::init_opts(&main, &options).unwrap();
    let who = git2::Signature::now("Test", "test@example.invalid").unwrap();
    let tree = repository.index().unwrap().write_tree().unwrap();
    let tree = repository.find_tree(tree).unwrap();
    repository
        .commit(Some("HEAD"), &who, &who, "first", &tree, &[])
        .unwrap();

    let claude = StandIn::new(world.root.join("bin"));
    let settings = claude.settings(&world.root.join("claude"));
    // The pages come after the threads, which find them all the same.
    let test = world.open_by(|backend| backend.with_claude(settings).unwrap());
    test.write_price(None, "Apple");
    test.wait_for_titles(&test.scope(), &["long", "Prices"]);
    let profile = ProfileId::new("main");
    let new = NewThread {
        workspace: test.workspace.clone(),
        profile: profile.clone(),
    };
    let thread = test.backend.create_thread(&new).unwrap().id;
    test.backend.watch_thread(Some(&thread));

    // Exactly these need no permission.
    assert_eq!(
        test.ask(&thread, "flag allowedTools"),
        "mcp__host__list_pages,mcp__host__read_page,mcp__host__search_pages"
    );
    let offered = test.ask(&thread, "tools");
    for name in ["list_pages", "read_page", "search_pages"] {
        assert!(offered.contains(name), "{offered}");
    }

    assert_eq!(
        test.ask(&thread, "tool list_pages {}"),
        "# Workspace\n\n- `long.mdx` long\n- `prices.mdx` Prices"
    );
    let read = r#"tool read_page {"page":"prices.mdx"}"#;
    let page = "# Prices\n\n## What we sell\n\n| name | price |\n| --- | ---: |\n| Apple | 5 |";
    assert_eq!(test.ask(&thread, read), page);
    let section = r#"tool read_page {"page":"prices.mdx","section":"what we sell"}"#;
    assert_eq!(
        test.ask(&thread, section),
        page.split_once("\n\n").unwrap().1
    );
    let missing = r#"tool read_page {"page":"prices.mdx","section":"x"}"#;
    let missing = test.ask(&thread, missing);
    assert!(missing.contains("What we sell") && missing.ends_with("(error)"));
    let nowhere =
        test.ask(&thread, r#"tool read_page {"page":"projects/prices.mdx"}"#);
    assert_eq!(
        nowhere,
        "The page projects/prices.mdx does not exist (error)"
    );
    let long = test.ask(&thread, r#"tool read_page {"page":"long.mdx"}"#);
    assert!(long.contains("This is not all"), "{}", long.len());
    assert!(long.chars().count() < 31_000);
    assert_eq!(
        test.ask(&thread, r#"tool search_pages {"query":"SELL apple"}"#),
        "- `prices.mdx` Prices\n  > ## What we sell\n  > | Apple | 5 |"
    );
    let nothing = test.ask(&thread, r#"tool search_pages {"query":"pear"}"#);
    assert_eq!(nothing, "No page has these words.");

    // The same conversation, moved to a project.
    let project = test.project("Shop");
    let scope = PageScope::Project(project.clone());
    test.write_price(Some(&project), "Cake");
    test.wait_for_titles(&scope, &["Prices"]);
    test.backend.assign_thread(&thread, Some(&project)).unwrap();
    let list = test.ask(&thread, "tool list_pages {}");
    assert!(
        list.ends_with("# Project Shop\n\n- `projects/prices.mdx` Prices"),
        "{list}"
    );
    let read = r#"tool read_page {"page":"projects/prices.mdx"}"#;
    let page = test.ask(&thread, read);
    assert!(page.contains("Cake") && !page.contains("Apple"), "{page}");

    // In a worktree the project is that of the worktree.
    let worktree = test.worktree(project).id;
    let inner = test
        .backend
        .worktree_thread(&test.workspace, &worktree, &profile)
        .unwrap();
    test.backend.watch_thread(Some(&inner.id));
    let list = test.ask(&inner.id, "tool list_pages {}");
    assert!(list.contains("# Project Shop"), "{list}");
    let main = test.backend.workspaces().find(&test.workspace).unwrap().cwd;
    let worktrees = test.backend.worktrees();
    worktrees.assign(&main, &worktree, None).unwrap();
    let list = test.ask(&inner.id, "tool list_pages {}");
    assert!(!list.contains("Project"), "{list}");
}

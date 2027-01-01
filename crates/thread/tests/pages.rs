//! The tools by which Claude reads the pages, over real files and a real database. Claude Code is
//! played by `StandInClaude`.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "support/home.rs"]
mod home;
#[path = "support/stand_in.rs"]
mod stand_in;

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use worktree::{New, Store as _};

use ::thread::{
    ClaudeSettings, Conversations as _, ProfileId, SendMode, ThreadId, ThreadStatus,
};
use home::Home;
use page::{Folders, LocalPages, News, Scope, Source as _};
use process::Environment;
use project::{ProjectId, Store as _};
use record::{Owner, Record};
use serde_json::{Value, json};
use stand_in::StandIn;
use transcript::ItemContent;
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

struct World {
    root: PathBuf,
    _folder: tempfile::TempDir,
}

struct Test {
    home: Home,
    workspace: WorkspaceId,
    pages: Arc<LocalPages>,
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

    fn folders() -> Folders {
        Folders {
            pages: paths::Directory::pages_directory().unwrap(),
            of_projects: paths::Directory::PROJECT_PAGES.into(),
            schemas: paths::Directory::schema_directory().unwrap(),
        }
    }

    fn open(&self, settings: ClaudeSettings) -> Test {
        let path = paths::Directory::database_path().unwrap();
        let folders = Some(Self::folders());
        let home = Home::open(&path, Environment::inherited(), settings, folders);
        let known = home.workspaces.list().unwrap().pop();
        let workspace = known
            .unwrap_or_else(|| home.workspaces.add(&self.root.join("app")).unwrap());
        let pages = home.pages.clone().unwrap();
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
            home,
            workspace: workspace.id,
            pages,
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
        self.home.records.write(vec![record]).unwrap();
    }

    fn project(&self, name: &str) -> ProjectId {
        let main = self.home.workspaces.find(&self.workspace).unwrap().cwd;
        self.home.projects.add(&main, name, "").unwrap().id
    }

    /// A worktree that is open as a workspace.
    fn open_worktree(&self) -> WorkspaceId {
        let main = self.home.workspaces.find(&self.workspace).unwrap().cwd;
        let new = New {
            main: main.clone(),
            branch: "cakes".into(),
            from: None,
            folder: None,
        };
        let cwd = self.home.worktrees.add(&new).unwrap().cwd;
        let open = self.home.workspaces.add_worktree(&cwd, &main);
        open.unwrap().id
    }

    /// Asks again only after it was said that the list is another.
    fn wait_for_titles(&self, scope: &Scope, titles: &[&str]) {
        while self.titles_of(scope) != titles {
            while !matches!(
                self.news.recv_timeout(LIMIT).unwrap(),
                News::List { .. }
            ) {}
        }
    }
}

impl Test {
    /// A thread in the window.
    fn new_thread(&self, workspace: &WorkspaceId) -> ThreadId {
        let talks = &self.home.talks;
        let profile = ProfileId::new("main");
        let thread = talks.add(workspace, &profile, None).unwrap().id;
        talks.watch(Some(&thread));
        thread
    }

    /// What Claude says to a message, which is a command of the stand-in.
    fn ask(&self, thread: &ThreadId, message: &str) -> String {
        self.home
            .talks
            .send(thread, message, SendMode::AfterTurn)
            .unwrap();
        let started = Instant::now();
        loop {
            let detail = self.home.talks.read(thread).unwrap();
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

/// Opens the window over a repository, with the stand-in for Claude.
fn open_with_claude(world: &World) -> Test {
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
    world.open(settings)
}

#[test]
fn claude_reads_the_pages_of_the_workspace_by_tools() {
    let world = World::with_prices();
    world.write("pages/long.mdx", &"A line of a long page.\n\n".repeat(3000));
    let test = open_with_claude(&world);
    test.write_price(None, "Apple");
    test.wait_for_titles(&test.scope(), &["long", "Prices"]);
    let thread = test.new_thread(&test.workspace);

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
        "projects/prices.mdx names no project, as projects/<project>/<page>.mdx does, list_pages says which there are (error)"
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
}

#[test]
fn claude_reads_the_pages_of_all_projects_that_are_not_put_away() {
    let world = World::with_prices();
    let test = open_with_claude(&world);
    test.write_price(None, "Apple");
    test.wait_for_titles(&test.scope(), &["Prices"]);
    let thread = test.new_thread(&test.workspace);

    let (shop, office) = (test.project("Shop"), test.project("Back/front Ž"));
    let old = test.project("Old");
    for (project, name) in [(&shop, "Cake"), (&office, "Chair"), (&old, "Radio")] {
        test.write_price(Some(project), name);
        test.wait_for_titles(&Scope::Project(project.clone()), &["Prices"]);
    }
    test.home.projects.set_archived(&old, true).unwrap();
    let list = test.ask(&thread, "tool list_pages {}");
    assert!(list.starts_with("# Workspace\n\n- `prices.mdx`"), "{list}");
    for of_project in [
        "# Project Shop\n\n- `projects/Shop/prices.mdx` Prices",
        "# Project Back/front Ž\n\n- `projects/Back%2Ffront Ž/prices.mdx` Prices",
    ] {
        assert!(list.contains(of_project), "{list}");
    }
    assert!(!list.contains("Old"), "{list}");
    let read = |page: &str| {
        let input = json!({ "page": page });
        test.ask(&thread, &format!("tool read_page {input}"))
    };
    for (page, own, other) in [
        ("projects/Shop/prices.mdx", "Cake", "Chair"),
        ("projects/Back%2Ffront Ž/prices.mdx", "Chair", "Cake"),
    ] {
        let page = read(page);
        assert!(page.contains(own) && !page.contains(other), "{page}");
        assert!(!page.contains("Apple"), "{page}");
    }
    let archived = read("projects/Old/prices.mdx");
    assert!(archived.contains("no project Old"), "{archived}");
    let search = |query: &str| {
        let input = json!({ "query": query });
        test.ask(&thread, &format!("tool search_pages {input}"))
    };
    let found = search("chair");
    assert!(
        found.starts_with("- `projects/Back%2Ffront Ž/prices.mdx` Prices\n"),
        "{found}"
    );
    assert_eq!(search("radio"), "No page has these words.");

    // A thread in a worktree has the same ones.
    let worktree = test.open_worktree();
    let inner = test.new_thread(&worktree);
    assert_eq!(test.ask(&inner, "tool list_pages {}"), list);
}

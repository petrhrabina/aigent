//! What a library of templates remembers, over answers that count how often they are asked.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::{
    collections::BTreeSet,
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use domain::{PageScope, ProjectId, Rows, WorkspaceId};
use pages::{Answers, Library, Templates};

/// A query is the name of a view. Those in `full` have a row, and `broken` fails.
struct Views {
    full: BTreeSet<String>,
    read: BTreeSet<String>,
    asked: Arc<AtomicUsize>,
}

impl Answers for Views {
    fn rows(&mut self, sql: &str, _: usize) -> Result<Rows, String> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        if sql == "broken" {
            return Err("it is broken".to_string());
        }
        self.read.insert(sql.to_string());
        let count = usize::from(self.full.contains(sql));
        Ok(Rows {
            rows: vec![vec![domain::Cell::Integer(1)]; count],
            ..Rows::default()
        })
    }

    fn has_rows(&mut self, sql: &str, _: bool) -> Result<bool, String> {
        Ok(!self.rows(sql, 1)?.rows.is_empty())
    }

    fn read_views(&self) -> BTreeSet<String> {
        self.read.clone()
    }
}

struct World {
    library: Library,
    full: Arc<Mutex<BTreeSet<String>>>,
    asked: Arc<AtomicUsize>,
}

fn section(view: &str) -> String {
    format!("<Section title=\"A\">\n<Table query=\"{view}\"/>\n</Section>")
}

fn world(pages: &[(&str, String)]) -> World {
    let mut templates = Templates::default();
    for (id, source) in pages {
        templates.insert(id, Ok(source.clone()));
    }
    let full = Arc::<Mutex<BTreeSet<String>>>::default();
    let asked = Arc::<AtomicUsize>::default();
    let library = Library::new(templates, {
        let (full, asked) = (full.clone(), Arc::clone(&asked));
        move |_| {
            Ok(Box::new(Views {
                full: full.lock().unwrap().clone(),
                read: BTreeSet::new(),
                asked: asked.clone(),
            }) as Box<dyn Answers>)
        }
    });
    World {
        library,
        full,
        asked,
    }
}

fn a() -> PageScope {
    PageScope::Workspace(WorkspaceId::new("a"))
}

impl World {
    fn ids(&self, scope: &PageScope) -> Vec<String> {
        let pages = self.library.search(scope, "").unwrap().items;
        pages.into_iter().map(|it| it.id).collect()
    }

    /// How many queries the call has asked.
    fn asked<T>(&self, call: impl FnOnce() -> T) -> usize {
        let before = self.asked.load(Ordering::Relaxed);
        call();
        self.asked.load(Ordering::Relaxed) - before
    }

    fn changed(&self, view: &str) -> pages::Changed {
        self.library
            .views_changed(&[view.to_string()].into(), |_| true)
    }
}

#[test]
fn a_page_is_asked_about_again_only_after_a_change_of_what_it_reads() {
    let world = world(&[
        ("one.mdx", section("one")),
        ("two.mdx", section("two")),
        ("text.mdx", "Always".to_string()),
    ]);
    assert_eq!(world.ids(&a()), ["text.mdx"]);
    assert_eq!(world.asked(|| world.ids(&a())), 0);
    assert!(!world.changed("other").has_list);
    assert_eq!(world.asked(|| world.ids(&a())), 0);

    world.full.lock().unwrap().insert("one".to_string());
    assert!(world.changed("one").has_list);
    assert_eq!(world.asked(|| assert_eq!(world.ids(&a()).len(), 2)), 1);
    // Another owner has answers of its own.
    let project = PageScope::Project(ProjectId::new("p"));
    assert_eq!(world.asked(|| world.ids(&project)), 2);
    let of_project = |scope: &PageScope| matches!(scope, PageScope::Project(_));
    let views = ["one".to_string()].into();
    assert!(world.library.views_changed(&views, of_project).has_list);
    assert_eq!(world.asked(|| world.ids(&a())), 0);
    assert_eq!(world.asked(|| world.ids(&project)), 1);
}

#[test]
fn whoever_reads_a_page_hears_of_its_change_once() {
    let world = world(&[
        ("one.mdx", section("one")),
        ("broken.mdx", section("broken")),
    ]);
    let read = |id: &str| world.library.follow(&a(), id);
    let of = |id: &str| (a(), id.to_string());
    read("one.mdx").unwrap();
    assert_eq!(world.changed("two").pages, []);
    assert_eq!(world.changed("one").pages, [of("one.mdx")]);
    assert_eq!(world.changed("one").pages, [], "nobody has read it since");
    // One with a mistake can be another after any change.
    read("broken.mdx").unwrap();
    assert_eq!(world.changed("two").pages, [of("broken.mdx")]);

    // One that is not there waits only for its file.
    read("new.mdx").unwrap_err();
    assert_eq!(world.changed("one").pages, []);
    let mut templates = world.library.templates();
    templates.insert("new.mdx", Ok("New".to_string()));
    let changed = world.library.set_templates(templates.clone());
    assert_eq!(
        (changed.pages, changed.has_list),
        (vec![of("new.mdx")], true)
    );
    read("new.mdx").unwrap();
    let same = world.library.set_templates(templates.clone());
    assert_eq!(same, pages::Changed::default());
    templates.remove("new.mdx");
    let changed = world.library.set_templates(templates);
    assert_eq!(changed.pages, [of("new.mdx")]);

    // A look by itself is not told of anything.
    world.library.page(&a(), "one.mdx").unwrap();
    assert_eq!(world.changed("one").pages, []);
}

#[test]
fn the_list_is_by_the_heads_and_a_folder_is_where_its_first_page_is() {
    let head =
        |title: &str, order: &str| format!("---\ntitle: {title}\n{order}\n---\nx");
    let world = world(&[
        ("a.mdx", head("Zebra", "order: 1")),
        ("b.mdx", head("beta", "icon: scale")),
        ("c.mdx", head("Alpha", "")),
        ("in/d.mdx", head("Inner", "order: 2")),
        ("in/hidden.mdx", section("none")),
        ("none/e.mdx", section("none")),
        ("in.mdx", head("Like the folder", "order: 3")),
    ]);
    let ids = |folder: &str| -> Vec<String> {
        let pages = world.library.folder(&a(), folder).unwrap().items;
        pages.into_iter().map(|it| it.id).collect()
    };
    assert_eq!(ids(""), ["a.mdx", "in", "in.mdx", "c.mdx", "b.mdx"]);
    assert_eq!(ids("in"), ["in/d.mdx"]);
    assert_eq!(ids("none"), [] as [String; 0]);
    world.library.folder(&a(), "nowhere").unwrap_err();
    let found = world.library.search(&a(), "BET").unwrap().items;
    assert_eq!(found[0].icon.as_deref(), Some("scale"));
    assert_eq!(found.len(), 1);
}

#[test]
fn files_are_read_with_their_folders_and_one_does_not_hide_the_others() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    for name in ["guides", "projects", ".git"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("in.mdx"), "x").unwrap();
    }
    fs::write(root.join("a.mdx"), "x").unwrap();
    fs::write(root.join(".b.mdx"), "x").unwrap();
    fs::write(root.join("c.md"), "x").unwrap();
    fs::write(root.join("wrong.mdx"), [0xff, 0xfe]).unwrap();
    let (templates, problems) = Templates::read(root, Some("projects"));
    assert_eq!(problems, []);
    let library = Library::new(templates, |_| {
        Ok(Box::new(Views {
            full: BTreeSet::new(),
            read: BTreeSet::new(),
            asked: Arc::default(),
        }) as Box<dyn Answers>)
    });
    let pages = library.search(&a(), "").unwrap().items;
    let ids: Vec<_> = pages.iter().map(|it| it.id.as_str()).collect();
    assert_eq!(ids, ["a.mdx", "guides/in.mdx", "wrong.mdx"]);
    let error = library.page(&a(), "wrong.mdx").unwrap_err();
    assert!(error.message.contains("wrong.mdx"), "{error}");

    let (none, problems) = Templates::read(&root.join("nowhere"), None);
    assert!(none.is_empty() && problems.is_empty());
    let (_, problems) = Templates::read(&root.join("a.mdx"), None);
    assert_eq!(problems.len(), 1);
}

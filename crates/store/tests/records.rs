//! The kinds of records, and records written and read by the views of their schemas.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

mod support;

use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex},
};

use domain::{ErrorKind, ProjectId, RunId, ThreadId, WorkspaceId};
use paths::Directory;
use proptest::prelude::*;
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use store::{Owner, Store, ThreadMeta, ViewsChanged, Which};
use support::{World, owner, price, prices, record};

const ALL: &str = "select key, name, price, active from price_list
                   where workspace = :workspace order by key";

#[test]
fn schemas_are_in_the_home_folder() {
    let folder = tempfile::tempdir().unwrap();
    Directory::set_home(folder.path().to_path_buf()).unwrap();
    let store = Store::open(&Directory::database_path().unwrap()).unwrap();
    let loaded = store.load_schemas(&Directory::schema_directory().unwrap());
    assert_eq!(loaded.unwrap().items, [] as [store::Kind; 0]);
}

#[test]
fn a_schema_is_a_view_with_its_properties() {
    let world = World::new();
    world.schema("price_list", &prices());
    let kinds = world.load().items;
    assert_eq!(kinds.len(), 1);
    assert_eq!(kinds[0].name, "price_list");
    assert_eq!(
        kinds[0].columns.iter().collect::<BTreeSet<_>>(),
        ["workspace", "project", "key", "name", "price", "active"]
            .map(str::to_string)
            .iter()
            .collect()
    );

    let shop = world.workspace("shop");
    let other = world.workspace("other");
    world
        .store
        .write_records(vec![
            price(&shop, "b", "Bread", 42.5),
            price(&shop, "a", "O'Apple \"x\"", 120.0),
            price(&other, "a", "Of another", 1.0),
        ])
        .unwrap();
    assert_eq!(
        world.rows(&shop, ALL),
        [
            ["a", "O'Apple \"x\"", "120", "0"],
            ["b", "Bread", "42.5", "1"]
        ]
    );
}

#[test]
fn a_key_writes_the_record_anew() {
    let (world, shop) = World::with_prices();
    let project = Owner {
        project: Some(ProjectId::new("p")),
        ..shop.clone()
    };
    let write = |records| world.store.write_records(records).unwrap();
    write(vec![price(&shop, "a", "Apple", 1.0)]);
    write(vec![
        price(&shop, "a", "Pear", 2.0),
        // The same key of a project is another record.
        price(&project, "a", "Plum", 3.0),
    ]);
    let names = "select project, name from price_list order by name";
    assert_eq!(world.rows(&shop, names), [["-", "Pear"], ["p", "Plum"]]);

    // Without a key there is nothing to write anew.
    let data = json!({ "name": "Note", "price": 0 });
    for _ in 0..2 {
        write(vec![record(&project, "price_list", None, data.clone())]);
    }
    let count = "select count(*) from price_list where project = :project";
    assert_eq!(world.rows(&project, count), [["3"]]);

    let remove = |owner, which| {
        let removed = world.store.remove_records("price_list", owner, which);
        removed.unwrap()
    };
    assert_eq!(remove(&shop, Which::Key("nothing")), 0);
    assert_eq!(remove(&project, Which::Key("a")), 1);
    assert_eq!(remove(&project, Which::All), 2);
    assert_eq!(world.rows(&shop, names), [["-", "Pear"]]);
}

#[test]
fn a_record_that_does_not_fit_stops_all_of_them() {
    let (world, shop) = World::with_prices();
    let refused = |records| {
        let error = world.store.write_records(records).unwrap_err();
        assert_eq!(
            world.rows(&shop, ALL),
            [] as [std::vec::Vec<std::string::String>; 0]
        );
        error
    };
    let good = || price(&shop, "a", "Apple", 1.0);

    let error = refused(vec![
        good(),
        record(&shop, "price_list", Some("b"), json!({ "price": "1" })),
    ]);
    assert_eq!(error.kind, ErrorKind::Refused);
    for part in ["record 2 (b) of price_list", "/price: ", "\"name\""] {
        assert!(error.message.contains(part), "{error}");
    }
    let error = refused(vec![good(), good()]);
    assert!(error.message.contains("the key of an earlier"), "{error}");
    let error = refused(vec![good(), record(&shop, "bread", None, json!({}))]);
    assert_eq!(error.kind, ErrorKind::NotFound);
    assert!(error.message.contains("bread.json"), "{error}");
    let nobody = owner(WorkspaceId::new("nobody"));
    let error = refused(vec![good(), price(&nobody, "a", "Apple", 1.0)]);
    assert_eq!(error.kind, ErrorKind::NotFound);
}

#[test]
fn a_record_knows_its_run_and_time() {
    let (world, shop) = World::with_prices();
    let mut written = price(&shop, "a", "Apple", 1.0);
    written.run = Some(RunId::new("run-1"));
    world.store.write_records(vec![written]).unwrap();
    let connection = Connection::open(world.database()).unwrap();
    let is_there: bool = connection
        .query_row(
            "SELECT run = 'run-1' AND abs(time - 1000 * unixepoch()) < 60000 FROM record",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(is_there);
}

#[test]
fn a_broken_schema_is_told_and_the_others_work() {
    let world = World::new();
    world.schema("price_list", &prices());
    let with = |name: &str| json!({ "type": "object", "properties": { name: {} } });
    let twice = json!({ "type": "object", "properties": { "a": {}, "A": {} } });
    for (kind, schema, reason) in [
        ("list", json!({ "type": "array" }), r#""type": "object""#),
        (
            "empty",
            json!({ "type": "object" }),
            r#"needs "properties""#,
        ),
        ("typo", json!({ "type": "thing" }), "/type: "),
        ("other_file", json!({ "$ref": "money.json" }), "money.json"),
        ("own", with("Key"), "has the column key already"),
        ("nameless", with(""), "cannot have the name"),
        ("twice", twice, "twice"),
        ("Ceník", prices(), "only small letters"),
        ("9lives", prices(), "begins with a letter"),
        ("record", prices(), "belongs to the application"),
        ("workspaces", prices(), "belongs to the application"),
        ("order", prices(), "a query could not read order"),
        ("record_key", prices(), "a query could not read record_key"),
    ] {
        world.schema(kind, &schema);
        let loaded = world.load();
        assert_eq!(loaded.items.len(), 1, "{kind}");
        let [problem] = &loaded.problems[..] else {
            panic!("{kind}: {:?}", loaded.problems);
        };
        assert!(
            problem.message.contains(&format!("{kind}.json"))
                && problem.message.contains(reason),
            "{kind}: {problem}"
        );
        std::fs::remove_file(world.schemas().join(format!("{kind}.json"))).unwrap();
    }
    world.schema_text("half", "{ \"type\"");
    let problems = world.load().problems;
    assert!(problems[0].message.contains("line 1"), "{problems:?}");

    assert!(world.store.load_schemas(Path::new("/nowhere")).is_err());
}

/// The rule for names is written by hand, so it has to know each table there is.
#[test]
fn no_kind_takes_the_name_of_the_application() {
    let world = World::new();
    let connection = Connection::open(world.database()).unwrap();
    let mut names = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type IN ('table', 'view')")
        .unwrap();
    let names = names.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let mut count = 0;
    for name in names.map(Result::unwrap) {
        world.schema(&name, &prices());
        count += 1;
    }
    let loaded = world.load();
    assert_eq!(loaded.items, [] as [store::Kind; 0]);
    let belongs = |it: &&domain::BackendError| it.message.contains("belongs to");
    assert_eq!(loaded.problems.iter().filter(belongs).count(), count);
}

#[test]
fn records_outlive_a_change_of_their_schema() {
    let (world, shop) = World::with_prices();
    world
        .store
        .write_records(vec![
            price(&shop, "a", "Apple", 1.0),
            price(&shop, "b", "Bread", 200.0),
        ])
        .unwrap();
    // The same schema again is no change.
    assert_eq!(world.load().problems, []);

    let mut changed = prices();
    changed["properties"]["price"]["maximum"] = json!(100);
    changed["properties"]["unit"] = json!({ "type": "string" });
    changed["properties"]
        .as_object_mut()
        .unwrap()
        .remove("active");
    changed["additionalProperties"] = json!(true);
    world.schema("price_list", &changed);
    let problems = world.load().problems;
    assert_eq!(problems.len(), 1);
    for part in ["1 of 2 records of price_list", "b: /price: "] {
        assert!(problems[0].message.contains(part), "{problems:?}");
    }
    assert_eq!(
        world.rows(&shop, "select name, price, unit from price_list"),
        [["Apple", "1", "-"], ["Bread", "200", "-"]]
    );
    let gone = world.query(&shop, ALL).unwrap_err();
    assert!(gone.contains("no such column: active"), "{gone}");
    // It is told once, with the change.
    assert_eq!(world.load().problems, []);
}

#[test]
fn a_schema_that_broke_leaves_the_last_good_one() {
    let (world, shop) = World::with_prices();
    world.schema_text("price_list", "{");
    for _ in 0..2 {
        let loaded = world.load();
        assert_eq!((loaded.items.len(), loaded.problems.len()), (1, 1));
        let records = vec![price(&shop, "a", "Apple", 1.0)];
        world.store.write_records(records).unwrap();
        assert_eq!(world.rows(&shop, ALL).len(), 1);
    }
    // Also after a restart.
    let again = Store::open(&world.database()).unwrap();
    assert_eq!(again.load_schemas(&world.schemas()).unwrap().items.len(), 1);
    let bad = vec![record(&shop, "price_list", None, json!({}))];
    assert_eq!(
        again.write_records(bad).unwrap_err().kind,
        ErrorKind::Refused
    );
}

#[test]
fn records_wait_for_a_schema_that_is_gone() {
    let (world, shop) = World::with_prices();
    let apple = || vec![price(&shop, "a", "Apple", 1.0)];
    world.store.write_records(apple()).unwrap();
    let file = world.schemas().join("price_list.json");
    std::fs::remove_file(&file).unwrap();
    for _ in 0..2 {
        let loaded = world.load();
        assert_eq!(loaded.items, [] as [store::Kind; 0]);
        let problem = &loaded.problems[0].message;
        assert!(problem.contains("price_list.json is gone"), "{problem}");
        assert!(problem.contains("1 of them"), "{problem}");
    }
    let error = world.query(&shop, ALL).unwrap_err();
    assert!(error.contains("no such table: price_list"), "{error}");
    assert!(
        error.contains("There are: projects, runs, threads, workspaces"),
        "{error}"
    );
    assert!(world.store.write_records(apple()).is_err());

    world.schema("price_list", &prices());
    assert_eq!(world.load().problems, []);
    assert_eq!(world.rows(&shop, ALL).len(), 1);
}

#[test]
fn records_wait_for_a_workspace_that_was_removed() {
    let (world, shop) = World::with_prices();
    let other = world.workspace("other");
    let records = vec![
        price(&shop, "a", "Apple", 1.0),
        price(&other, "a", "Bread", 2.0),
    ];
    world.store.write_records(records).unwrap();
    let names = "select name from price_list order by name";

    world.store.remove_workspace(&shop.workspace).unwrap();
    assert_eq!(world.rows(&other, names), [["Bread"]]);
    world.workspace("third");
    assert_eq!(world.rows(&other, names), [["Bread"]]);
    let again = world.workspace("shop");
    assert_ne!(again, shop);
    assert_eq!(world.rows(&again, ALL)[0][1], "Apple");
}

#[test]
fn who_listens_hears_of_each_change_that_a_page_can_see() {
    let (world, shop) = World::with_prices();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let listener = heard.clone();
    world
        .store
        .on_views_changed(move |it| listener.lock().unwrap().push(it.clone()));
    let news = || std::mem::take(&mut *heard.lock().unwrap());
    let change = |views: &[&str], of: Option<&Owner>| ViewsChanged {
        views: views.iter().map(ToString::to_string).collect(),
        workspace: of.map(|it| it.workspace.clone()),
    };

    let records = vec![
        price(&shop, "a", "Apple", 1.0),
        price(&shop, "b", "Bread", 1.0),
    ];
    world.store.write_records(records).unwrap();
    assert_eq!(news(), [change(&["price_list"], Some(&shop))]);
    let bad = vec![record(&shop, "price_list", None, json!({}))];
    world.store.write_records(bad).unwrap_err();
    let remove = |key| {
        let which = Which::Key(key);
        world.store.remove_records("price_list", &shop, which)
    };
    remove("nothing").unwrap();
    assert_eq!(news(), []);
    remove("b").unwrap();
    assert_eq!(news(), [change(&["price_list"], Some(&shop))]);

    world.load();
    assert_eq!(news(), []);
    let mut wider = prices();
    wider["properties"]["unit"] = json!({});
    world.schema("price_list", &wider);
    world.load();
    assert_eq!(news(), [change(&["price_list"], None)]);

    let mut meta = ThreadMeta {
        thread: ThreadId::new("t"),
        workspace: Some(shop.workspace.clone()),
        cwd: "/code/shop".into(),
        project: None,
        is_placed: false,
        unread: true,
        draft: "a".into(),
        created: None,
        options: None,
        queue: Vec::new(),
    };
    world.store.set_thread_meta(&meta).unwrap();
    assert_eq!(news(), [change(&["threads"], None)]);
    // No page can see a draft.
    meta.draft = "ab".into();
    world.store.set_thread_meta(&meta).unwrap();
    assert_eq!(news(), []);
    world.store.remove_thread_meta(&meta.thread).unwrap();
    assert_eq!(news(), [change(&["threads"], None)]);

    world
        .store
        .rename_workspace(&shop.workspace, "Shop")
        .unwrap();
    world.store.move_workspace(&shop.workspace, 0).unwrap();
    assert_eq!(news(), vec![change(&["workspaces"], None); 2]);
    world.store.remove_workspace(&shop.workspace).unwrap();
    let all = change(&["price_list", "projects", "threads", "workspaces"], None);
    assert_eq!(news(), [all]);
    world.workspace("shop");
    let back = change(&["price_list", "projects", "workspaces"], None);
    assert_eq!(news(), [back]);

    let main = std::path::Path::new("/code/shop");
    let project = world.store.add_project(main, "Invoices", "").unwrap();
    world.store.set_project_archived(&project.id, true).unwrap();
    assert_eq!(news(), vec![change(&["projects"], None); 2]);
}

mod properties {
    use super::*;

    fn name() -> impl Strategy<Value = String> {
        prop_oneof![
            "[a-zA-Z_ ]{1,8}",
            // What means something in SQL, in JSON or in a path of SQLite.
            proptest::collection::vec(
                prop::sample::select(vec![
                    "'", "\"", "\\", ".", "$", "[0]", ";", "--", "/*", "\n",
                    "\u{1}", ":a", "?", "é", "🦭", "a", "\\u0061", "`", "%", "#",
                ]),
                1..6
            )
            .prop_map(|parts| parts.concat()),
            any::<String>(),
        ]
    }

    proptest! {
        /// Whatever a property is called, its column has its value and nothing else happens.
        #[test]
        fn a_property_of_any_name_is_read(names in prop::collection::vec(name(), 1..5)) {
            let mut lower = BTreeSet::from(["workspace", "project", "key"].map(str::to_string));
            let names: Vec<_> = names
                .into_iter()
                .filter(|it| !it.is_empty() && !it.contains('\0'))
                .filter(|it| lower.insert(it.to_ascii_lowercase()))
                .collect();
            prop_assume!(!names.is_empty());

            let world = World::new();
            let properties: Map<_, _> =
                names.iter().map(|it| (it.clone(), json!({}))).collect();
            world.schema("thing", &json!({ "type": "object", "properties": properties }));
            let loaded = world.load();
            prop_assert_eq!(&loaded.problems, &[]);
            let shop = world.workspace("shop");
            let data: Map<_, _> = names
                .iter()
                .enumerate()
                .map(|(index, it)| (it.clone(), json!(format!("value {index}"))))
                .collect();
            let records = vec![record(&shop, "thing", None, Value::Object(data))];
            world.store.write_records(records).unwrap();

            let read = world.query(&shop, "select * from thing").unwrap();
            prop_assert_eq!(&read.columns, &loaded.items[0].columns);
            for (index, name) in names.iter().enumerate() {
                let at = read.columns.iter().position(|it| it == name).unwrap();
                prop_assert_eq!(read.rows[0][at].to_string(), format!("value {index}"));
            }
        }
    }
}

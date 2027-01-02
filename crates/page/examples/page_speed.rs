//! Measures pages over many records: the write, one page with ten queries, and the question which of
//! fifty pages have something to show.
//!
//! `cargo run --release -p page --example page_speed [-- number of records]`

use std::{
    env,
    time::{Duration, Instant},
};

use db::Database;
use page::Template;
use record::{Owner, Record, Records};
use serde_json::json;
use workspace::LocalStore;

fn main() {
    let count = env::args().nth(1).map_or(100_000, |it| {
        it.parse().expect("the argument is the number of records")
    });
    let folder = tempfile::tempdir().expect("a temporary folder");
    let database = Database::open(&folder.path().join("aigent.db"));
    let database = database.expect("a database");
    let store = Records::new(database.clone());
    let schemas = folder.path().join("schema");
    fs::create_dir(&schemas).expect("a folder for schemas");
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "price": { "type": "number" },
            "active": { "type": "boolean" },
            "note": { "type": "string" },
        },
        "required": ["name", "price"],
    });
    fs::write(schemas.join("item.json"), schema.to_string()).expect("a schema");
    let problems = store.load_schemas(&schemas).expect("schemas").problems;
    assert!(problems.is_empty(), "{problems:?}");
    let owner = Owner {
        workspace: LocalStore::new(database)
            .add_as("shop", "/code/shop".as_ref())
            .expect("a workspace")
            .id,
        project: None,
    };
    let records = (0..count)
        .map(|number: u64| Record {
            kind: "item".to_string(),
            owner: owner.clone(),
            key: Some(format!("item-{number}")),
            data: json!({
                "name": format!("Item {}", number * 7919 % count),
                "price": f64::from(u16::try_from(number % 1000).expect("under a thousand")) / 10.0,
                "active": number.is_multiple_of(2),
                "note": format!("A longer note of the item {number}, as an agent writes it"),
            }),
            run: None,
        })
        .collect();
    let start = Instant::now();
    store.write(records).expect("records");
    println!(
        "write of {count} records in one step: {:?}",
        start.elapsed()
    );

    let table =
        "<Table query=\"select name, price from item where workspace = :workspace
                 and active order by name\"/>";
    let sum = "<Value query=\"select sum(price) from item where workspace = :workspace\"/>";
    let last =
        "<List query=\"select key, name from item where workspace = :workspace
                and key = 'item-7'\"/>";
    let page = Template::parse(
        "page",
        &format!(
            "<Section title=\"A\">\n{}\n</Section>",
            [table, sum, last, sum, last, table, sum, last, sum, last].join("\n\n")
        ),
    );
    measure("page with ten queries", || {
        let (page, _) =
            page.evaluate(&mut store.queries(owner.clone()).expect("queries"));
        assert_eq!(page.blocks.len(), 1);
    });
    let (made, _) =
        page.evaluate(&mut store.queries(owner.clone()).expect("queries"));
    measure("its Markdown", || {
        assert_ne!(page::markdown(&made), "");
    });

    measure_offers(&store, &owner);

    let source = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/products/pages.md"
    ))
    .expect("the document");
    let source = source.split("```mdx\n").nth(1).unwrap_or_default();
    let source = source.split("\n```").next().unwrap_or_default();
    measure("reading of a template", || {
        assert_eq!(Template::parse("page", source).title, "Ceník");
    });
}

/// The best and the middle of five runs.
fn measure(what: &str, run: impl Fn()) {
    let mut times: Vec<Duration> = (0..5)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .collect();
    times.sort();
    println!("{what}: {:?}, middle {:?}", times[0], times[2]);
}

/// How long it takes to know which pages have something to show.
fn measure_offers(store: &Records, owner: &Owner) {
    let templates = |query: &str| -> Vec<_> {
        let section = format!(
            "<Section title=\"A\">\n<Table query=\"{query}\"/>\n</Section>\n\n"
        );
        (0..50)
            .map(|_| Template::parse("page", &section.repeat(3)))
            .collect()
    };
    for (name, query) in [
        (
            "with rows",
            "select name from item where workspace = :workspace and active order by name",
        ),
        (
            "of a kind without records here",
            "select name from item where workspace = 'other' order by name",
        ),
        (
            "where each record is looked at for nothing",
            "select name from item where workspace = :workspace and price &lt; 0",
        ),
    ] {
        let templates = templates(query);
        measure(&format!("which of 50 pages are offered, {name}"), || {
            let mut queries = store.queries(owner.clone()).expect("queries");
            let offered =
                templates.iter().filter(|it| it.is_offered(&mut queries).0);
            assert_eq!(offered.count(), if name == "with rows" { 50 } else { 0 });
        });
    }
}

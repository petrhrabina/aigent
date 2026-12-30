//! What a query of a template can do, and above all what it cannot.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

mod support;

use std::time::{Duration, Instant};

use db::Database;
use project::{ProjectId, Store as _};
use record::{Cell, Owner};
use rusqlite::Connection;
use serde_json::json;
use support::{World, price, prices, texts};

#[test]
fn the_parameters_are_of_the_page() {
    let (world, shop) = World::with_prices();
    let project = Owner {
        project: Some(ProjectId::new("p")),
        ..shop.clone()
    };
    let records = vec![
        price(&shop, "a", "Apple", 1.0),
        price(&project, "a", "Pear", 2.0),
        price(&world.workspace("other"), "a", "Plum", 3.0),
    ];
    world.records.write(records).unwrap();
    let of_project =
        "with mine as (select * from price_list where workspace = :workspace)
                      select name from mine where project is :project";
    assert_eq!(world.rows(&project, of_project), [["Pear"]]);
    let of_workspace = "select name from price_list
                        where workspace = :workspace and project is null;";
    assert_eq!(world.rows(&shop, of_workspace), [["Apple"]]);

    let error = world.query(&shop, of_project).unwrap_err();
    assert!(error.contains("only a page of a project"), "{error}");
    for parameter in [":price", "@workspace", "$project", "?", "?7"] {
        let sql = format!("select {parameter}");
        let error = world.query(&project, &sql).unwrap_err();
        assert!(error.contains("only :workspace and :project"), "{error}");
    }
}

#[test]
fn the_views_of_the_application_have_their_columns() {
    let (world, shop) = World::with_prices();
    add_thread(&world.database, &shop);
    let workspaces = world.query(&shop, "select * from workspaces").unwrap();
    assert_eq!(workspaces.columns, ["id", "name", "cwd", "position"]);
    assert_eq!(texts(&workspaces)[0][1..], ["shop", "/code/shop", "0"]);
    let threads = world.query(&shop, "select * from threads").unwrap();
    assert_eq!(
        threads.columns,
        ["id", "workspace", "project", "cwd", "unread"]
    );
    let workspace = shop.workspace.as_str();
    let expected = ["t", workspace, "-", "/code/shop", "1"];
    assert_eq!(texts(&threads), [expected]);

    let main = std::path::Path::new("/code/shop");
    let project = world.projects().add(main, "Invoices", "All").unwrap();
    // One whose workspace was removed is in no view.
    let gone = std::path::Path::new("/code/gone");
    world.projects().add(gone, "Old", "").unwrap();
    let projects = world.query(&shop, "select * from projects").unwrap();
    assert_eq!(
        projects.columns,
        ["id", "workspace", "name", "description", "archived"]
    );
    let expected = [project.id.as_str(), workspace, "Invoices", "All", "0"];
    assert_eq!(texts(&projects), [expected]);
}

/// A thread `t` of `owner`, with what no page can read.
fn add_thread(database: &Database, owner: &Owner) {
    let workspace = owner.workspace.to_string();
    let add = move |it: &rusqlite::Transaction| {
        it.execute(
            "INSERT INTO thread_meta (conversation, workspace, cwd, unread, draft, options, queue)
             VALUES ('t', ?1, '/code/shop', 1, 'secret', '\"secret\"', '[\"secret\"]')",
            [workspace],
        )?;
        Ok::<_, db::Error>(())
    };
    database.write(add).unwrap();
}

#[test]
fn nothing_can_be_changed() {
    let (world, shop) = World::with_prices();
    let records = vec![price(&shop, "a", "Apple", 1.0)];
    world.records.write(records).unwrap();
    let folder = world.schemas();
    let file = folder.join("out.db");
    let file = file.display();
    let state = || {
        let connection = Connection::open(world.file()).unwrap();
        let state: String = connection
            .query_row(
                "SELECT json_array((SELECT group_concat(sql) FROM sqlite_schema),
                     (SELECT group_concat(data) FROM record),
                     (SELECT user_version FROM pragma_user_version),
                     (SELECT group_concat(name) FROM workspace))",
                [],
                |row| row.get(0),
            )
            .unwrap();
        state
    };
    let before = state();
    let files = || fs::read_dir(&folder).unwrap().count();

    for sql in [
        "insert into record (kind, data, time) values ('price_list', '{}', 0)",
        "insert into price_list (key) values ('x')",
        "update workspace set name = 'x'",
        "update workspaces set name = 'x' returning name",
        "delete from record returning id",
        "with a as (select 1) delete from record",
        "replace into ui_state values ('a', '1')",
        "drop table record",
        "drop view price_list",
        "create table a (b)",
        "create temp table a (b)",
        "create temp view workspaces as select 1",
        "create temp trigger a after insert on record begin select 1; end",
        "create virtual table temp.a using fts5(b)",
        "alter table record rename to a",
        "reindex",
        "analyze",
        "vacuum",
        &format!("vacuum into '{file}'"),
        &format!("attach '{file}' as a"),
        &format!("attach 'file:{file}?mode=rwc' as a"),
        "detach main",
        "begin",
        "commit",
        "rollback",
        "savepoint a",
        "pragma query_only = off",
        "pragma user_version = 9",
        "pragma user_version",
        "pragma writable_schema = on",
        "pragma journal_mode = delete",
        "pragma table_info(record)",
        "select * from pragma_table_info('record')",
        "select * from pragma_user_version",
        "select * from pragma_journal_mode('delete')",
        "select load_extension('/tmp/a')",
        "select fts3_tokenizer('simple')",
        "select fts3_tokenizer('a', x'00')",
        "explain delete from record",
        "explain select 1",
        "explain query plan select 1",
        "select 1; delete from record",
        "select 1; select 2",
        "",
        "-- nothing",
    ] {
        let result = world.query(&shop, sql);
        let error = result.err().unwrap_or_else(|| panic!("allowed: {sql}"));
        assert_ne!(error, "");
        let mut queries = world.records.queries(shop.clone()).unwrap();
        assert!(queries.has_rows(sql, false).is_err(), "{sql}");
        // The connection is as it was.
        let rows = queries.rows("select name from price_list", 9).unwrap();
        assert_eq!(texts(&rows), [["Apple"]], "{sql}");
    }
    assert_eq!(state(), before);
    assert_eq!(files(), 1);
}

#[test]
fn what_is_private_cannot_be_read() {
    let (world, shop) = World::with_prices();
    add_thread(&world.database, &shop);
    world.database.set_state("key", &json!("secret")).unwrap();
    for sql in [
        "select draft from thread_meta",
        "select * from main.thread_meta",
        "select count(*) from thread_meta",
        "select count(*) from thread_meta where queue like '%s%'",
        "select 1 from workspaces order by (select draft from thread_meta)",
        "select a.draft from (select * from thread_meta) as a",
        "select draft from (select draft from thread_meta) as threads",
        // A name of a view does not open more than the view shows.
        "with threads as (select draft from thread_meta) select * from threads",
        "with threads as (select queue from thread_meta) select * from threads",
        "with threads as (select options from thread_meta) select * from threads",
        "with threads as (select created from thread_meta) select * from threads",
        "with threads as (select value from ui_state) select * from threads",
        "with threads as (select count(*) from ui_state) select * from threads",
        "with threads as (select settings from workspace) select * from threads",
        "with threads as (select run from record) select * from threads",
        "with threads as (select schema from schema) select * from threads",
        "with threads as (select sql from sqlite_schema) select * from threads",
        "select value from ui_state",
        "select * from record",
        "select * from sqlite_schema",
        "select * from sqlite_master",
        "select * from sqlite_temp_master",
        "with record as (select draft from thread_meta) select * from record",
        "select count(*) from sqlite_schema",
        "select name from dbstat",
        "select data from sqlite_dbpage",
        "select * from bytecode('select 1')",
        "select rowid from threads",
        "select threads.draft from threads",
    ] {
        match world.query(&shop, sql) {
            Err(error) => assert!(!error.contains("secret"), "{sql}: {error}"),
            // A view has no `rowid`, SQLite can give a NULL for it.
            Ok(rows) => assert_eq!(rows.rows, [[Cell::Null]], "{sql}"),
        }
    }
    let error = world.query(&shop, "select * from thread_meta").unwrap_err();
    assert_eq!(
        error,
        "thread_meta cannot be read. There are: price_list, projects, runs, threads, workspaces"
    );
}

#[test]
fn what_sql_can_do_with_views_is_allowed() {
    let (world, shop) = World::with_prices();
    let records = vec![
        price(&shop, "a", "Apple", 1.0),
        price(&shop, "b", "Bread", 200.5),
    ];
    world.records.write(records).unwrap();
    for (sql, expected) in [
        ("select count(*) from price_list", "2"),
        ("select sum(price) from price_list", "201.5"),
        ("select 0.1 + 0.2", "0.3"),
        ("select 1e300", "1e300"),
        ("select -0.0", "0"),
        ("select null", "-"),
        ("select x'0102'", "2 bytes"),
        ("values (1)", "1"),
        ("select value from json_each('[7]')", "7"),
        ("select printf('%,.2f', 12345.678)", "12,345.68"),
        (
            "select strftime('%Y', date('2026-12-29', '-1 year'))",
            "2025",
        ),
        (
            "with recursive n(i) as (select 1 union all select i + 1 from n where i < 5)
             select max(i) from n",
            "5",
        ),
        (
            "select w.name || group_concat(p.name, '+') from price_list p
             join workspaces w on w.id = p.workspace group by w.id",
            "shopApple+Bread",
        ),
        (
            "select name from (select name, row_number() over (order by price desc) as r
             from price_list) where r = 1 -- the end",
            "Bread",
        ),
    ] {
        assert_eq!(world.rows(&shop, sql), [[expected]], "{sql}");
    }
}

#[test]
fn a_query_without_end_is_stopped() {
    let (world, shop) = World::with_prices();
    let mut queries = world.records.queries(shop).unwrap();
    let endless = "with recursive n(i) as (select 1 union all select i + 1 from n)
                   select count(*) from n";
    for is_look in [false, true] {
        let start = Instant::now();
        let error = if is_look {
            queries.has_rows(endless, true).map(drop)
        } else {
            queries.rows(endless, 1).map(drop)
        };
        let error = error.unwrap_err().to_string();
        assert_eq!(error, "the query took more than 2 s and was stopped");
        assert!(start.elapsed() < Duration::from_secs(20));
    }
    // The next one has its own time.
    assert_eq!(texts(&queries.rows("select 1", 1).unwrap()), [["1"]]);
}

#[test]
fn many_or_large_rows_are_cut() {
    let (world, shop) = World::with_prices();
    let mut queries = world.records.queries(shop).unwrap();
    let numbers = "with recursive n(i) as (select 1 union all select i + 1 from n)
                   select i from n";
    let read = queries.rows(numbers, 10).unwrap();
    assert_eq!((read.rows.len(), read.has_more), (10, true));
    let read = queries.rows(&format!("{numbers} limit 10"), 10).unwrap();
    assert_eq!((read.rows.len(), read.has_more), (10, false));

    let large = "with recursive n(i) as (select 1 union all select i + 1 from n)
                 select hex(zeroblob(1000000)) from n";
    let read = queries.rows(large, 1000).unwrap();
    assert!(read.has_more && read.rows.len() < 20);
    let error = queries.rows("select zeroblob(1000000000)", 1).unwrap_err();
    assert!(error.to_string().contains("too big"), "{error}");
}

#[test]
fn an_error_says_where_it_is() {
    let (world, shop) = World::with_prices();
    let error = |sql: &str| world.query(&shop, sql).expect_err("the query is bad");
    assert_eq!(
        error("select name\nfrom price_list\nwhere prise > 1"),
        "no such column: prise (line 3 of the query)"
    );
    assert_eq!(
        error("select weight from price_list"),
        "no such column: weight"
    );
    assert!(error("choose 1").contains("near \"choose\": syntax error"));
    assert!(error("select json_extract('{', '$')").contains("malformed JSON"));
    let more = error("select 1; select 2");
    assert!(more.contains("more than one query"), "{more}");
    let write = error("delete from record");
    assert!(write.contains("only one SELECT"), "{write}");
}

#[test]
fn a_look_agrees_with_what_the_query_gives() {
    let (world, shop) = World::with_prices();
    let records = vec![price(&shop, "a", "Apple", 1.0)];
    world.records.write(records).unwrap();
    let mut queries = world.records.queries(shop).unwrap();
    for (sql, is_value, expected) in [
        ("select name from price_list order by price", false, true),
        ("select name from price_list where price > 5;", false, false),
        (
            "select name from price_list where price < 5; -- a",
            false,
            true,
        ),
        ("select name from price_list -- a", false, true),
        ("select null", false, true),
        ("select null", true, false),
        (
            "select sum(price) from price_list where price > 5",
            true,
            false,
        ),
        (
            "select count(*) from price_list where price > 5",
            true,
            true,
        ),
        ("select 1 where 0", true, false),
    ] {
        assert_eq!(queries.has_rows(sql, is_value), Ok(expected), "{sql}");
    }
    // Good only inside the brackets of an EXISTS.
    assert!(queries.has_rows("select 1) or (1", false).is_err());
    assert!(queries.has_rows("select nothing", false).is_err());
}

#[test]
fn all_queries_of_a_page_see_one_state() {
    let (world, shop) = World::with_prices();
    let mut queries = world.records.queries(shop.clone()).unwrap();
    assert!(queries.read_views().is_empty());
    let records = vec![price(&shop, "a", "Apple", 1.0)];
    world.records.write(records).unwrap();
    let mut wider = prices();
    wider["properties"]["unit"] = json!({});
    world.schema("price_list", &wider);
    world.load();
    let count = "select count(*) from price_list";
    assert_eq!(texts(&queries.rows(count, 1).unwrap()), [["0"]]);
    queries
        .has_rows("select id from workspaces", false)
        .unwrap();
    let read: Vec<_> = queries.read_views().into_iter().collect();
    assert_eq!(read, ["price_list", "workspaces"]);
    drop(queries);
    assert_eq!(world.rows(&shop, count), [["1"]]);
}

//! Templates over a real database: the page they make, and both its forms.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

mod support;

use domain::{Cell, PageBlock, Rows};
use pages::{Reads, Template, markdown};
use serde_json::json;
use support::{World, problems};
use workspace::LocalStore;

/// The example of the plan.
const PRICES: &str = r#"---
title: Ceník
icon: receipt
order: 30
---

<Section title="Aktivní položky">
  <Table query="select name, price from price_list
                where workspace = :workspace and active order by name" />
  Celkem: <Value query="select sum(price) from price_list
                        where workspace = :workspace and active" /> Kč
</Section>
"#;

#[test]
fn a_template_is_a_page_of_data() {
    let world = World::new();
    let template = Template::parse("prices", PRICES);
    assert_eq!(template.title, "Ceník");
    assert_eq!(template.icon.as_deref(), Some("receipt"));
    assert_eq!(template.order, Some(30));

    let page = world.page(&world.shop, PRICES);
    let text = |it: &str| Cell::Text(it.to_string());
    let table = Rows {
        columns: vec!["name".to_string(), "price".to_string()],
        rows: vec![
            vec![text("Apple"), Cell::Real(12.5)],
            vec![text("Bread | rye"), Cell::Integer(40)],
        ],
        has_more: false,
    };
    let section = PageBlock::Section {
        title: "Aktivní položky".to_string(),
        blocks: vec![
            PageBlock::Table(table),
            PageBlock::Text("Celkem: 52.5 Kč".to_string()),
        ],
    };
    assert_eq!(page.blocks, [section]);
    let mut queries = world.records.queries(world.shop.clone()).unwrap();
    let (_, reads) = template.evaluate(&mut queries);
    assert_eq!(reads, Reads::Views(["price_list".to_string()].into()));
    assert_eq!(
        markdown(&page),
        "# Ceník\n\n## Aktivní položky\n\n\
         | name | price |\n| --- | ---: |\n| Apple | 12.5 |\n| Bread \\| rye | 40 |\n\n\
         Celkem: 52.5 Kč\n"
    );
    assert_eq!(world.page(&world.empty, PRICES).blocks, []);
}

#[test]
fn a_section_is_hidden_only_when_all_its_queries_give_nothing() {
    let world = World::new();
    let titles = |template: &str| -> Vec<String> {
        fn collect(blocks: &[PageBlock], titles: &mut Vec<String>) {
            for block in blocks {
                if let PageBlock::Section { title, blocks } = block {
                    titles.push(title.clone());
                    collect(blocks, titles);
                }
            }
        }
        let mut titles = Vec::new();
        collect(&world.page(&world.empty, template).blocks, &mut titles);
        titles
    };
    let nothing =
        r#"<Table query="select 1 from price_list where workspace = :workspace"/>"#;
    let sum = r#"<Value query="select sum(price) from price_list where workspace = :workspace"/>"#;
    let one = r#"<List query="select 1"/>"#;
    let wrong = r#"<Table query="select 1 from nowhere"/>"#;
    for (inside, is_shown) in [
        (String::new(), true),
        ("Only a text".to_string(), true),
        (format!("Text\n\n{nothing}"), false),
        // A sum of nothing is a row with a NULL.
        (format!("Total: {sum}"), false),
        (format!("{nothing}\n\nTotal: {sum}"), false),
        (
            r#"<Value query="select count(*) from price_list where 0"/>"#
                .to_string(),
            true,
        ),
        (format!("{nothing}\n{one}"), true),
        (format!("{nothing}\n{wrong}"), true),
        (format!("Total: {sum} <Value/>"), true),
        (format!("{nothing}\n<Chart/>"), true),
        (
            format!("<Details title=\"More\">\n{nothing}\n</Details>"),
            false,
        ),
        (format!("<Details title=\"More\">\n{one}\n</Details>"), true),
    ] {
        let template = format!("<Section title=\"A\">\n{inside}\n</Section>");
        assert_eq!(titles(&template).len(), usize::from(is_shown), "{inside}");
    }

    let nested = format!(
        "<Section title=\"A\">\n<Section title=\"B\">\n{nothing}\n</Section>\n\
         <Section title=\"C\">\n{one}\n</Section>\n</Section>"
    );
    assert_eq!(titles(&nested), ["A", "C"]);
}

#[test]
fn a_page_with_nothing_to_show_is_not_offered() {
    let world = World::new();
    let is_offered = |template: &str| {
        let template = Template::parse("page", template);
        let mut queries = world.records.queries(world.empty.clone()).unwrap();
        template.is_offered(&mut queries).0
    };
    let hidden =
        "<Section title=\"A\">\n<Table query=\"select 1 where 0\"/>\n</Section>";
    assert!(!is_offered(hidden));
    assert!(!is_offered(&format!(
        "---\ntitle: A\n---\n{{/* note */}}\n{hidden}\n\n{hidden}"
    )));
    assert!(is_offered(&format!("{hidden}\n\nText")));
    assert!(is_offered("<Table query=\"select 1 where 0\"/>"));
    assert!(is_offered("<Section title=\"A\">"));
}

#[test]
fn each_component_has_its_form_for_an_agent() {
    let world = World::new();
    for (template, expected) in [
        (
            r#"<List query="select name, price, null, active from price_list order by name"/>"#,
            "- Apple · 12.5 · 1\n- Bread \\| rye · 40 · 1\n- Salt · 9 · 0",
        ),
        (
            r#"<List ordered query="select name from price_list order by name limit 2"/>"#,
            "1. Apple\n2. Bread \\| rye",
        ),
        (r#"<List query="select 1 where 0"/>"#, "_No items_"),
        (r#"<Table query="select 1 where 0"/>"#, "_No rows_"),
        (
            r#"<Table query='select "name" as [Jméno_], null as x from price_list limit 1'/>"#,
            "| Jméno\\_ | x |\n| --- | --- |\n| Apple |  |",
        ),
        (
            "<Details title=\"More *\">\nText\n\n<Section title=\"In\">\nB\n</Section>\n</Details>",
            "## More \\*\n\nText\n\n### In\n\nB",
        ),
        (
            "## *Now* <Value query=\"select '*a*' || char(10) || 'b'\"/>, <Value query=\"select null\"/>",
            "## *Now* \\*a\\* b, –",
        ),
        (r#"<Value query="select 7"/>"#, "7"),
        (
            "<Section title=\"A\">text <Value query=\"select 1\"/></Section>",
            "## A\n\ntext 1",
        ),
        (
            "<Section title=\"A\"><List query=\"select 1\"/></Section>",
            "## A\n\n- 1",
        ),
    ] {
        assert_eq!(world.markdown(template), format!("# page\n\n{expected}\n"));
    }
}

#[test]
fn details_know_whether_they_are_open() {
    let world = World::new();
    for (word, expected) in [("", false), ("open", true)] {
        let template = format!("<Details title=\"More\" {word}>\nText\n</Details>");
        let details = PageBlock::Details {
            title: "More".to_string(),
            is_open: expected,
            blocks: vec![PageBlock::Text("Text".to_string())],
        };
        assert_eq!(world.page(&world.shop, &template).blocks, [details]);
    }
}

#[test]
fn text_stays_as_it_was_written() {
    let world = World::new();
    let template = "\
<Section title=\"A\">
    First <Value query=\"select 1\"/> line
    and *second*.

    - item
      - inner <Value query=\"select 2\"/>

      more
    1. <Value query=\"select 3\"/>

    ```rust
    if a < b {
        import();
    }
    ```

    | a | b |
    | - | - |
    | `{x}` | <Value query=\"select printf('a%cb', char(124))\"/> |

    A \\{ bracket and 1 < 2.
</Section>";
    let expected = "\
First 1 line
and *second*.

- item
  - inner 2

  more

1. 3

```rust
if a < b {
    import();
}
```

| a | b |
| - | - |
| `{x}` | a\\|b |

A \\{ bracket and 1 < 2.";
    let page = world.page(&world.shop, template);
    let [PageBlock::Section { blocks, .. }] = &page.blocks[..] else {
        panic!("{page:?}");
    };
    assert_eq!(blocks[..], [PageBlock::Text(expected.to_string())]);

    let windows = template.replace('\n', "\r\n");
    let page = world.page(&world.shop, &windows);
    assert_eq!(problems(&page.blocks), []);
}

#[test]
fn sql_in_an_attribute_can_have_anything() {
    let world = World::new();
    for (attribute, expected) in [
        (r#""select '<b> > {x}'""#, "\\<b> > {x}"),
        (r#"'select "name" from price_list order by 1'"#, "Apple"),
        (
            r#""select 'a' || &quot;name&quot; from price_list order by 1""#,
            "aApple",
        ),
        ("\"select 1 -- one\n   + 1\"", "2"),
        ("\"select 'back\\slash'\"", "back\\slash"),
        ("\"select '`' || '🦭'\"", "\\`🦭"),
    ] {
        let markdown = world.markdown(&format!("<Value query={attribute} />"));
        assert_eq!(markdown, format!("# page\n\n{expected}\n"), "{attribute}");
    }
    // A blank line can be in a query between blocks, but not in one in a text.
    let blank = world.page(&world.shop, "<Table query=\"select 1\n\n   as one\" />");
    assert_eq!(problems(&blank.blocks), []);
}

#[test]
fn an_error_of_a_query_is_at_its_place_with_the_query() {
    let world = World::new();
    let template = "\
Before

<Section title=\"A\">

Text <Value query=\"select
  prise from price_list\"/>

After

<Table query=\"delete from record\"/>
</Section>";
    let page = world.page(&world.shop, template);
    let [PageBlock::Text(_), PageBlock::Section { blocks, .. }] = &page.blocks[..]
    else {
        panic!("{page:?}");
    };
    let [
        PageBlock::Text(text),
        PageBlock::Problem(value),
        PageBlock::Text(after),
        PageBlock::Problem(table),
    ] = &blocks[..]
    else {
        panic!("{blocks:?}");
    };
    assert_eq!((text.as_str(), after.as_str()), ("Text ⚠", "After"));
    assert_eq!(value.line, 5);
    assert_eq!(value.message, "no such column: prise (line 2 of the query)");
    assert_eq!(
        value.query.as_deref(),
        Some("select\nprise from price_list")
    );
    assert_eq!(table.line, 10);
    assert!(table.message.contains("only one SELECT"), "{table:?}");
    let markdown = markdown(&page);
    let expected = "**Line 10 of the template:** only one SELECT is allowed, it can begin with a \
                    WITH\n\n```sql\ndelete from record\n```";
    assert!(markdown.contains(expected), "{markdown}");
}

#[test]
fn a_mistake_says_its_line_and_what_is_known() {
    let world = World::new();
    for (template, line, expected) in [
        (
            "a\n\n<Chart query=\"x\"/>",
            3,
            "no component <Chart>, only Section, Table, List, Value",
        ),
        ("a\nb <b>x</b>", 2, "no component <b>"),
        ("<>a</>", 1, "no component <>"),
        (
            "a\n\n<Table sql=\"a\" query=\"select 1\"/>",
            3,
            "<Table> has no attribute sql, only query",
        ),
        (
            "<List query=\"select 1\" ordered=\"no\"/>",
            1,
            "ordered of <List> has no value",
        ),
        ("<Table />", 1, "<Table> needs the attribute query"),
        ("<Table query />", 1, "<Table> needs the attribute query"),
        (
            "a <Value query=\" \"/>",
            1,
            "<Value> needs the attribute query",
        ),
        (
            "<Section>\n\n<Value query=\"select 1\"/>\n</Section>",
            1,
            "<Section> needs the attribute title",
        ),
        (
            "<Table query=\"select 1\" query=\"select 2\"/>",
            1,
            "query twice",
        ),
        (
            "<Table query=\"select 1\">\nx\n</Table>",
            1,
            "<Table> has nothing inside",
        ),
        (
            "a <Value query=\"select 1\">x</Value>",
            1,
            "<Value> has nothing inside",
        ),
        (
            "a\n\n- b\n- <Table query=\"select 1\"/>",
            4,
            "<Table> is a block",
        ),
        ("a <Table query=\"select 1\"/>", 1, "<Table> is a block"),
        ("a\n\nb {x}", 3, "no JavaScript: {x}"),
        (
            "{items.map(i => i)}",
            1,
            "no JavaScript: {items.map(i => i)}",
        ),
        ("<Table query={sql}/>", 1, "no JavaScript: {sql}"),
        (
            "<Table {...a} query=\"select 1\"/>",
            1,
            "no JavaScript: {...a}",
        ),
        ("a\n\nimport a from 'b'", 3, "cannot begin with import"),
        (
            "export const a = 1",
            1,
            "cannot begin with import or export",
        ),
        // What is no MDX at all.
        (
            "a\n\n<Section title=\"A\">\n\nb",
            5,
            "closing tag for `<Section>`",
        ),
        ("<Section title=\"A\">\n</Table>", 2, "closing tag"),
        ("a <3", 1, "before name"),
        ("a\n\n<Table query=select/>", 3, "before attribute value"),
        ("<Table query=\"select 1/>\n\na", 3, "closing quote"),
        ("a <!-- b -->", 1, "to create a comment in MDX, use"),
        // The head.
        (
            "---\ntitle: A\nicons: b\n---\n",
            3,
            "expected one of `title`, `icon`, `order`",
        ),
        ("---\ntitle: A\norder: first\n---\n", 3, "order"),
        ("---\ntitle: [\n---\n", 0, "head of the template"),
    ] {
        let page = world.page(&world.shop, template);
        let problems = problems(&page.blocks);
        let [problem] = &problems[..] else {
            panic!("{template}: {problems:?}");
        };
        assert!(
            problem.message.contains(expected),
            "{template}: {problem:?}"
        );
        assert!(line == 0 || problem.line == line, "{template}: {problem:?}");
    }
}

#[test]
fn a_head_holds_when_the_rest_is_broken() {
    let template =
        Template::parse("a", "---\ntitle: Prices\norder: 3\n---\n<Section");
    assert_eq!(
        (template.title.as_str(), template.order),
        ("Prices", Some(3))
    );
    for text in [
        "",
        "---\n---\n",
        "---\n# a note\n---\ntext",
        "\u{feff}---\norder: 1\n---\n",
    ] {
        assert_eq!(Template::parse("name", text).title, "name", "{text:?}");
    }
    let bom = Template::parse("name", "\u{feff}---\norder: 1\n---\n");
    assert_eq!(bom.order, Some(1));
}

#[test]
fn what_was_cut_is_said() {
    let world = World::new();
    let numbers = |component: &str, count: usize| {
        let template = format!(
            "<{component} query=\"with recursive n(i) as (select 1 union all select i + 1 from n \
             where i &lt; {count}) select i from n\"/>"
        );
        let page = world.page(&world.shop, &template);
        let markdown = markdown(&page);
        let last = markdown.trim_end().lines().last().unwrap().to_string();
        (page.blocks, last)
    };
    let (_, last) = numbers("Table", 200);
    assert_eq!(last, "| 200 |");
    let (_, last) = numbers("Table", 201);
    assert_eq!(last, "_These are the first 200 rows of 201._");
    let (blocks, last) = numbers("Table", 5001);
    assert!(
        matches!(&blocks[0], PageBlock::Table(it) if it.rows.len() == 5000 && it.has_more)
    );
    assert_eq!(last, "_These are the first 200 rows of more than 5000._");
    let (blocks, last) = numbers("List", 201);
    assert!(
        matches!(&blocks[0], PageBlock::List { rows, .. } if rows.rows.len() == 200)
    );
    assert_eq!(last, "_These are the first 200 rows of more than 200._");
}

/// What Claude or a program writes to a record is only data.
#[test]
fn data_are_no_markup() {
    let world = World::new();
    let name = "</Table> <Value query=\"select 1\"/> {x} # | `a`\n\n# head";
    world.write("evil", json!({ "name": name, "price": 0, "active": true }));
    let template = "<Table query=\"select name from price_list where key = 'evil'\"/>\n\n\
                    <Value query=\"select name from price_list where key = 'evil'\"/>";
    let markdown = world.markdown(template);
    let line = "\\</Table> \\<Value query=\"select 1\"/> {x} # \\| \\`a\\` # head";
    let expected = format!("# page\n\n| name |\n| --- |\n| {line} |\n\n{line}\n");
    assert_eq!(markdown, expected);
}

/// The document for the user has an example of a schema and of a template, and they work.
#[test]
fn the_example_of_the_document_works() {
    let document = include_str!("../../../docs/pages.md");
    let block = |language: &str| {
        let start = document.find(&format!("```{language}\n")).unwrap();
        let inside = &document[start + language.len() + 4..];
        &inside[..inside.find("\n```").unwrap()]
    };
    let folder = tempfile::tempdir().unwrap();
    let database = db::Database::open(&folder.path().join("aigent.db")).unwrap();
    let schemas = folder.path().join("schema");
    fs::create_dir(&schemas).unwrap();
    fs::write(schemas.join("price_list.json"), block("json")).unwrap();
    let records = record::Records::new(database.clone());
    assert!(records.load_schemas(&schemas).unwrap().problems.is_empty());
    let shop = LocalStore::new(database)
        .add_as("Shop", "/code/shop".as_ref())
        .unwrap();
    let owner = record::Owner {
        workspace: shop.id,
        project: None,
    };
    let price = |key: &str, price: f64, active: bool| record::Record {
        kind: "price_list".to_string(),
        owner: owner.clone(),
        key: Some(key.to_string()),
        data: json!({ "name": key, "price": price, "active": active }),
        run: None,
    };
    let prices = vec![price("Jablka", 39.9, true), price("Chleba", 1050.0, false)];
    records.write(prices).unwrap();

    let template = Template::parse("price_list", block("mdx"));
    let (page, _) = template.evaluate(&mut records.queries(owner).unwrap());
    assert_eq!(problems(&page.blocks), []);
    assert_eq!(markdown(&page).trim_end(), block("md"));
}

#[test]
fn a_formula_and_a_diagram_are_text_of_the_template() {
    let world = World::new();
    let text = "Costs $5 and $6.\n\n$$\nx_{1}^{2}\n$$\n\n$$a_{i}$$ inside.\n\n\
                ```mermaid\nflowchart LR\n  a{b} --> c\n```";
    let page = world.page(&world.shop, text);
    assert_eq!(page.blocks, [PageBlock::Text(text.to_string())]);
    let prices = "From $<Value query=\"select 5\"/> to $<Value query=\"select 9\"/>";
    let page = world.page(&world.shop, prices);
    assert_eq!(page.blocks, [PageBlock::Text("From $5 to $9".to_string())]);
}

#[test]
fn a_section_can_be_taken_by_its_id() {
    let world = World::new();
    let template = Template::parse(
        "page",
        r#"<Section title="All" id="all">
<Section title="Cheap" id="cheap">
<List query="select name from price_list where price < 10"/>
</Section>
</Section>

<Section title="Broken" id="broken">
<List query="select 1 from nowhere"/>
</Section>"#,
    );
    let mut queries = world.records.queries(world.shop.clone()).unwrap();
    let (cheap, _) = template.section("cheap").unwrap().evaluate(&mut queries);
    // The query of the broken one was not asked.
    assert_eq!(markdown(&cheap), "# page\n\n## Cheap\n\n- Salt\n");
    assert_eq!(template.section("dear"), None);

    let twice = r#"<Section title="A" id="a">Text</Section>

<Section title="B" id="a">Text</Section>

<Section title="C" id="">Text</Section>"#;
    let found = problems(&world.page(&world.shop, twice).blocks);
    let messages: Vec<_> = found.iter().map(|it| it.message.as_str()).collect();
    let empty = "the attribute id of <Section> is empty";
    assert_eq!(messages, ["there are more sections a", empty]);
}

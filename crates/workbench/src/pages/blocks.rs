//! The document of a page: the blocks the bridge sends as the blocks `markdown` shows.

use bridge::docs::{self, Audience, Block};
use markdown::{
    Action, Alignment, Chart, ChartKind, ChartSeries, Document, PageBlock, PageCell,
    PageItem, PageNode, PageTable,
};
use serde_json::{Map, Value};

/// The keys of the front matter that the head of a page for people shows itself.
const SHOWN_IN_HEAD: [&str; 3] = ["title", "description", "icon"];

/// The document that shows `page` as `audience` gets it: the title, the front matter and the
/// blocks. Agents get the front matter first, as in the file made for them.
pub(crate) fn document(page: &docs::Page, audience: Audience) -> Document {
    let title = PageBlock::Markdown(format!("# {}", escaped(&page.title)));
    let mut blocks = Vec::with_capacity(page.blocks.len() + 3);
    match audience {
        Audience::Agents => {
            blocks.extend(front_matter(&page.frontmatter, &[]));
            blocks.push(title);
        }
        Audience::Humans => {
            blocks.push(title);
            let description = page.frontmatter.get("description");
            if let Some(description) = description.and_then(Value::as_str) {
                blocks.push(PageBlock::Markdown(escaped(description)));
            }
            // Folded: a page tells people what matters in its own words, and the values made for
            // agents can be longer than a screen.
            let rest = front_matter(&page.frontmatter, &SHOWN_IN_HEAD);
            blocks.extend(rest.map(|values| PageBlock::Details {
                summary: "Metadata".to_string(),
                open: false,
                blocks: vec![values],
            }));
        }
    }
    blocks.extend(page.blocks.iter().map(page_block));
    markdown::page(&blocks)
}

/// `text` as Markdown that shows it as it is.
fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            escaped.push('\\');
        }
        // It stays one paragraph.
        escaped.push(if c.is_control() { ' ' } else { c });
    }
    escaped
}

/// The front matter without the keys in `without`, `None` when nothing is left.
fn front_matter(values: &Map<String, Value>, without: &[&str]) -> Option<PageBlock> {
    let mut text = String::new();
    for (key, value) in values {
        if !without.contains(&key.as_str()) {
            yaml_entry(&mut text, 0, &format!("{key}:"), value);
        }
    }
    (!text.is_empty()).then(|| PageBlock::Markdown(format!("---\n{text}---\n")))
}

/// Writes `value` after `key`, which ends with its colon or is the dash of an item.
fn yaml_entry(text: &mut String, level: usize, key: &str, value: &Value) {
    let indent = "  ".repeat(level);
    match value {
        Value::Object(entries) if !entries.is_empty() => {
            text.push_str(&format!("{indent}{key}\n"));
            for (key, value) in entries {
                yaml_entry(text, level + 1, &format!("{key}:"), value);
            }
        }
        Value::Array(items) if !items.is_empty() => {
            text.push_str(&format!("{indent}{key}\n"));
            for item in items {
                yaml_entry(text, level + 1, "-", item);
            }
        }
        Value::String(value) if is_plain(value) => {
            text.push_str(&format!("{indent}{key} {value}\n"))
        }
        // JSON is YAML too, and a string in quotes cannot be taken for anything else.
        value => text.push_str(&format!("{indent}{key} {value}\n")),
    }
}

/// Whether a string needs no quotes.
fn is_plain(value: &str) -> bool {
    value.starts_with(|c: char| c.is_alphanumeric() || c == '/')
        && !value.contains(['#', '\n', '\r'])
}

fn page_block(block: &Block) -> PageBlock {
    match block {
        Block::Markdown { text } => PageBlock::Markdown(text.clone()),
        Block::Table {
            columns,
            header,
            rows,
            footer,
        } => PageBlock::Table(PageTable {
            alignments: columns
                .iter()
                .map(|column| alignment(column.align))
                .collect(),
            header: header.as_deref().map(cells),
            rows: rows.iter().map(|row| cells(row)).collect(),
            footer: footer.as_deref().map(cells),
        }),
        Block::List {
            ordered,
            start,
            items,
        } => PageBlock::List {
            start: ordered.then_some(start.unwrap_or(1)),
            items: items
                .iter()
                .map(|item| PageItem {
                    text: item.text.clone(),
                    blocks: page_blocks(item.blocks.as_deref().unwrap_or_default()),
                })
                .collect(),
        },
        Block::Tree { root } => PageBlock::Tree(node(root)),
        Block::Details {
            summary,
            open,
            blocks,
        } => PageBlock::Details {
            summary: summary.clone(),
            open: *open,
            blocks: page_blocks(blocks),
        },
        Block::Chart {
            kind,
            title,
            unit,
            labels,
            series,
        } => PageBlock::Chart(Chart {
            kind: match kind {
                docs::ChartKind::Bar => ChartKind::Bar,
                docs::ChartKind::Line => ChartKind::Line,
            },
            title: title.clone(),
            unit: unit.clone(),
            labels: labels.clone(),
            series: series
                .iter()
                .map(|series| ChartSeries {
                    name: series.name.clone(),
                    values: series.values.clone(),
                })
                .collect(),
        }),
        Block::Action {
            label,
            method,
            params,
            confirm,
        } => PageBlock::Action(Action {
            label: label.clone(),
            method: method.clone(),
            params: Value::Object(params.clone()).to_string(),
            confirm: confirm.clone(),
        }),
        Block::Unknown(value) => {
            let name = value["type"].as_str().unwrap_or("?").to_string();
            tracing::warn!("a page has a block `{name}` that is not known");
            PageBlock::Unknown(name)
        }
    }
}

fn page_blocks(blocks: &[Block]) -> Vec<PageBlock> {
    blocks.iter().map(page_block).collect()
}

fn alignment(align: Option<docs::Align>) -> Alignment {
    match align {
        None => Alignment::None,
        Some(docs::Align::Left) => Alignment::Left,
        Some(docs::Align::Center) => Alignment::Center,
        Some(docs::Align::Right) => Alignment::Right,
    }
}

fn cells(cells: &[docs::Cell]) -> Vec<PageCell> {
    cells
        .iter()
        .map(|cell| PageCell {
            text: cell.text.clone(),
            col_span: cell.col_span.unwrap_or(1) as usize,
            alignment: alignment(cell.align),
        })
        .collect()
}

fn node(from: &docs::Node) -> PageNode {
    PageNode {
        name: from.name.clone(),
        note: from.note.clone(),
        children: from
            .children
            .as_ref()
            .map(|children| children.iter().map(node).collect()),
    }
}

#[cfg(test)]
mod tests {
    use bridge::docs::{Audience, Page};
    use markdown::{BlockKind, MetadataValue};
    use serde_json::{Value, json};

    use super::document;

    fn page(frontmatter: Value, blocks: Value) -> Page {
        serde_json::from_value(json!({
            "route": "/a", "title": "One *two*", "source": "/w/assets/docs/a.mdx",
            "frontmatter": frontmatter, "blocks": blocks, "problems": [],
        }))
        .unwrap()
    }

    #[test]
    fn each_block_becomes_the_one_that_shows_it() {
        let page = page(
            json!({}),
            json!([
                {"type": "markdown", "text": "## H\n\ntext"},
                {"type": "table", "columns": [{"align": "right"}], "rows": [[{"text": "a", "colSpan": 2}]]},
                {"type": "list", "ordered": false, "start": 3, "items": [{"text": "a"}]},
                {"type": "list", "ordered": true, "items": [{"text": "a", "blocks": [{"type": "markdown", "text": "b"}]}]},
                {"type": "tree", "root": {"name": "a", "children": [{"name": "b", "note": "c"}]}},
                {"type": "details", "summary": "s", "open": true, "blocks": []},
                {"type": "chart", "kind": "line", "labels": ["a"], "series": [{"name": "s", "values": [1]}]},
                {"type": "action", "label": "Go", "method": "docs/build", "params": {"a": 1}},
                {"type": "map", "center": 1},
            ]),
        );
        let document = document(&page, Audience::Humans);
        let kinds: Vec<_> =
            document.blocks.iter().map(|block| &block.kind).collect();
        assert!(
            matches!(
                kinds[..],
                [
                    BlockKind::Heading(_),
                    BlockKind::Heading(_),
                    BlockKind::Paragraph(_),
                    BlockKind::Table(_),
                    BlockKind::List(_),
                    BlockKind::List(_),
                    BlockKind::Tree(_),
                    BlockKind::Details(_),
                    BlockKind::Chart(_),
                    BlockKind::Action(_),
                    BlockKind::Unknown(_),
                ]
            ),
            "{kinds:?}"
        );
        let (BlockKind::List(bullets), BlockKind::List(numbers)) =
            (kinds[4], kinds[5])
        else {
            unreachable!()
        };
        assert_eq!((bullets.start, numbers.start), (None, Some(1)));
        let BlockKind::Action(action) = kinds[9] else {
            unreachable!()
        };
        assert_eq!(action.params, r#"{"a":1}"#);
        assert_eq!(kinds[10], &BlockKind::Unknown("map".to_string()));
    }

    /// Checks the pages of a real project, made by its real bridge. It only asks for pages, and
    /// starts no agent.
    ///
    /// `PAGES_PROJECT=~/builders cargo test -p workbench -- --ignored --nocapture real_bridge`,
    /// where `bun packages/bridge/src/main.ts` is the bridge. With `PAGES_EDIT=/route` it
    /// measures the time from saving the source of the page to its new document instead. That writes
    /// the source and the file made of it, so give it a copy of the project.
    #[test]
    #[ignore = "needs a project with pages and its bridge"]
    fn every_page_of_a_real_bridge_is_shown() {
        use std::{
            collections::BTreeMap,
            path::PathBuf,
            sync::mpsc::{Receiver, channel},
            time::Instant,
        };

        use bridge::{
            Client, Command, Event, Launch, Method, Notification, Program, Request,
            RpcError,
            docs::{Pages, Render},
        };
        use serde::Deserialize;

        struct Bridge {
            client: Client,
            events: Receiver<Event>,
            launch: Launch,
            last_id: u64,
        }
        impl Bridge {
            fn ask<M: Method>(&mut self, params: M) -> Result<M::Result, RpcError> {
                self.last_id += 1;
                let request = Request::new(self.last_id, &params).unwrap();
                self.client.send(self.launch.clone(), request);
                loop {
                    if let Event::Response { id, result } =
                        self.events.recv().unwrap()
                        && id == self.last_id
                    {
                        return result.map(|v| M::Result::deserialize(&v).unwrap());
                    }
                }
            }

            fn render(
                &mut self,
                route: &str,
                audience: Audience,
            ) -> Result<Page, RpcError> {
                let route = route.to_string();
                Ok(self.ask(Render { route, audience })?.page)
            }
        }
        fn unknown(blocks: &[markdown::Block], found: &mut BTreeMap<String, u32>) {
            for block in blocks {
                if let BlockKind::Unknown(name) = &block.kind {
                    *found.entry(name.clone()).or_default() += 1;
                }
                unknown(block.children(), found);
            }
        }

        let project = PathBuf::from(std::env::var("PAGES_PROJECT").unwrap());
        let main = project.join("packages/bridge/src/main.ts");
        let (events_tx, events) = channel();
        let mut bridge = Bridge {
            client: Client::new(
                Program {
                    name: "Aigent test".to_string(),
                    version: "0".to_string(),
                },
                move |event| drop(events_tx.send(event)),
            )
            .unwrap(),
            events,
            launch: Launch {
                command: Command::new("bun").args([main.display().to_string()]),
                workspace: project,
            },
            last_id: 0,
        };

        let pages = bridge.ask(Pages {}).unwrap().pages;
        if let Ok(route) = std::env::var("PAGES_EDIT") {
            let source = pages.iter().find(|page| page.route == route).unwrap();
            let text = std::fs::read_to_string(&source.source).unwrap();
            for n in 1..=5 {
                let edited = format!("{text}\n\nEdited {n}.\n");
                let started = Instant::now();
                std::fs::write(&source.source, edited).unwrap();
                loop {
                    if let Event::Notification(told) = bridge.events.recv().unwrap()
                        && let Notification::DocsChanged(changed) = *told
                        && changed.routes.contains(&route)
                    {
                        break;
                    }
                }
                let told = started.elapsed();
                let page = bridge.render(&route, Audience::Humans).unwrap();
                let document = document(&page, Audience::Humans);
                println!(
                    "saved {n}: told after {told:?}, shown after {:?}",
                    started.elapsed()
                );
                assert!(format!("{document:?}").contains(&format!("Edited {n}.")));
            }
            return;
        }
        let (mut not_known, mut problems) = (BTreeMap::new(), Vec::new());
        let mut rendering = Vec::new();
        let mut slowest = (std::time::Duration::ZERO, String::new());
        for audience in [Audience::Humans, Audience::Agents] {
            for info in &pages {
                let asked = Instant::now();
                let page = match bridge.render(&info.route, audience) {
                    Ok(page) => page,
                    // The data of a template change meanwhile.
                    Err(err) if err.code == -32001 && info.template.is_some() => {
                        println!("{} is gone: {}", info.route, err.message);
                        continue;
                    }
                    Err(err) => panic!("{}: {err}", info.route),
                };
                rendering.push(asked.elapsed());
                let started = Instant::now();
                let document = document(&page, audience);
                slowest = slowest.max((started.elapsed(), page.route.clone()));
                assert!(document.blocks.len() > 1, "{} is empty", page.route);
                unknown(&document.blocks, &mut not_known);
                problems.extend(page.problems);
            }
        }
        println!("{} pages, each for both audiences", pages.len());
        println!("unknown blocks: {not_known:?}");
        println!("problems: {problems:?}");
        rendering.sort();
        println!(
            "the bridge took {:?} for half of them, {:?} at most",
            rendering[rendering.len() / 2],
            rendering[rendering.len() - 1]
        );
        println!("the slowest document: {slowest:?}");
        // A problem is one of the project, and is shown as such.
        assert!(not_known.is_empty());
    }

    #[test]
    fn the_title_and_description_are_shown_as_they_are_and_the_front_matter_is_folded()
     {
        let front_matter = json!({
            "title": "One *two*", "description": "Told **so**", "cost": 1.5,
            "state": "Review", "links": {"asana": "https://a.b/#c"},
        });
        let page = page(front_matter, json!([]));
        let kinds = |audience| -> Vec<BlockKind> {
            let blocks = document(&page, audience).blocks;
            blocks.into_iter().map(|block| block.kind).collect()
        };

        let humans = kinds(Audience::Humans);
        let [
            BlockKind::Heading(title),
            BlockKind::Paragraph(description),
            BlockKind::Details(details),
        ] = &humans[..]
        else {
            panic!("{humans:?}")
        };
        assert!(!details.open);
        let BlockKind::Metadata(metadata) = &details.parts().1[0].kind else {
            panic!("{details:?}")
        };
        assert_eq!(title.anchor, "one-two");
        assert_eq!(title.content, [markdown::Inline::Text("One *two*".into())]);
        assert_eq!(description, &[markdown::Inline::Text("Told **so**".into())]);
        let value = |key: &str| {
            let entry = metadata.entries.iter().find(|entry| entry.key == key);
            entry.map(|entry| entry.value.clone())
        };
        assert_eq!(metadata.entries.len(), 3, "{metadata:?}");
        assert_eq!(value("cost"), Some(MetadataValue::Text("1.5".into())));
        assert_eq!(value("state"), Some(MetadataValue::Text("Review".into())));
        assert_eq!(
            value("links"),
            Some(MetadataValue::Nested("asana: \"https://a.b/#c\"".into()))
        );

        let agents = kinds(Audience::Agents);
        let [BlockKind::Metadata(metadata), BlockKind::Heading(_)] = &agents[..]
        else {
            panic!("{agents:?}")
        };
        assert_eq!(metadata.entries.len(), 5);
    }
}

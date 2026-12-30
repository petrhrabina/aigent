//! Draws a page with each component and with mistakes to `target/preview/template.png`, by a template over
//! a database, without opening a window.
//!
//! `cargo run --profile fastdev -p page_view --example page_preview`

use std::{path::Path, sync::Arc, time::Duration};

use db::Database;
use gpui_kit::{
    AppContext, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
    ParentElement, Point, Render, Styled, Window, WindowBounds, WindowOptions, div,
    init, open_window, platform, px, size,
};
use page_view::PageView;
use pages::Template;
use record::{Owner, Record, Records};
use serde_json::json;
use workspace::LocalStore;

const TEMPLATE: &str = r#"---
title: Ceník
---

Co *prodáváme*, položek je **<Value query="select count(*) from price_list" />**
a nejdražší je <Value query="select name from price_list order by price desc" />.

- první
- druhá s `kódem`

<Section title="Tabulka">
  <Table query="select name as [Zboží], price as [Cena], iif(active, 'ano', 'ne') as [V nabídce],
                       note as [Poznámka]
                from price_list order by name" />
  Celkem: <Value query="select sum(price) from price_list" /> Kč
</Section>

<Section title="Seznamy">
  <List query="select name, printf('%,.2f Kč', price), note from price_list limit 3" />
  <List ordered query="select name from price_list limit 2" />
  <Table query="select 1 where 0" />
</Section>

<Section title="Skrytá">
  <Table query="select 1 where 0" />
</Section>

<Details title="Otevřené" open>
Text uvnitř.

<Details title="Zavřené">Není vidět.</Details>
</Details>

<Table query="select prise
              from price_list" />

<Chart query="select 1" />
"#;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let home = tempfile::tempdir()?;
    let page = page(home.path())?;

    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(ui::Assets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        init(cx);
        ui::init(cx);
        cx.set_reduce_motion(true);
    });
    let view = cx.update(|cx| cx.new(|_| PageView::default()));
    let opening = cx.update(|cx| {
        let bounds = Bounds::new(Point::default(), size(px(900.), px(1500.)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..WindowOptions::default()
        };
        let view = view.clone();
        open_window(options, cx, |_, cx| cx.new(|_| Padded(view)))
    });
    cx.run_until_parked();
    drop(opening);
    let window = cx.update(|cx| cx.windows()[0]);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.show(&page, window, cx));
    })?;
    for _ in 0..5 {
        cx.run_until_parked();
        cx.advance_clock(Duration::from_millis(100));
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
    }

    let folder =
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/preview"));
    fs::create_dir_all(folder)?;
    let file = folder.canonicalize()?.join("template.png");
    cx.capture_screenshot(window)?.save(&file)?;
    println!("{}", file.display());
    Ok(())
}

/// The page with a margin, as the window will have it.
struct Padded(Entity<PageView>);

impl Render for Padded {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p_6().child(self.0.clone())
    }
}

fn page(
    home: &Path,
) -> std::result::Result<domain::PageContent, Box<dyn std::error::Error>> {
    let database = Database::open(&home.join("aigent.db"))?;
    let store = Records::new(database.clone());
    let schemas = home.join("schema");
    fs::create_dir(&schemas)?;
    let schema = json!({
        "type": "object",
        "properties": { "name": {}, "price": {}, "active": {}, "note": {} },
    });
    fs::write(schemas.join("price_list.json"), schema.to_string())?;
    store.load_schemas(&schemas)?;
    let workspace = LocalStore::new(database)
        .add_as("shop", "/code/shop".as_ref())?
        .id;
    let owner = Owner {
        workspace,
        project: None,
    };
    let records = (0..40)
        .map(|number| Record {
            kind: "price_list".to_string(),
            owner: owner.clone(),
            key: None,
            data: json!({
                "name": format!("Zboží *{number}* <b>"),
                "price": f64::from(number) * 37.25,
                "active": number % 3 > 0,
                "note": match number % 4 {
                    0 => Some("Delší poznámka k položce, ".repeat(6)),
                    1 => Some("krátká".to_string()),
                    _ => None,
                },
            }),
            run: None,
        })
        .collect();
    store.write(records)?;
    let template = Template::parse("page", TEMPLATE);
    Ok(template.evaluate(&mut store.queries(owner)?).0)
}

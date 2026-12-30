//! The view of a page made of data, in a window without a screen.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::cell::Cell as Count;
use std::rc::Rc;
use std::time::Duration;

use domain::{Cell, PageBlock, PageContent, PageProblem, Rows};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, Modifiers, ScrollDelta,
    TestAppContext, VisualTestContext, WindowOptions, point, px,
};
use page_view::{LinkClicked, PageView};

struct Test {
    window: AnyWindowHandle,
    view: Entity<PageView>,
    /// How many times the view said that it is another.
    changes: Rc<Count<usize>>,
}

fn open(page: &PageContent, cx: &mut TestAppContext) -> Test {
    cx.update(gpui_kit::init);
    let view = cx.new(|_| PageView::default());
    let changes = Rc::new(Count::new(0));
    let opening = cx.update(|cx| {
        let counted = changes.clone();
        cx.observe(&view, move |_, _| counted.set(counted.get() + 1))
            .detach();
        let view = view.clone();
        gpui_kit::open_window(WindowOptions::default(), cx, |_, _| view)
    });
    cx.run_until_parked();
    drop(opening);
    let window = cx.windows()[0];
    let test = Test {
        window,
        view,
        changes,
    };
    test.show(page, cx);
    test
}

impl Test {
    fn show(&self, page: &PageContent, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            self.view.update(cx, |view, cx| view.show(page, window, cx));
        })
        .unwrap();
        self.draw(cx);
    }

    fn draw(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.executor().advance_clock(Duration::from_millis(100));
        }
    }

    fn click(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.click(id, cx))
            .unwrap();
        self.draw(cx);
    }

    /// Which rows of tables are drawn, of the first `count`.
    fn rows(&self, count: usize, cx: &mut TestAppContext) -> Vec<usize> {
        cx.update_window(self.window, |_, window, _| {
            (0..count)
                .filter(|row| !window.find_all(("row", *row)).is_empty())
                .collect()
        })
        .unwrap()
    }

    fn count(&self, id: impl Into<ElementId>, cx: &mut TestAppContext) -> usize {
        cx.update_window(self.window, |_, window, _| window.find_all(id).len())
            .unwrap()
    }
}

fn numbers(count: i64) -> PageBlock {
    let row = |it| vec![Cell::Integer(it), Cell::Text(format!("row {it}\nof it"))];
    PageBlock::Table(Rows {
        columns: vec!["n".to_string(), "name".to_string()],
        rows: (0..count).map(row).collect(),
        has_more: false,
    })
}

fn text(text: &str) -> PageBlock {
    PageBlock::Text(text.to_string())
}

fn section(title: &str, blocks: Vec<PageBlock>) -> PageBlock {
    PageBlock::Section {
        title: title.to_string(),
        blocks,
    }
}

fn page(blocks: Vec<PageBlock>) -> PageContent {
    PageContent {
        title: "Page".to_string(),
        blocks,
    }
}

#[gpui_kit::test]
fn each_block_is_drawn(cx: &mut TestAppContext) {
    let list = |is_ordered| PageBlock::List {
        rows: Rows {
            columns: vec!["a".to_string(), "b".to_string()],
            rows: vec![
                vec![Cell::Null, Cell::Null],
                vec![Cell::Real(1.5), Cell::Null],
            ],
            has_more: true,
        },
        is_ordered,
    };
    let problem = PageBlock::Problem(PageProblem {
        line: 3,
        message: "no such column: a".to_string(),
        query: Some("select a".to_string()),
    });
    let details = PageBlock::Details {
        title: "More".to_string(),
        is_open: true,
        blocks: vec![numbers(2)],
    };
    let test = open(&page(vec![]), cx);
    assert_eq!(test.count("page", cx), 1);
    let blocks = vec![
        text("# Text"),
        section("A", vec![list(true), list(false), numbers(0), problem]),
        details,
    ];
    test.show(&page(blocks), cx);
    assert_eq!(test.rows(9, cx), [0, 1]);
    // The parts of a section have numbers of their own.
    assert_eq!(test.count(("page-problem", 4_usize), cx), 1);
    assert_eq!(test.count(("page-details", 3_usize), cx), 1);
}

#[gpui_kit::test]
fn a_long_table_draws_only_what_is_seen(cx: &mut TestAppContext) {
    let test = open(&page(vec![numbers(5000)]), cx);
    let seen = test.rows(5000, cx);
    assert!((10..60).contains(&seen.len()), "{seen:?}");
    assert_eq!(seen[0], 0);
}

#[gpui_kit::test]
fn what_has_not_changed_stays_as_it_is(cx: &mut TestAppContext) {
    let details = |blocks| PageBlock::Details {
        title: "More".to_string(),
        is_open: false,
        blocks,
    };
    let first = page(vec![
        section("Hidden later", vec![text("a")]),
        text("Before"),
        numbers(1000),
        section("B", vec![details(vec![text("inside"), numbers(1)])]),
    ]);
    let test = open(&first, cx);
    test.click(("page-details", 1_usize), cx);
    let scroll = ScrollDelta::Pixels(point(px(0.), px(-6000.)));
    cx.update_window(test.window, |_, window, cx| {
        window.scroll(("page-part", 3_usize), scroll, cx);
    })
    .unwrap();
    test.draw(cx);
    let seen = test.rows(1000, cx);
    assert!(seen.iter().any(|row| *row > 100), "{seen:?}");
    // That of the opened details.
    assert_eq!(seen[0], 0);

    // The same page is not drawn again.
    let changes = test.changes.get();
    test.show(&first, cx);
    assert_eq!(test.changes.get(), changes);

    // A section went away, a text and the details have changed, and a row came.
    let second = page(vec![
        text("Before, and now"),
        numbers(1001),
        section("B", vec![details(vec![text("other"), numbers(1)])]),
    ]);
    test.show(&second, cx);
    assert_eq!(test.changes.get(), changes + 1);
    assert_eq!(test.rows(1000, cx), seen);
    assert_eq!(test.count(("page-details", 1_usize), cx), 1);

    // Another table is another place.
    let third = page(vec![PageBlock::Table(Rows {
        columns: vec!["x".to_string()],
        rows: vec![vec![Cell::Integer(1)]; 3],
        has_more: true,
    })]);
    test.show(&third, cx);
    assert_eq!(test.rows(1001, cx), [0, 1, 2]);
}

#[gpui_kit::test]
fn a_click_on_a_link_says_where_it_leads(cx: &mut TestAppContext) {
    let test = open(&page(vec![text("[prices](guides/prices.mdx)")]), cx);
    let link = Rc::new(Count::new(None));
    cx.update(|cx| {
        let link = link.clone();
        cx.subscribe(&test.view, move |_, clicked: &LinkClicked, _| {
            link.set(Some(clicked.0.clone()));
        })
        .detach();
    });
    let place = cx
        .update_window(test.window, |_, window, _| {
            window.find(("page-part", 1_usize)).bounds()
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(test.window, cx);
    let place = place.origin + point(px(10.), px(10.));
    cx.simulate_click(place, Modifiers::default());
    assert_eq!(link.take().as_deref(), Some("guides/prices.mdx"));
    assert_eq!(cx.opened_url(), None);
}

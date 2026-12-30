//! The parts of a page: what is drawn for each of its blocks.

use domain::{Cell, PageBlock, PageProblem, Rows};
use gpui_kit::component::{
    IconName, Sizable, StyledExt,
    alert::Alert,
    button::{Button, ButtonVariants},
    h_flex,
    text::TextViewState,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Div, Empty, Entity, InteractiveElement,
    IntoElement, ParentElement, Styled, TestSupportExt, Window, div,
};
use ui::{code, markdown, message};

use crate::{
    LinkClicked, PageView,
    rows::{one_line, rest},
    table::TableView,
};

#[derive(Default)]
pub(crate) struct Parts {
    parts: Vec<Part>,
    /// The number for the id of the next part.
    next: usize,
}

struct Part {
    /// It stays with the part when others come or go before it.
    id: usize,
    kind: Kind,
}

enum Kind {
    Text {
        text: String,
        state: Entity<TextViewState>,
    },
    Section {
        title: String,
        parts: Parts,
    },
    Details {
        title: String,
        /// By the template at first, then by the user.
        is_open: bool,
        parts: Parts,
    },
    Table(TableView),
    /// Without a state of its own.
    Plain(PageBlock),
}

impl Parts {
    pub(crate) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Makes the parts those of `blocks`. Says whether anything has changed.
    pub(crate) fn update(
        &mut self,
        blocks: &[PageBlock],
        window: &mut Window,
        cx: &mut Context<PageView>,
    ) -> bool {
        let is_same = self.parts.len() == blocks.len()
            && self
                .parts
                .iter()
                .zip(blocks)
                .all(|(part, block)| part.kind.is(block, cx));
        if is_same {
            return false;
        }

        // A block that has not changed keeps its part, then one of the same kind takes what is left.
        let mut old: Vec<_> = std::mem::take(&mut self.parts)
            .into_iter()
            .map(Some)
            .collect();
        let take = |old: &mut Vec<Option<Part>>, fits: &dyn Fn(&Kind) -> bool| {
            let found = old
                .iter_mut()
                .find(|it| it.as_ref().is_some_and(|it| fits(&it.kind)));
            found.and_then(Option::take)
        };
        let same: Vec<_> = blocks
            .iter()
            .map(|block| take(&mut old, &|kind| kind.is(block, cx)))
            .collect();
        for (block, same) in blocks.iter().zip(same) {
            let part = match same {
                Some(part) => part,
                None => {
                    if let Some(mut part) =
                        take(&mut old, &|kind| kind.can_become(block))
                    {
                        part.kind.become_block(block, window, cx);
                        part
                    } else {
                        self.next += 1;
                        Part {
                            id: self.next,
                            kind: Kind::new(block, window, cx),
                        }
                    }
                }
            };
            self.parts.push(part);
        }
        true
    }

    pub(crate) fn draw(&self, cx: &Context<PageView>) -> Vec<AnyElement> {
        self.draw_in(&[], cx)
    }

    /// `path` are the ids of the parts around, from the outer one.
    fn draw_in(&self, path: &[usize], cx: &Context<PageView>) -> Vec<AnyElement> {
        self.parts
            .iter()
            .map(|part| {
                let mut path = path.to_vec();
                path.push(part.id);
                // The kit gives all tables one id.
                div()
                    .id(("page-part", part.id))
                    .test_support()
                    .w_full()
                    .child(part.kind.draw(&path, cx))
                    .into_any_element()
            })
            .collect()
    }

    fn find(&mut self, path: &[usize]) -> Option<&mut Kind> {
        let (first, rest) = path.split_first()?;
        let part = self.parts.iter_mut().find(|it| it.id == *first)?;
        match &mut part.kind {
            kind if rest.is_empty() => Some(kind),
            Kind::Section { parts, .. } | Kind::Details { parts, .. } => {
                parts.find(rest)
            }
            _ => None,
        }
    }
}

impl Kind {
    fn new(
        block: &PageBlock,
        window: &mut Window,
        cx: &mut Context<PageView>,
    ) -> Self {
        let mut inside = |blocks: &[PageBlock], cx: &mut Context<PageView>| {
            let mut parts = Parts::default();
            parts.update(blocks, window, cx);
            parts
        };
        match block {
            PageBlock::Text(text) => Self::Text {
                text: text.clone(),
                state: cx.new(|cx| TextViewState::markdown(text, cx)),
            },
            PageBlock::Section { title, blocks } => Self::Section {
                title: title.clone(),
                parts: inside(blocks, cx),
            },
            PageBlock::Details {
                title,
                is_open,
                blocks,
            } => Self::Details {
                title: title.clone(),
                is_open: *is_open,
                parts: inside(blocks, cx),
            },
            PageBlock::Table(rows) => Self::Table(TableView::new(rows, window, cx)),
            PageBlock::List { .. } | PageBlock::Problem(_) => {
                Self::Plain(block.clone())
            }
        }
    }

    /// Whether it draws this very block. Details that the user has opened are the same ones.
    fn is(&self, block: &PageBlock, cx: &App) -> bool {
        let same = |parts: &Parts, blocks: &[PageBlock]| {
            parts.parts.len() == blocks.len()
                && parts
                    .parts
                    .iter()
                    .zip(blocks)
                    .all(|(part, block)| part.kind.is(block, cx))
        };
        match (self, block) {
            (Self::Text { text, .. }, PageBlock::Text(new)) => text == new,
            (
                Self::Section { title, parts },
                PageBlock::Section { title: new, blocks },
            )
            | (
                Self::Details { title, parts, .. },
                PageBlock::Details {
                    title: new, blocks, ..
                },
            ) => title == new && same(parts, blocks),
            (Self::Table(table), PageBlock::Table(rows)) => table.rows(cx) == rows,
            (Self::Plain(old), new) => old == new,
            _ => false,
        }
    }

    fn can_become(&self, block: &PageBlock) -> bool {
        match (self, block) {
            (Self::Text { .. }, PageBlock::Text(_))
            | (Self::Table(_), PageBlock::Table(_)) => true,
            (Self::Section { title, .. }, PageBlock::Section { title: new, .. })
            | (Self::Details { title, .. }, PageBlock::Details { title: new, .. }) => {
                title == new
            }
            _ => false,
        }
    }

    /// Only for a block that it [`can_become`](Self::can_become).
    fn become_block(
        &mut self,
        block: &PageBlock,
        window: &mut Window,
        cx: &mut Context<PageView>,
    ) {
        match (self, block) {
            (Self::Text { text, state }, PageBlock::Text(new)) => {
                text.clone_from(new);
                state.update(cx, |state, cx| state.set_text(new, cx));
            }
            (Self::Table(table), PageBlock::Table(rows)) => table.set_rows(rows, cx),
            (Self::Section { parts, .. }, PageBlock::Section { blocks, .. })
            | (Self::Details { parts, .. }, PageBlock::Details { blocks, .. }) => {
                parts.update(blocks, window, cx);
            }
            (kind, block) => *kind = Self::new(block, window, cx),
        }
    }

    fn draw(&self, path: &[usize], cx: &Context<PageView>) -> AnyElement {
        let id = path.last().copied().unwrap_or_default();
        match self {
            // Data are escaped, and a template has no HTML either.
            Self::Text { state, .. } => {
                let view = cx.weak_entity();
                markdown(state)
                    .on_link_click(move |link, event, _, cx| {
                        if event.is_right_click() {
                            return;
                        }
                        let link = LinkClicked(link.to_string());
                        if let Err(error) = view.update(cx, |_, cx| cx.emit(link)) {
                            tracing::debug!(%error, "the page of a link is gone");
                        }
                    })
                    .into_any_element()
            }
            Self::Section { title, parts } => v_flex()
                .w_full()
                .gap_3()
                .child(div().text_lg().font_semibold().child(title.clone()))
                .children(parts.draw_in(path, cx))
                .into_any_element(),
            Self::Details {
                title,
                is_open,
                parts,
            } => details(id, title, *is_open, path.to_owned(), cx)
                .when(*is_open, |this| {
                    let inside = parts.draw_in(path, cx);
                    this.child(v_flex().w_full().gap_3().pl_6().children(inside))
                })
                .into_any_element(),
            Self::Table(table) => table.draw(cx),
            Self::Plain(PageBlock::List { rows, is_ordered }) => {
                list(rows, *is_ordered, cx)
            }
            Self::Plain(PageBlock::Problem(it)) => problem(id, it),
            // They have a state, so they are never plain.
            Self::Plain(_) => Empty.into_any_element(),
        }
    }
}

fn details(
    id: usize,
    title: &str,
    is_open: bool,
    path: Vec<usize>,
    cx: &Context<PageView>,
) -> Div {
    let (icon, tip) = if is_open {
        (IconName::ChevronDown, "Hide what is inside")
    } else {
        (IconName::ChevronRight, "Show what is inside")
    };
    v_flex().w_full().items_start().gap_2().child(
        Button::new(("page-details", id))
            .ghost()
            .small()
            .icon(icon)
            .label(title.to_string())
            .tooltip(tip)
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(Kind::Details { is_open, .. }) = view.parts.find(&path) {
                    *is_open = !*is_open;
                    cx.notify();
                }
            })),
    )
}

fn list(rows: &Rows, is_ordered: bool, cx: &App) -> AnyElement {
    if rows.rows.is_empty() {
        return message("No items", cx);
    }
    let items = rows.rows.iter().enumerate().map(|(index, row)| {
        let mark = if is_ordered {
            format!("{}.", index + 1)
        } else {
            "•".to_string()
        };
        let mut cells = row.iter().filter(|it| **it != Cell::Null).map(one_line);
        let first = cells.next().unwrap_or_default();
        let others = cells.map(|it| it.to_string()).collect::<Vec<_>>();
        h_flex()
            .w_full()
            .items_start()
            .gap_2()
            .child(div().flex_shrink_0().min_w_4().child(message(mark, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(first)
                    .when(!others.is_empty(), |this| {
                        this.child(message(others.join(" · "), cx))
                    }),
            )
    });
    v_flex()
        .w_full()
        .gap_1()
        .children(items)
        .children(rest(rows, cx))
        .into_any_element()
}

fn problem(id: usize, problem: &PageProblem) -> AnyElement {
    let title = format!("Line {} of the template", problem.line);
    v_flex()
        .id(("page-problem", id))
        .test_support()
        .w_full()
        .gap_2()
        .child(
            Alert::error(("page-alert", id), problem.message.clone()).title(title),
        )
        .children(
            problem
                .query
                .as_ref()
                .map(|query| code(format!("page-query-{id}"), "sql", query)),
        )
        .into_any_element()
}

//! The parts of a page: what is drawn for each of its blocks.

use std::rc::Rc;
use std::sync::Arc;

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
    AnyElement, App, AppContext, Div, Empty, Entity, InteractiveElement,
    IntoElement, ParentElement, Styled, TestSupportExt, Window, div,
};
use page::{Block, Problem};
use record::{Cell, Rows};
use ui::{code, markdown, message};

use crate::{
    rows::{one_line, rest},
    table::TableView,
};

/// The kit draws texts on more threads.
type OnLink = Arc<dyn Fn(&str, &mut App) + Send + Sync>;
type OnDetails = Rc<dyn Fn(&[usize], &mut App)>;

/// Who hears of the clicks in the parts.
pub(crate) struct Clicks {
    /// On a link in a text, with what it leads to.
    pub link: OnLink,
    /// On the title of details, with their path for [`Parts::toggle`].
    pub details: OnDetails,
}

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
    Plain(Block),
}

impl Parts {
    pub(crate) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Makes the parts those of `blocks`. Says whether anything has changed.
    pub(crate) fn update(
        &mut self,
        blocks: &[Block],
        window: &mut Window,
        cx: &mut App,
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

    /// Opens the details at the path, or closes them. Says whether they are still there.
    pub(crate) fn toggle(&mut self, path: &[usize]) -> bool {
        let Some(Kind::Details { is_open, .. }) = self.find(path) else {
            return false;
        };
        *is_open = !*is_open;
        true
    }

    pub(crate) fn draw(&self, clicks: &Clicks, cx: &App) -> Vec<AnyElement> {
        self.draw_in(&[], clicks, cx)
    }

    /// `path` are the ids of the parts around, from the outer one.
    fn draw_in(&self, path: &[usize], clicks: &Clicks, cx: &App) -> Vec<AnyElement> {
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
                    .child(part.kind.draw(&path, clicks, cx))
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
    fn new(block: &Block, window: &mut Window, cx: &mut App) -> Self {
        let mut inside = |blocks: &[Block], cx: &mut App| {
            let mut parts = Parts::default();
            parts.update(blocks, window, cx);
            parts
        };
        match block {
            Block::Text(text) => Self::Text {
                text: text.clone(),
                state: cx.new(|cx| TextViewState::markdown(text, cx)),
            },
            Block::Section { title, blocks } => Self::Section {
                title: title.clone(),
                parts: inside(blocks, cx),
            },
            Block::Details {
                title,
                is_open,
                blocks,
            } => Self::Details {
                title: title.clone(),
                is_open: *is_open,
                parts: inside(blocks, cx),
            },
            Block::Table(rows) => Self::Table(TableView::new(rows, window, cx)),
            Block::List { .. } | Block::Problem(_) => Self::Plain(block.clone()),
        }
    }

    /// Whether it draws this very block. Details that the user has opened are the same ones.
    fn is(&self, block: &Block, cx: &App) -> bool {
        let same = |parts: &Parts, blocks: &[Block]| {
            parts.parts.len() == blocks.len()
                && parts
                    .parts
                    .iter()
                    .zip(blocks)
                    .all(|(part, block)| part.kind.is(block, cx))
        };
        match (self, block) {
            (Self::Text { text, .. }, Block::Text(new)) => text == new,
            (
                Self::Section { title, parts },
                Block::Section { title: new, blocks },
            )
            | (
                Self::Details { title, parts, .. },
                Block::Details {
                    title: new, blocks, ..
                },
            ) => title == new && same(parts, blocks),
            (Self::Table(table), Block::Table(rows)) => table.rows(cx) == rows,
            (Self::Plain(old), new) => old == new,
            _ => false,
        }
    }

    fn can_become(&self, block: &Block) -> bool {
        match (self, block) {
            (Self::Text { .. }, Block::Text(_))
            | (Self::Table(_), Block::Table(_)) => true,
            (Self::Section { title, .. }, Block::Section { title: new, .. })
            | (Self::Details { title, .. }, Block::Details { title: new, .. }) => {
                title == new
            }
            _ => false,
        }
    }

    /// Only for a block that it [`can_become`](Self::can_become).
    fn become_block(&mut self, block: &Block, window: &mut Window, cx: &mut App) {
        match (self, block) {
            (Self::Text { text, state }, Block::Text(new)) => {
                text.clone_from(new);
                state.update(cx, |state, cx| state.set_text(new, cx));
            }
            (Self::Table(table), Block::Table(rows)) => table.set_rows(rows, cx),
            (Self::Section { parts, .. }, Block::Section { blocks, .. })
            | (Self::Details { parts, .. }, Block::Details { blocks, .. }) => {
                parts.update(blocks, window, cx);
            }
            (kind, block) => *kind = Self::new(block, window, cx),
        }
    }

    fn draw(&self, path: &[usize], clicks: &Clicks, cx: &App) -> AnyElement {
        let id = path.last().copied().unwrap_or_default();
        match self {
            // Data are escaped, and a template has no HTML either.
            Self::Text { state, .. } => {
                let clicked = clicks.link.clone();
                markdown(state)
                    .on_link_click(move |link, event, _, cx| {
                        if !event.is_right_click() {
                            clicked(link, cx);
                        }
                    })
                    .into_any_element()
            }
            Self::Section { title, parts } => v_flex()
                .w_full()
                .gap_3()
                .child(div().text_lg().font_semibold().child(title.clone()))
                .children(parts.draw_in(path, clicks, cx))
                .into_any_element(),
            Self::Details {
                title,
                is_open,
                parts,
            } => details(id, title, *is_open, path.to_owned(), clicks)
                .when(*is_open, |this| {
                    let inside = parts.draw_in(path, clicks, cx);
                    this.child(v_flex().w_full().gap_3().pl_6().children(inside))
                })
                .into_any_element(),
            Self::Table(table) => table.draw(cx),
            Self::Plain(Block::List { rows, is_ordered }) => {
                list(rows, *is_ordered, cx)
            }
            Self::Plain(Block::Problem(it)) => problem(id, it),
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
    clicks: &Clicks,
) -> Div {
    let (icon, tip) = if is_open {
        (IconName::ChevronDown, "Hide what is inside")
    } else {
        (IconName::ChevronRight, "Show what is inside")
    };
    let clicked = clicks.details.clone();
    v_flex().w_full().items_start().gap_2().child(
        Button::new(("page-details", id))
            .ghost()
            .small()
            .icon(icon)
            .label(title.to_string())
            .tooltip(tip)
            .on_click(move |_, _, cx| clicked(&path, cx)),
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

fn problem(id: usize, problem: &Problem) -> AnyElement {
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

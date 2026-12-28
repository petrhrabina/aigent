//! The Pages panel: the pages of the project as a tree of their routes.

use std::{cell::Cell, collections::HashSet, rc::Rc};

use common::CommonData;
use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    event::listener,
    reactive::{Effect, Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    ui_events::keyboard::Modifiers,
    views::{Decorators, Label, Scroll, Stack, Svg, VirtualStack},
};
use settings::{color::LapceColor, icon::LapceIcons};

use crate::{
    alert::wrapped,
    page_view::text_button,
    pages::{
        List, PagesData, Trouble,
        icon::page_icon,
        tree::{Row, rows},
    },
};

/// The panel. The list is asked for, which starts the bridge, when it shows for the first time:
/// `is_shown`. `current` is the page in the active tab. `open` shows the page with a route, with
/// `true` in a tab of its own.
pub(crate) fn pages_panel(
    pages: PagesData,
    common: Rc<CommonData>,
    is_shown: impl Fn() -> bool + 'static,
    current: Memo<Option<String>>,
    open: impl Fn(&str, bool) + Clone + 'static,
) -> impl View {
    let config = common.config;
    let toggled: RwSignal<HashSet<String>> = RwSignal::new(HashSet::new());
    {
        let pages = pages.clone();
        Effect::new(move |_| {
            // Also when the settings of the bridge have changed since it was asked.
            pages.track_settings();
            if is_shown() {
                Effect::untrack(|| match pages.list.get() {
                    List::Failed(Trouble::NotSetUp) => pages.load_list(|_| {}),
                    _ => pages.need_list(),
                });
            }
        });
    }

    let list = pages.list;
    let trouble = Memo::new(move |_| {
        list.with(|list| match list {
            List::NotAsked | List::Ready(_) => None,
            List::Loading => Some(None),
            List::Failed(trouble) => Some(Some(trouble.clone())),
        })
    });
    let notice = move |trouble: Option<Option<Trouble>>| -> AnyView {
        let (title, advice) = match &trouble {
            None => return Stack::new().style(|s| s.hide()).into_any(),
            Some(None) => ("Loading the pages\u{2026}", String::new()),
            Some(Some(trouble)) => (trouble.title(), trouble.advice()),
        };
        let has_failed = trouble.flatten().is_some();
        let pages = pages.clone();
        Stack::new()
            .children((
                Label::new(move || title).style(|s| wrapped(s).width_full()),
                Label::new(move || advice.clone()).style(move |s| {
                    wrapped(s)
                        .width_full()
                        .color(config.get().color(LapceColor::EDITOR_DIM))
                        .apply_if(!has_failed, |s| s.hide())
                }),
                text_button(
                    "Try Again",
                    "Load the list of pages again",
                    move || pages.load_list(|_| {}),
                    config,
                )
                .style(move |s| s.apply_if(!has_failed, |s| s.hide())),
            ))
            .style(|s| {
                s.flex_col()
                    .items_start()
                    .width_full()
                    .gap(8.0)
                    .padding(10.0)
                    .line_height(1.5)
            })
            .into_any()
    };

    let shown_rows = Memo::new(move |_| {
        list.with(|list| match list {
            List::Ready(pages) => {
                toggled.with(|toggled| Rc::new(rows(pages, toggled)))
            }
            _ => Rc::default(),
        })
    });
    let line_height = common.ui_line_height;
    let tree = Scroll::new(
        VirtualStack::with_view(
            move || {
                shown_rows.with(|rows| {
                    rows.iter().cloned().collect::<floem::imbl::Vector<Row>>()
                })
            },
            move |row| row_view(row, current, toggled, open.clone(), &common),
        )
        .item_size_fixed(move || line_height.get())
        .accessible_role(Role::Tree)
        .style(|s| s.flex_col().min_width_full()),
    )
    .style(|s| s.absolute().size_full().line_height(1.8));
    Stack::new()
        .children((
            Stack::new()
                .children_from(move || trouble.get(), notice)
                .style(|s| s.width_full()),
            Stack::new().children((tree,)).style(|s| {
                s.width_full()
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .min_height(0.0)
            }),
        ))
        .style(|s| s.absolute().size_full().flex_col())
        .debug_name("Pages Panel")
}

/// A page, or a part of routes that is none. A click opens the page; one on the arrow, and one on
/// a part, opens or closes what is under it.
fn row_view(
    row: Row,
    current: Memo<Option<String>>,
    toggled: RwSignal<HashSet<String>>,
    open: impl Fn(&str, bool) + 'static,
    common: &CommonData,
) -> AnyView {
    let config = common.config;
    let line_height = common.ui_line_height;
    let toggle = {
        let route = row.route.clone();
        move || {
            toggled.update(|toggled| {
                if !toggled.remove(&route) {
                    toggled.insert(route.clone());
                }
            })
        }
    };
    let is_current = {
        let route = row.route.clone();
        Memo::new(move |_| current.with(|current| current.as_ref() == Some(&route)))
    };
    let (is_open, has_children) = (row.open == Some(true), row.open.is_some());
    let arrow = {
        let toggle = toggle.clone();
        Svg::new(move || {
            config.get().ui_svg(if is_open {
                LapceIcons::ITEM_OPENED
            } else {
                LapceIcons::ITEM_CLOSED
            })
        })
        .style(move |s| {
            let config = config.get();
            let size = config.ui.icon_size() as f32;
            let color = config.color(LapceColor::LAPCE_ICON_ACTIVE);
            s.size(size, size)
                .flex_shrink(0.0f32)
                .margin_left(10.0)
                .color(if has_children {
                    color
                } else {
                    color.with_alpha(0.0)
                })
                .apply_if(!has_children, |s| s.pointer_events_none())
        })
        .on_click(move |_| toggle())
    };
    let icon = if row.is_page {
        page_icon(row.icon.as_deref())
    } else if is_open {
        LapceIcons::DIRECTORY_OPENED
    } else {
        LapceIcons::DIRECTORY_CLOSED
    };
    let icon = Svg::new(move || config.get().ui_svg(icon)).style(move |s| {
        let config = config.get();
        let size = config.ui.icon_size() as f32;
        s.size(size, size)
            .flex_shrink(0.0f32)
            .margin_horiz(6.0)
            .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
    });
    let title = row.title.clone();
    // A click does not tell the keys that are held.
    let is_apart = Rc::new(Cell::new(false));
    let pressed = is_apart.clone();
    Stack::horizontal()
        .children((
            arrow,
            icon,
            Label::new(move || title.clone()).style(|s| s.selectable(false)),
        ))
        .on_event_cont(listener::PointerDown, move |_, event| {
            pressed.set(is_shortcut_key(event.state.modifiers));
        })
        .on_click({
            let route = row.route.clone();
            move |_| {
                if row.is_page {
                    open(&route, is_apart.take());
                } else {
                    toggle();
                }
            }
        })
        .style(move |s| {
            s.padding_right(15.0)
                .min_width_full()
                .height(line_height.get() as f32)
                .padding_left((row.level * 10) as f32)
                .items_center()
                .cursor(CursorStyle::Pointer)
                .apply_if(is_current.get(), |s| {
                    s.background(
                        config.get().color(LapceColor::PANEL_CURRENT_BACKGROUND),
                    )
                })
                .hover(|s| {
                    s.background(
                        config.get().color(LapceColor::PANEL_HOVERED_BACKGROUND),
                    )
                })
        })
        .semantics(move |node| {
            node.set_role(Role::TreeItem);
            node.set_label(row.title.clone());
            node.set_description(row.route.clone());
            node.set_level(row.level + 1);
            if let Some(open) = row.open {
                node.set_expanded(open);
            }
            node.set_selected(is_current.get());
        })
        .into_any()
}

fn is_shortcut_key(modifiers: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.meta()
    } else {
        modifiers.ctrl()
    }
}

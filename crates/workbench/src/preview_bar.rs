//! The bar above what a preview tab shows: back and forward, and for a page also its route, for
//! whom it is shown, and its source.

use std::{path::PathBuf, sync::Arc};

use app_types::markdown_preview::MarkdownPreviewSource;
use bridge::docs::Audience;
use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::{Role, Toggled},
    reactive::{Memo, ReadSignal, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    views::{Decorators, Label, Stack},
};
use settings::{LapceConfig, color::LapceColor, icon::LapceIcons};
use ui::widgets::clickable_icon;

use crate::{pages::PagesData, preview_state::PreviewTab};

/// The bar of `tab`. A Markdown document has one only when there is somewhere to go back or
/// forward to.
pub(crate) fn preview_bar(
    tab: PreviewTab,
    pages: PagesData,
    title: impl Fn() -> String + Clone + 'static,
    open_source: impl Fn(PathBuf, Option<usize>) + Clone + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let route = {
        let tab = tab.clone();
        Memo::new(move |_| match tab.source() {
            MarkdownPreviewSource::Page(route) => Some(route),
            _ => None,
        })
    };
    let history = tab.history;
    let can_step = move |forward| history.with(|history| history.can_step(forward));
    let is_shown = Memo::new(move |_| {
        route.get().is_some() || can_step(false) || can_step(true)
    });

    let step = |forward: bool, name: &'static str| {
        let tab = tab.clone();
        let icon = if forward {
            LapceIcons::LOCATION_FORWARD
        } else {
            LapceIcons::LOCATION_BACKWARD
        };
        clickable_icon(
            move || icon,
            move || {
                tab.step(forward);
            },
            || false,
            move || !can_step(forward),
            move || name,
            config,
        )
    };
    let name = Label::new(title).style(|s| {
        s.margin_left(8.0)
            .min_width(0.0)
            .text_ellipsis()
            .selectable(false)
    });
    let for_page = {
        let tab = tab.clone();
        move |route: Option<String>| -> AnyView {
            let Some(route) = route else {
                return Stack::new().into_any();
            };
            page_part(route, &tab, pages.clone(), open_source.clone(), config)
        }
    };
    Stack::horizontal()
        .children((
            step(false, "Back"),
            step(true, "Forward"),
            name,
            Stack::new()
                .children_from(move || route.get(), for_page)
                .style(|s| s.flex_grow(1.0f32).min_width(0.0)),
        ))
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .flex_shrink(0.0f32)
                .items_center()
                .padding_horiz(6.0)
                .padding_vert(2.0)
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .apply_if(!is_shown.get(), |s| s.hide())
        })
        .debug_name("Preview Bar")
}

/// What the bar has for a page.
fn page_part(
    route: String,
    tab: &PreviewTab,
    pages: PagesData,
    open_source: impl Fn(PathBuf, Option<usize>) + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> AnyView {
    let audience = tab.audience;
    let choice = move |which: Audience,
                       name: &'static str,
                       explained: &'static str| {
        ui::widgets::tooltip_label(
            config,
            Label::new(move || name)
                .on_click(move |_| {
                    if audience.get_untracked() != which {
                        audience.set(which);
                    }
                })
                .semantics(move |node| {
                    node.set_role(Role::Button);
                    node.set_label(name);
                    node.set_toggled(if audience.get() == which {
                        Toggled::True
                    } else {
                        Toggled::False
                    });
                })
                .style(move |s| {
                    let config = config.get();
                    let is_chosen = audience.get() == which;
                    s.padding_horiz(8.0)
                        .padding_vert(1.0)
                        .border_radius(4.0)
                        .selectable(false)
                        .cursor(CursorStyle::Pointer)
                        .color(config.color(if is_chosen {
                            LapceColor::EDITOR_FOREGROUND
                        } else {
                            LapceColor::EDITOR_DIM
                        }))
                        .apply_if(is_chosen, |s| {
                            s.background(
                                config.color(LapceColor::PANEL_CURRENT_BACKGROUND),
                            )
                        })
                }),
            move || explained,
        )
    };
    let reloads = tab.reloads;
    let source = {
        let pages = pages.clone();
        let route = route.clone();
        move || {
            if let Some(path) = pages.source_of(&route) {
                open_source(path, None);
            }
        }
    };
    Stack::horizontal()
        .children((
            // The title is the route until it is known.
            Label::new(move || match pages.title(&route) {
                Some(_) => route.clone(),
                None => String::new(),
            })
            .style(move |s| {
                s.margin_horiz(8.0)
                    .min_width(0.0)
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .text_ellipsis()
                    .selectable(false)
                    .color(config.get().color(LapceColor::EDITOR_DIM))
            }),
            choice(Audience::Humans, "Humans", "Show what people read"),
            choice(Audience::Agents, "Agents", "Show what agents get"),
            clickable_icon(
                || LapceIcons::DEBUG_RESTART,
                move || reloads.update(|reloads| *reloads += 1),
                || false,
                || false,
                || "Reload Page",
                config,
            ),
            clickable_icon(
                || LapceIcons::SYMBOL_KIND_FILE,
                source,
                || false,
                || false,
                || "Open Source to the Side",
                config,
            ),
        ))
        .style(|s| s.width_full().min_width(0.0).items_center().gap(4.0))
        .into_any()
}

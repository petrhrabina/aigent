use std::{path::PathBuf, rc::Rc};

use floem::{
    ParentView, View,
    event::listener,
    peniko::Color,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    style::CursorStyle,
    views::{Decorators, Label, Scroll, Stack, Svg, VirtualStack, VirtualVector},
};

use super::position::PanelPosition;
use crate::window_tab::WindowTabData;
use command::InternalCommand;
use editor::location::EditorLocation;
pub use editor::symbol::{SymbolData, SymbolInformationItemData};
use settings::{color::LapceColor, icon::LapceIcons};

pub struct VirtualList {
    root: Option<RwSignal<Option<SymbolData>>>,
}

impl VirtualList {
    pub fn new(root: Option<RwSignal<Option<SymbolData>>>) -> Self {
        Self { root }
    }
}

impl
    VirtualVector<(
        usize,
        usize,
        Rc<PathBuf>,
        RwSignal<SymbolInformationItemData>,
    )> for VirtualList
{
    fn total_len(&self) -> usize {
        if let Some(root) = self.root.as_ref().and_then(|x| x.get()) {
            root.file.get_untracked().child_count()
        } else {
            0
        }
    }

    fn slice(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<
        Item = (
            usize,
            usize,
            Rc<PathBuf>,
            RwSignal<SymbolInformationItemData>,
        ),
    > {
        if let Some(root) = self.root.as_ref().and_then(|x| x.get()) {
            let min = range.start;
            let max = range.end;
            let children = root.get_children(min, max);
            children.into_iter()
        } else {
            Vec::new().into_iter()
        }
    }
}

pub(crate) fn symbol_panel(
    window_tab_data: Rc<WindowTabData>,
    _position: PanelPosition,
) -> impl View {
    let config = window_tab_data.common.config;
    let ui_line_height = window_tab_data.common.ui_line_height;
    Scroll::new(
        VirtualStack::full(
            {
                let window_tab_data = window_tab_data.clone();
                move || {
                    let editor = window_tab_data.main_split.get_active_editor();
                    VirtualList::new(editor.map(|x| x.doc().document_symbol_data))
                }
            },
            move |(_, _, _, item)| item.get_untracked().id,
            move |(_, level, path, rw_data)| {
                let data = rw_data.get_untracked();
                let open = data.open;
                let has_child = !data.children.is_empty();
                let kind = data.item.kind;
                Stack::new()
                    .children((
                        Stack::new()
                            .children(
                                Svg::new(move || {
                                    let config = config.get();
                                    let svg_str = match open.get() {
                                        true => LapceIcons::ITEM_OPENED,
                                        false => LapceIcons::ITEM_CLOSED,
                                    };
                                    config.ui_svg(svg_str)
                                })
                                .style(move |s| {
                                    let config = config.get();
                                    let color = if has_child {
                                        config.color(LapceColor::LAPCE_ICON_ACTIVE)
                                    } else {
                                        Color::TRANSPARENT
                                    };
                                    let size = config.ui.icon_size() as f32;
                                    s.size(size, size).color(color)
                                }),
                            )
                            .style(|s| {
                                s.padding(4.0).margin_left(6.0).margin_right(2.0)
                            })
                            .on_event_stop(listener::Click, {
                                move |_x, _| {
                                    if has_child {
                                        open.update(|x| {
                                            *x = !*x;
                                        });
                                    }
                                }
                            }),
                        Svg::new(move || {
                            let config = config.get();
                            config
                                .symbol_svg(&kind)
                                .unwrap_or_else(|| config.ui_svg(LapceIcons::FILE))
                        })
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;
                            s.min_width(size)
                                .size(size, size)
                                .margin_right(5.0)
                                .color(config.symbol_color(&kind).unwrap_or_else(
                                    || config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                ))
                        }),
                        Label::new(move || data.name.replace('\n', "↵"))
                            .style(move |s| s.selectable(false)),
                        Label::new(move || data.detail.clone().unwrap_or_default())
                            .style(move |s| {
                                s.margin_left(6.0)
                                    .color(
                                        config.get().color(LapceColor::EDITOR_DIM),
                                    )
                                    .selectable(false)
                                    .apply_if(
                                        data.item.detail.clone().is_none(),
                                        |s| s.hide(),
                                    )
                            }),
                    ))
                    .style(move |s| {
                        s.padding_right(5.0)
                            .padding_left((level * 10) as f32)
                            .items_center()
                            .height(ui_line_height.get())
                            .hover(|s| {
                                s.background(
                                    config
                                        .get()
                                        .color(LapceColor::PANEL_HOVERED_BACKGROUND),
                                )
                                .cursor(CursorStyle::Pointer)
                            })
                    })
                    .on_event_stop(listener::Click, {
                        let window_tab_data = window_tab_data.clone();
                        let data = rw_data;
                        move |_, _| {
                            let data = data.get_untracked();
                            window_tab_data
                                .common
                                .internal_command
                                .send(InternalCommand::JumpToLocation {
                                location: EditorLocation {
                                    path: path.to_path_buf(),
                                    position: Some(
                                        editor::location::EditorPosition::Position(
                                            data.item.selection_range.start,
                                        ),
                                    ),
                                    scroll_offset: None,
                                    ignore_unconfirmed: false,
                                    same_editor_tab: false,
                                },
                            });
                        }
                    })
            },
        )
        .item_size_fixed(move || ui_line_height.get())
        .style(|s| s.flex_col().absolute().min_width_full()),
    )
    .style(|s| s.absolute().size_full())
}

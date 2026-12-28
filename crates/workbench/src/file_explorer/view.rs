use floem::ui_events::pointer::PointerButton;
use std::{path::Path, rc::Rc, sync::Arc};

use floem::{
    ParentView, View,
    accesskit::Role,
    event::listener,
    kurbo::Rect,
    peniko::Color,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{AlignItems, CursorStyle, Position, Style},
    views::{Decorators, Empty, Label, Scroll, Stack, Svg, VirtualStack},
};
use floem_rope::Rope;
use language::selection::Selection;
use rpc::{
    file::{FileNodeViewData, FileNodeViewKind, Naming},
    source_control::FileDiffKind,
};

use super::{data::FileExplorerData, node::FileNodeVirtualList};
use crate::{
    panel::view::foldable_panel_section,
    projects::{
        ProjectsData,
        view::{projects_header, projects_section},
    },
    source_control::SourceControlData,
    window_tab::WindowTabData,
};
use app_types::{
    focus::{DragContent, Focus},
    panel::{PanelSection, kind::PanelKind, position::PanelPosition},
};
use editor::text_input::TextInputBuilder;
use settings::{LapceConfig, color::LapceColor, icon::LapceIcons};
use ui::pointer::capture_pointer;

/// Blends `foreground` with `background`.
///
/// Uses the alpha channel from `foreground` - if `foreground` is opaque, `foreground` will be
/// returned unchanged.
///
/// The result is always opaque regardless of the transparency of the inputs.
fn blend_colors(background: Color, foreground: Color) -> Color {
    let background = background.to_rgba8();
    let foreground = foreground.to_rgba8();
    let a: u16 = foreground.a.into();
    let [r, g, b] = [
        [background.r, foreground.r],
        [background.g, foreground.g],
        [background.b, foreground.b],
    ]
    .map(|x| x.map(u16::from))
    .map(|[b, f]| (a * f + (255 - a) * b) / 255)
    .map(|x| x as u8);

    Color::from_rgba8(r, g, b, 255)
}

/// The least height of the two sections while both are unfolded.
const LEAST_HEIGHT: f64 = 90.0;

/// The height of the projects over the files in a panel that is `available` high: what the user
/// gave them, or what they need for `content`, but no more than a half.
fn projects_height(given: Option<f64>, content: f64, available: f64) -> f64 {
    match given {
        Some(given) => given.min(available - LEAST_HEIGHT).max(LEAST_HEIGHT),
        None => content.min(available / 2.0).max(LEAST_HEIGHT),
    }
}

/// The projects with their threads, and under them the files of the project of the window tab.
pub(crate) fn file_explorer_panel(
    window_tab_data: Rc<WindowTabData>,
    position: PanelPosition,
) -> impl View {
    let config = window_tab_data.common.config;
    let data = window_tab_data.file_explorer.clone();
    let source_control = window_tab_data.source_control.clone();
    let panel = window_tab_data.panel.clone();
    let projects = &window_tab_data.projects;
    let tab = window_tab_data.window_tab_id;
    let in_front = window_tab_data.in_front;

    let projects_open = projects.data.section_open;
    let files_open = panel.section_open(PanelSection::FileExplorer);
    let given = projects.data.height;
    let header_height = RwSignal::new(0.0);
    let content_height = RwSignal::new(0.0);
    let available = RwSignal::new(0.0);
    let height = Memo::new(move |_| {
        let content = header_height.get() + content_height.get();
        projects_height(given.get(), content, available.get())
    });

    let projects_section = foldable_panel_section(
        projects_header(projects, tab, &window_tab_data.common).on_event_stop(
            listener::LayoutChanged,
            move |_, e| {
                // With the space around it.
                header_height.set(e.new_box.height() + 12.0);
            },
        ),
        projects_section(
            projects,
            tab,
            &window_tab_data.agent,
            window_tab_data.main_split.editors,
            in_front,
            move || {
                in_front.get()
                    && projects_open.get()
                    && panel.is_panel_shown(&PanelKind::FileExplorer, true)
            },
            content_height,
        ),
        projects_open,
        config,
    )
    .style(move |s| {
        let s = s.width_full().flex_col().min_height(0.0);
        if !projects_open.get() {
            s
        } else if position.is_bottom() || !files_open.get() {
            s.flex_grow(1.0f32).flex_basis(0.0)
        } else {
            s.height(height.get()).flex_shrink(0.0f32)
        }
    });
    let edge = projects_edge(projects.data.clone(), height, available, config)
        .style(move |s| {
            let both = projects_open.get() && files_open.get();
            s.apply_if(position.is_bottom() || !both, |s| s.hide())
        });
    let files = foldable_panel_section(
        Label::new("File Explorer").style(move |s| s.selectable(false)),
        Stack::new()
            .children(file_explorer_view(data, source_control))
            .style(|s| s.size_full()),
        files_open,
        config,
    )
    .style(move |s| {
        let s = s.width_full().flex_col();
        if files_open.get() {
            s.flex_grow(1.0f32).flex_basis(0.0)
        } else {
            s
        }
    });

    Stack::new()
        .children((projects_section, edge, files))
        .on_event_stop(listener::LayoutChanged, move |_, e| {
            available.set(e.new_box.height());
        })
        .style(move |s| {
            s.width_full()
                .apply_if(!position.is_bottom(), |s| s.flex_col())
        })
        .debug_name("File Explorer Panel")
}

/// The edge between the projects and the files, which is dragged to resize them.
fn projects_edge(
    data: ProjectsData,
    height: Memo<f64>,
    available: RwSignal<f64>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let drag_start: RwSignal<Option<f64>> = RwSignal::new(None);
    let given = data.height;
    Empty::new()
        .on_event_stop(listener::PointerDown, move |cx, event| {
            capture_pointer(cx, event);
            drag_start.set(Some(event.state.logical_point().y));
        })
        .on_event_stop(listener::PointerMove, move |_, event| {
            if let Some(start) = drag_start.get_untracked() {
                // The points are in the edge, which moves too.
                let moved = event.current.logical_point().y - start;
                let to = height.get_untracked() + moved;
                let to = projects_height(Some(to), 0.0, available.get_untracked());
                if given.get_untracked() != Some(to) {
                    given.set(Some(to));
                }
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| {
            if drag_start.get_untracked().is_some() {
                drag_start.set(None);
                data.save();
            }
        })
        .style(move |s| {
            let caret = config.get().color(LapceColor::EDITOR_CARET);
            let marked = move |s: Style| {
                s.background(caret)
                    .cursor(CursorStyle::RowResize)
                    .z_index(2)
            };
            s.width_full()
                .height(4.0)
                .margin_vert(-2.0)
                .flex_shrink(0.0f32)
                .apply_if(drag_start.get().is_some(), marked)
                .hover(marked)
        })
        .debug_name("Projects Edge")
}

/// Initialize the file explorer's naming (renaming, creating, etc.) editor with the given path.
fn initialize_naming_editor_with_path(data: &FileExplorerData, path: &Path) {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    // Start with the part of the file or directory name before the extension
    // selected.
    let selection_end = {
        let without_leading_dot = file_name.strip_prefix('.').unwrap_or(&file_name);
        let idx = without_leading_dot
            .find('.')
            .unwrap_or(without_leading_dot.len());

        idx + file_name.len() - without_leading_dot.len()
    };

    initialize_naming_editor(data, &file_name, Some(selection_end));
}

fn initialize_naming_editor(
    data: &FileExplorerData,
    text: &str,
    selection_end: Option<usize>,
) {
    let text = Rope::from(text);
    let selection_end = selection_end.unwrap_or(text.len());

    let doc = data.naming_editor_data.doc();
    doc.reload(text, true);
    data.naming_editor_data.cursor().update(|cursor| {
        cursor.set_insert(Selection::region(0, selection_end, cursor.affinity()))
    });

    data.naming
        .update(|naming| naming.set_editor_needs_reset(false));
}

/// The node's change against git: a folder's is Modified when anything under it changed.
fn file_node_diff(
    node: &FileNodeViewData,
    source_control: &SourceControlData,
) -> Option<FileDiffKind> {
    source_control.file_diffs.with(|file_diffs| {
        let FileNodeViewKind::Path(path) = &node.kind else {
            return None;
        };

        if node.is_dir {
            file_diffs
                .keys()
                .find(|p| p.as_path().starts_with(path))
                .map(|_| FileDiffKind::Modified)
        } else {
            file_diffs.get(path).map(|(diff, _)| diff.kind())
        }
    })
}

/// The node's change in words, as VS Code's explorer labels it.
fn file_node_diff_words(
    node: &FileNodeViewData,
    source_control: &SourceControlData,
) -> Option<&'static str> {
    let diff = file_node_diff(node, source_control)?;
    Some(if node.is_dir {
        "contains changes"
    } else {
        match diff {
            FileDiffKind::Modified => "modified",
            FileDiffKind::Added => "added",
            FileDiffKind::Deleted => "deleted",
            FileDiffKind::Renamed => "renamed",
        }
    })
}

fn file_node_text_color(
    config: ReadSignal<Arc<LapceConfig>>,
    node: FileNodeViewData,
    source_control: SourceControlData,
) -> Color {
    let diff = file_node_diff(&node, &source_control);

    let color = match diff {
        Some(FileDiffKind::Modified | FileDiffKind::Renamed) => {
            LapceColor::SOURCE_CONTROL_MODIFIED
        }
        Some(FileDiffKind::Added) => LapceColor::SOURCE_CONTROL_ADDED,
        Some(FileDiffKind::Deleted) => LapceColor::SOURCE_CONTROL_REMOVED,
        None => LapceColor::PANEL_FOREGROUND,
    };

    config.get().color(color)
}

fn file_node_text_view(
    data: FileExplorerData,
    node: FileNodeViewData,
    source_control: SourceControlData,
) -> impl View {
    let config = data.common.config;
    let ui_line_height = data.common.ui_line_height;

    match node.kind.clone() {
        FileNodeViewKind::Path(path) => {
            if node.is_root {
                let file = path.clone();
                Stack::new().children(
                    Stack::new().children((
                        Label::new(move || {
                            file.file_name()
                                .map(|f| f.to_string_lossy().to_string())
                                .unwrap_or_default()
                        })
                        .style(move |s| {
                            s.height(ui_line_height.get())
                                .color(file_node_text_color(
                                    config,
                                    node.clone(),
                                    source_control.clone(),
                                ))
                                .padding_right(5.0)
                                .selectable(false)
                        }),
                        Label::new(move || path.to_string_lossy().to_string())
                            .style(move |s| {
                                s.height(ui_line_height.get())
                                    .color(
                                        config
                                            .get()
                                            .color(LapceColor::PANEL_FOREGROUND_DIM),
                                    )
                                    .selectable(false)
                            }),
                    )),
                )
            } else {
                Stack::new().children(
                    Label::new(move || {
                        path.file_name()
                            .map(|f| f.to_string_lossy().to_string())
                            .unwrap_or_default()
                    })
                    .style(move |s| {
                        s.height(ui_line_height.get())
                            .color(file_node_text_color(
                                config,
                                node.clone(),
                                source_control.clone(),
                            ))
                            .selectable(false)
                    }),
                )
            }
        }
        FileNodeViewKind::Renaming { path, err } => {
            if data.naming.with_untracked(Naming::editor_needs_reset) {
                initialize_naming_editor_with_path(&data, &path);
            }

            file_node_input_view(data, err.clone())
        }
        FileNodeViewKind::Naming { err } => {
            if data.naming.with_untracked(Naming::editor_needs_reset) {
                initialize_naming_editor(&data, "", None);
            }

            file_node_input_view(data, err.clone())
        }
        FileNodeViewKind::Duplicating { source, err } => {
            if data.naming.with_untracked(Naming::editor_needs_reset) {
                initialize_naming_editor_with_path(&data, &source);
            }

            file_node_input_view(data, err.clone())
        }
    }
}

/// Input used for naming a file/directory
fn file_node_input_view(data: FileExplorerData, err: Option<String>) -> Stack {
    let ui_line_height = data.common.ui_line_height;

    let naming_editor_data = data.naming_editor_data.clone();
    let text_input_file_explorer_data = data.clone();
    let focus = data.common.focus;
    let config = data.common.config;

    let is_focused = move || {
        focus.with_untracked(|focus| focus == &Focus::Panel(PanelKind::FileExplorer))
    };
    let naming = data.naming;
    let text_input_view = TextInputBuilder::new()
        .tab_does_nothing()
        .is_focused(is_focused)
        .key_focus(text_input_file_explorer_data)
        .build_editor(naming_editor_data.clone())
        .semantics(move |node| {
            let name = naming.with(|naming| match naming {
                Naming::None => None,
                Naming::Renaming(_) => Some("Rename"),
                Naming::NewNode(new) if new.is_dir => Some("New Folder"),
                Naming::NewNode(_) => Some("New File"),
                Naming::Duplicating(_) => Some("Duplicate"),
            });
            if let Some(name) = name {
                node.set_label(name);
            }
        })
        .style(|s| s.keyboard_navigable())
        .on_event_stop(listener::FocusLost, move |_, _| {
            data.finish_naming();
            data.naming.set(Naming::None);
        })
        .style(move |s| {
            s.width_full()
                .height(ui_line_height.get())
                .padding(0.0)
                .margin(0.0)
                .border_radius(6.0)
                .border(1.0)
                .border_color(config.get().color(LapceColor::LAPCE_BORDER))
        });

    let text_input_id = text_input_view.id();
    text_input_id.request_focus();

    if let Some(err) = err {
        Stack::new().children(
            Stack::new()
                .children((
                    text_input_view,
                    Label::new(move || err.clone()).style(move |s| {
                        let config = config.get();

                        let editor_background_color =
                            config.color(LapceColor::PANEL_CURRENT_BACKGROUND);
                        let error_background_color =
                            config.color(LapceColor::ERROR_LENS_ERROR_BACKGROUND);

                        let background_color = blend_colors(
                            editor_background_color,
                            error_background_color,
                        );

                        s.position(Position::Absolute)
                            .inset_top(ui_line_height.get())
                            .width_full()
                            .color(
                                config
                                    .color(LapceColor::ERROR_LENS_ERROR_FOREGROUND),
                            )
                            .background(background_color)
                            .z_index(100)
                    }),
                ))
                .style(|s| s.flex_grow(1.0f32)),
        )
    } else {
        Stack::new().children(text_input_view)
    }
    .style(move |s| s.width_full())
}

fn file_explorer_view(
    data: FileExplorerData,
    source_control: SourceControlData,
) -> impl View {
    let root = data.root;
    let ui_line_height = data.common.ui_line_height;
    let config = data.common.config;
    let naming = data.naming;
    let scroll_to_line = data.scroll_to_line;
    let select = data.select;
    let secondary_click_data = data.clone();
    let scroll_rect = RwSignal::new(Rect::ZERO);
    let focus = data.common.focus;

    Scroll::new(
        VirtualStack::full(
            move || FileNodeVirtualList::new(root.get(), data.naming.get()),
            move |node| (node.kind.clone(), node.is_dir, node.open, node.level),
            move |node| {
                let level = node.level;
                let data = data.clone();
                let click_data = data.clone();
                let double_click_data = data.clone();
                let secondary_click_data = data.clone();
                let aux_click_data = data.clone();
                let kind = node.kind.clone();
                let open = node.open;
                let is_dir = node.is_dir;
                let row_name = node
                    .kind
                    .path()
                    .filter(|_| matches!(node.kind, FileNodeViewKind::Path(_)))
                    .and_then(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned());
                let row_node = node.clone();
                let row_source_control = source_control.clone();

                let view = Stack::new()
                    .children((
                        Svg::new(move || {
                            let config = config.get();
                            let svg_str = match open {
                                true => LapceIcons::ITEM_OPENED,
                                false => LapceIcons::ITEM_CLOSED,
                            };
                            config.ui_svg(svg_str)
                        })
                        .style(move |s| {
                            let config = config.get();
                            let size = config.ui.icon_size() as f32;

                            let color = if is_dir {
                                config.color(LapceColor::LAPCE_ICON_ACTIVE)
                            } else {
                                Color::TRANSPARENT
                            };
                            s.size(size, size)
                                .flex_shrink(0.0f32)
                                .margin_left(10.0)
                                .color(color)
                        }),
                        {
                            let kind = kind.clone();
                            let kind_for_style = kind.clone();
                            // TODO: use the current naming input as the path for the file svg
                            Svg::new(move || {
                                let config = config.get();
                                if is_dir {
                                    let svg_str = match open {
                                        true => LapceIcons::DIRECTORY_OPENED,
                                        false => LapceIcons::DIRECTORY_CLOSED,
                                    };
                                    config.ui_svg(svg_str)
                                } else if let Some(path) = kind.path() {
                                    config.file_svg(path).0
                                } else {
                                    config.ui_svg(LapceIcons::FILE)
                                }
                            })
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;

                                s.size(size, size)
                                    .flex_shrink(0.0f32)
                                    .margin_horiz(6.0)
                                    .apply_if(is_dir, |s| {
                                        s.color(
                                            config.color(
                                                LapceColor::LAPCE_ICON_ACTIVE,
                                            ),
                                        )
                                    })
                                    .apply_if(!is_dir, |s| {
                                        s.apply_opt(
                                            kind_for_style
                                                .path()
                                                .and_then(|p| config.file_svg(p).1),
                                            Style::color,
                                        )
                                    })
                            })
                        },
                        file_node_text_view(data, node, source_control.clone()),
                    ))
                    .style({
                        let kind = kind.clone();
                        move |s| {
                            s.padding_right(15.0)
                                .min_width_full()
                                .padding_left((level * 10) as f32)
                                .align_items(AlignItems::CENTER)
                                .hover(|s| {
                                    s.background(
                                        config.get().color(
                                            LapceColor::PANEL_HOVERED_BACKGROUND,
                                        ),
                                    )
                                    .cursor(CursorStyle::Pointer)
                                })
                                .apply_if(
                                    select
                                        .get()
                                        .map(|x| x == kind)
                                        .unwrap_or_default(),
                                    |x| {
                                        x.background(config.get().color(
                                            LapceColor::PANEL_CURRENT_BACKGROUND,
                                        ))
                                    },
                                )
                        }
                    })
                    .debug_name("file item")
                    .semantics({
                        let kind = kind.clone();
                        move |node| {
                            node.set_role(Role::TreeItem);
                            if let Some(name) = &row_name {
                                node.set_label(name.clone());
                            }
                            node.set_level(level + 1);
                            if is_dir {
                                node.set_expanded(open);
                            }
                            node.set_selected(
                                select.with(|select| select.as_ref() == Some(&kind)),
                            );
                            if let Some(words) =
                                file_node_diff_words(&row_node, &row_source_control)
                            {
                                node.set_description(words);
                            }
                        }
                    });

                // Only handle click events if we are not naming the file node
                if let FileNodeViewKind::Path(path) = &kind {
                    let click_path = path.clone();
                    let double_click_path = path.clone();
                    let secondary_click_path = path.clone();
                    let aux_click_path = path.clone();
                    let dragged_path = path.clone();
                    let dragging = click_data.common.dragging;
                    // It can be dropped in the message to the agent.
                    view.draggable()
                        .on_event_stop(listener::DragStart, move |_, _| {
                            let path = dragged_path.clone();
                            dragging.set(Some(DragContent::Path(path)));
                        })
                        .on_event_stop(listener::DragEnd, move |_, _| {
                            dragging.set(None);
                        })
                        .on_event_stop(listener::DragCancel, move |_, _| {
                            dragging.set(None);
                        })
                        .on_event_stop(listener::Click, {
                            let kind = kind.clone();
                            move |_, _| {
                                click_data.click(&click_path, config);
                                select.update(|x| *x = Some(kind.clone()));
                                focus.set(Focus::Panel(PanelKind::FileExplorer));
                            }
                        })
                        .on_event(listener::DoubleClick, {
                            move |_, _| {
                                double_click_data
                                    .double_click(&double_click_path, config)
                            }
                        })
                        .on_event_stop(listener::SecondaryClick, move |_, _| {
                            secondary_click_data
                                .secondary_click(&secondary_click_path);
                        })
                        .on_event_stop(listener::PointerDown, move |_, event| {
                            let pointer_event = event;
                            if pointer_event.button == Some(PointerButton::Auxiliary)
                            {
                                aux_click_data.middle_click(&aux_click_path);
                            }
                        })
                } else {
                    view
                }
            },
        )
        .item_size_fixed(move || ui_line_height.get())
        .accessible_role(Role::Tree)
        .style(|s| s.absolute().flex_col().min_width_full()),
    )
    .style(|s| s.absolute().size_full().line_height(1.8))
    .on_event_stop(listener::SecondaryClick, move |_, _| {
        if let Naming::None = naming.get_untracked()
            && let Some(path) = &secondary_click_data.common.workspace.path
        {
            secondary_click_data.secondary_click(path);
        }
    })
    .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
        let rect = e.new_box;
        scroll_rect.set(rect);
    })
    .scroll_to(move || {
        if let Some(line) = scroll_to_line.get() {
            let line_height = ui_line_height.get_untracked();
            Some(
                (
                    0.0,
                    line * line_height - scroll_rect.get_untracked().height() / 2.0,
                )
                    .into(),
            )
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::projects_height;

    #[test]
    fn the_projects_leave_the_files_their_space() {
        assert_eq!(projects_height(None, 200.0, 600.0), 200.0, "what they need");
        assert_eq!(
            projects_height(None, 900.0, 600.0),
            300.0,
            "but only a half"
        );
        assert_eq!(projects_height(Some(450.0), 200.0, 600.0), 450.0);
        assert_eq!(projects_height(Some(599.0), 200.0, 600.0), 510.0);
        assert_eq!(projects_height(Some(10.0), 200.0, 600.0), 90.0);
    }
}

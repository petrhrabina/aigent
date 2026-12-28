use std::{rc::Rc, sync::Arc};

use floem::{
    ParentView, View,
    accesskit::Role,
    event::listener,
    menu::Menu,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate},
    style::{AlignItems, CursorStyle, JustifyContent},
    views::{Decorators, DragWindowArea, Empty, Label, Stack, Svg},
    window::Window,
};
use language::command::{EditCommand, FocusCommand};

use crate::{main_split::MainSplitData, window_tab::WindowTabData};
use app_types::{
    listener::Listener, panel::kind::PanelKind, workspace::LapceWorkspace,
};
use command::{CommandKind, LapceCommand, LapceWorkbenchCommand, WindowCommand};
use rpc::source_control::LineCounts;
use settings::{LapceConfig, color::LapceColor, icon::LapceIcons};
use ui::widgets::{Does, clickable_icon, not_clickable_icon};

fn left(
    lapce_command: Listener<LapceCommand>,
    workbench_command: Listener<LapceWorkbenchCommand>,
    config: ReadSignal<Arc<LapceConfig>>,
    num_window_tabs: Memo<usize>,
) -> impl View {
    let is_macos = cfg!(target_os = "macos");
    Stack::new()
        .children((
            Empty::new().style(move |s| {
                let should_hide = if is_macos {
                    num_window_tabs.get() > 1
                } else {
                    true
                };
                s.width(75.0).apply_if(should_hide, |s| s.hide())
            }),
            Stack::new()
                .children(
                    Svg::new(move || config.get().ui_svg(LapceIcons::LOGO)).style(
                        move |s| {
                            let config = config.get();
                            s.size(16.0, 16.0)
                                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                        },
                    ),
                )
                .style(move |s| {
                    s.margin_horiz(10.0).apply_if(is_macos, |s| s.hide())
                }),
            not_clickable_icon(
                || LapceIcons::MENU,
                || false,
                || false,
                || "Menu",
                config,
            )
            .popout_menu(move || window_menu(lapce_command, workbench_command))
            .style(move |s| {
                s.margin_left(4.0)
                    .margin_right(6.0)
                    .apply_if(is_macos, |s| s.hide())
            }),
            DragWindowArea::new()
                .children(Empty::new())
                .style(|s| s.height_full().flex_basis(0.0).flex_grow(1.0f32)),
        ))
        .style(move |s| {
            s.height_full()
                .flex_basis(0.0)
                .flex_grow(1.0f32)
                .items_center()
        })
        .debug_name("Left Side of Top Bar")
}

fn middle(
    workspace: Arc<LapceWorkspace>,
    main_split: MainSplitData,
    workbench_command: Listener<LapceWorkbenchCommand>,
    diff_stat: impl View + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let local_workspace = workspace.clone();
    let has_folder = workspace.path.is_some();
    let can_jump_backward = {
        let main_split = main_split.clone();
        Memo::new(move |_| main_split.can_jump_location_backward(true))
    };
    let can_jump_forward =
        Memo::new(move |_| main_split.can_jump_location_forward(true));

    let jump_backward = move || {
        clickable_icon(
            || LapceIcons::LOCATION_BACKWARD,
            move || {
                workbench_command.send(LapceWorkbenchCommand::JumpLocationBackward);
            },
            || false,
            move || !can_jump_backward.get(),
            || "Jump Backward",
            config,
        )
        .style(move |s| s.margin_horiz(6.0))
    };
    let jump_forward = move || {
        clickable_icon(
            || LapceIcons::LOCATION_FORWARD,
            move || {
                workbench_command.send(LapceWorkbenchCommand::JumpLocationForward);
            },
            || false,
            move || !can_jump_forward.get(),
            || "Jump Forward",
            config,
        )
        .style(move |s| s.margin_right(6.0))
    };

    let open_folder = move || {
        not_clickable_icon(
            || LapceIcons::PALETTE_MENU,
            || false,
            || false,
            || "Open Folder / Recent Workspace",
            config,
        )
        .popout_menu(move || {
            Menu::new()
                .item("Open Folder", |i| {
                    i.action(move || {
                        workbench_command.send(LapceWorkbenchCommand::OpenFolder);
                    })
                })
                .item("Open Recent Workspace", |i| {
                    i.action(move || {
                        workbench_command
                            .send(LapceWorkbenchCommand::PaletteWorkspace);
                    })
                })
        })
    };

    Stack::new()
        .children((
            Stack::new()
                .children((
                    DragWindowArea::new().children(Empty::new()).style(|s| {
                        s.height_full().flex_basis(0.0).flex_grow(1.0f32)
                    }),
                    jump_backward(),
                    jump_forward(),
                ))
                .style(|s| {
                    s.height_full()
                        .flex_basis(0)
                        .flex_grow(1.0f32)
                        .items_center()
                        .justify_content(JustifyContent::FLEX_END)
                }),
            Stack::new()
                .children(
                    Stack::new()
                        .children((
                            Svg::new(move || {
                                config.get().ui_svg(LapceIcons::SEARCH)
                            })
                            .style(move |s| {
                                let config = config.get();
                                let icon_size = config.ui.icon_size() as f32;
                                s.size(icon_size, icon_size).color(
                                    config.color(LapceColor::LAPCE_ICON_ACTIVE),
                                )
                            }),
                            Label::new(move || {
                                if let Some(s) = local_workspace.display() {
                                    s
                                } else {
                                    "Open Folder".to_string()
                                }
                            })
                            .style(|s| {
                                s.padding_left(10).padding_right(5).selectable(false)
                            }),
                            open_folder(),
                        ))
                        .style(|s| s.align_items(AlignItems::CENTER)),
                )
                .on_event_stop(listener::PointerDown, |_, _| {})
                .does(
                    move || {
                        if has_folder {
                            "Search files and commands"
                        } else {
                            "Open Folder"
                        }
                    },
                    config,
                )
                .on_event_stop(listener::Click, move |_, _| {
                    if workspace.clone().path.is_some() {
                        workbench_command
                            .send(LapceWorkbenchCommand::PaletteHelpAndFile);
                    } else {
                        workbench_command
                            .send(LapceWorkbenchCommand::PaletteWorkspace);
                    }
                })
                .style(move |s| {
                    let config = config.get();
                    s.flex_basis(0)
                        .flex_grow(10.0f32)
                        .min_width(200.0)
                        .max_width(500.0)
                        .height(26.0)
                        .justify_content(JustifyContent::CENTER)
                        .align_items(AlignItems::CENTER)
                        .border(1.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .border_radius(6.0)
                        .background(config.color(LapceColor::EDITOR_BACKGROUND))
                }),
            Stack::new()
                .children((
                    clickable_icon(
                        || LapceIcons::START,
                        move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::PaletteTask)
                        },
                        || false,
                        || false,
                        || "Run Task",
                        config,
                    )
                    .style(move |s| s.margin_horiz(6.0)),
                    diff_stat,
                    DragWindowArea::new().children(Empty::new()).style(|s| {
                        s.height_full().flex_basis(0.0).flex_grow(1.0f32)
                    }),
                ))
                .style(move |s| {
                    s.height_full()
                        .flex_basis(0)
                        .flex_grow(1.0f32)
                        .items_center()
                        .justify_content(JustifyContent::FLEX_START)
                }),
        ))
        .style(|s| {
            s.height_full()
                .flex_basis(0)
                .flex_grow(2.0f32)
                .align_items(AlignItems::CENTER)
                .justify_content(JustifyContent::CENTER)
        })
        .debug_name("Middle of Top Bar")
}

fn right(
    window_command: Listener<WindowCommand>,
    workbench_command: Listener<LapceWorkbenchCommand>,
    num_window_tabs: Memo<usize>,
    window_maximized: RwSignal<bool>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    Stack::new()
        .children((
            DragWindowArea::new()
                .children(Empty::new())
                .style(|s| s.height_full().flex_basis(0.0).flex_grow(1.0f32)),
            Stack::new()
                .children(
                    not_clickable_icon(
                        || LapceIcons::SETTINGS,
                        || false,
                        || false,
                        || "Settings",
                        config,
                    )
                    .popout_menu(move || {
                        Menu::new()
                            .item("Command Palette", |i| {
                                i.action(move || {
                                    workbench_command
                                        .send(LapceWorkbenchCommand::PaletteCommand)
                                })
                            })
                            .separator()
                            .item("Open Settings", |i| {
                                i.action(move || {
                                    workbench_command
                                        .send(LapceWorkbenchCommand::OpenSettings)
                                })
                            })
                            .item("Open Keyboard Shortcuts", |i| {
                                i.action(move || {
                                    workbench_command.send(
                                        LapceWorkbenchCommand::OpenKeyboardShortcuts,
                                    )
                                })
                            })
                            .item("Open Theme Color Settings", |i| {
                                i.action(move || {
                                    workbench_command.send(
                                    LapceWorkbenchCommand::OpenThemeColorSettings,
                                )
                                })
                            })
                            .separator()
                            .item("About Aigent", |i| {
                                i.action(move || {
                                    workbench_command
                                        .send(LapceWorkbenchCommand::ShowAbout)
                                })
                            })
                    }),
                )
                .style(move |s| s.margin_horiz(6.0).items_center()),
            window_controls_view(
                window_command,
                true,
                num_window_tabs,
                window_maximized,
                config,
            ),
        ))
        .style(|s| {
            s.height_full()
                .flex_basis(0)
                .flex_grow(1.0f32)
                .justify_content(JustifyContent::FLEX_END)
        })
        .debug_name("Right of top bar")
}

/// How many lines the uncommitted changes add and remove. A click shows the changes.
fn diff_stat(window_tab_data: Rc<WindowTabData>) -> impl View {
    let config = window_tab_data.common.config;
    let lines = window_tab_data.source_control.lines;
    let count = move |text: fn(LineCounts) -> String, color: &'static str| {
        Label::new(move || text(lines.get()))
            .style(move |s| s.selectable(false).color(config.get().color(color)))
    };
    Stack::horizontal()
        .children((
            count(
                |lines| format!("+{}", lines.added),
                LapceColor::SOURCE_CONTROL_ADDED,
            ),
            count(
                |lines| format!("-{}", lines.removed),
                LapceColor::SOURCE_CONTROL_REMOVED,
            ),
        ))
        .semantics(move |node| {
            let LineCounts { added, removed } = lines.get();
            node.set_role(Role::Button);
            node.set_label(format!(
                "Uncommitted Changes: {added} added, {removed} removed"
            ));
        })
        .on_event_stop(listener::Click, move |_, _| {
            window_tab_data.show_panel(PanelKind::SourceControl);
        })
        .style(move |s| {
            let hover = config.get().color(LapceColor::PANEL_HOVERED_BACKGROUND);
            s.gap(6.0)
                .padding_horiz(6.0)
                .padding_vert(4.0)
                .border_radius(6.0)
                .items_center()
                .hover(move |s| s.background(hover).cursor(CursorStyle::Pointer))
                .apply_if(lines.get() == LineCounts::default(), |s| s.hide())
        })
        .does(|| "Show Uncommitted Changes", config)
}

pub fn title(window_tab_data: Rc<WindowTabData>) -> impl View {
    let workspace = window_tab_data.workspace.clone();
    let lapce_command = window_tab_data.common.lapce_command;
    let workbench_command = window_tab_data.common.workbench_command;
    let window_command = window_tab_data.common.window_common.window_command;
    let num_window_tabs = window_tab_data.common.window_common.num_window_tabs;
    let window_maximized = window_tab_data.common.window_common.window_maximized;
    let title_height = window_tab_data.title_height;
    let config = window_tab_data.common.config;
    Stack::new()
        .children((
            left(lapce_command, workbench_command, config, num_window_tabs),
            middle(
                workspace,
                window_tab_data.main_split.clone(),
                workbench_command,
                diff_stat(window_tab_data.clone()),
                config,
            ),
            right(
                window_command,
                workbench_command,
                num_window_tabs,
                window_maximized,
                config,
            ),
        ))
        .on_event_stop(floem::event::listener::LayoutChanged, move |_, e| {
            let rect = e.new_box;
            let height = rect.height();
            if height != title_height.get_untracked() {
                title_height.set(height);
            }
        })
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .height(37.0)
                .items_center()
                .background(config.color(LapceColor::PANEL_BACKGROUND))
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
        })
        .debug_name("Title / Top Bar")
}

pub fn window_controls_view(
    window_command: Listener<WindowCommand>,
    is_title: bool,
    num_window_tabs: Memo<usize>,
    window_maximized: RwSignal<bool>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    Stack::new()
        .children((
            clickable_icon(
                || LapceIcons::WINDOW_MINIMIZE,
                || {
                    Window::current().set_minimized(true);
                },
                || false,
                || false,
                || "Minimize",
                config,
            )
            .style(|s| s.margin_right(16.0).margin_left(10.0)),
            clickable_icon(
                move || {
                    if window_maximized.get() {
                        LapceIcons::WINDOW_RESTORE
                    } else {
                        LapceIcons::WINDOW_MAXIMIZE
                    }
                },
                move || {
                    Window::current()
                        .set_maximized(!window_maximized.get_untracked());
                },
                || false,
                || false,
                || "Maximize",
                config,
            )
            .style(|s| s.margin_right(16.0)),
            clickable_icon(
                || LapceIcons::WINDOW_CLOSE,
                move || {
                    window_command.send(WindowCommand::CloseWindow);
                },
                || false,
                || false,
                || "Close Window",
                config,
            )
            .style(|s| s.margin_right(6.0)),
        ))
        .style(move |s| {
            s.apply_if(
                cfg!(target_os = "macos")
                    || !config.get_untracked().core.custom_titlebar
                    || (is_title && num_window_tabs.get() > 1),
                |s| s.hide(),
            )
        })
}

pub fn window_menu(
    lapce_command: Listener<LapceCommand>,
    workbench_command: Listener<LapceWorkbenchCommand>,
) -> Menu {
    Menu::new()
        .submenu("Aigent", |s| {
            let mut menu = s
                .item("About Aigent", |i| {
                    i.action(move || {
                        workbench_command.send(LapceWorkbenchCommand::ShowAbout)
                    })
                })
                .separator()
                .submenu("Settings...", |s| {
                    s.item("Open Settings", |i| {
                        i.action(move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::OpenSettings);
                        })
                    })
                    .item("Open Keyboard Shortcuts", |i| {
                        i.action(move || {
                            workbench_command
                                .send(LapceWorkbenchCommand::OpenKeyboardShortcuts);
                        })
                    })
                })
                .separator()
                .item("Quit Aigent", |i| {
                    i.action(move || {
                        workbench_command.send(LapceWorkbenchCommand::Quit);
                    })
                });
            if cfg!(target_os = "macos") {
                menu = menu
                    .separator()
                    .item("Hide Aigent", |i| i)
                    .item("Hide Others", |i| i)
                    .item("Show All", |i| i)
            }
            menu
        })
        .separator()
        .submenu("File", |s| {
            s.item("New File", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::NewFile);
                })
            })
            .separator()
            .item("Open", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::OpenFile);
                })
            })
            .item("Open Folder", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::OpenFolder);
                })
            })
            .separator()
            .item("Save", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Focus(FocusCommand::Save),
                        data: None,
                    });
                })
            })
            .item("Save All", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::SaveAll);
                })
            })
            .separator()
            .item("Close Folder", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::CloseFolder);
                })
            })
            .item("Close Window", |i| {
                i.action(move || {
                    workbench_command.send(LapceWorkbenchCommand::CloseWindow);
                })
            })
        })
        .submenu("Edit", |s| {
            s.item("Cut", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Edit(EditCommand::ClipboardCut),
                        data: None,
                    });
                })
            })
            .item("Copy", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Edit(EditCommand::ClipboardCopy),
                        data: None,
                    });
                })
            })
            .item("Paste", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Edit(EditCommand::ClipboardPaste),
                        data: None,
                    });
                })
            })
            .separator()
            .item("Undo", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Edit(EditCommand::Undo),
                        data: None,
                    });
                })
            })
            .item("Redo", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Edit(EditCommand::Redo),
                        data: None,
                    });
                })
            })
            .separator()
            .item("Find", |i| {
                i.action(move || {
                    lapce_command.send(LapceCommand {
                        kind: CommandKind::Focus(FocusCommand::Search),
                        data: None,
                    });
                })
            })
        })
}

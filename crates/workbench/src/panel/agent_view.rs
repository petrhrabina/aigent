//! The Agent panel's view: `agent_ui`'s panel with what the app gives it, which is its theme,
//! the editor of the message, the Markdown of the messages, and what its buttons open and copy.

use std::{
    collections::HashSet,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use agent_ui::{
    AgentPanelConfig, AgentPanelData, AgentTheme, FileEdit, InputHandle,
    MarkdownArgs, MarkdownRenderer, MessageKind, ThemeFn,
};
use app_types::{
    editor_location::{EditorLocation, EditorPosition},
    focus::{DragContent, Focus},
};
use command::InternalCommand;

use editor::{
    EditorData, first_line::keep_first_line, text_input::TextInputBuilder,
    view::editor_view,
};
use floem::{
    IntoView, ParentView, View,
    accesskit::Role,
    event::{EventPropagation, listener},
    kurbo::{Rect, Vec2},
    peniko::Color,
    prelude::SignalTrack,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    style::{CursorStyle, Style},
    views::{
        Decorators, Empty, Label, Scroll, Stack,
        editor::{
            text::SystemClipboard,
            view::{LineRegion, cursor_caret},
        },
    },
};
use language::{
    buffer::rope_text::RopeText, language::LapceLanguage, register::Clipboard,
};
use markdown_view::{MarkdownCallbacks, MarkdownTheme, markdown_snippet};
use settings::{LapceConfig, color::LapceColor};
use ui::{
    focus_target::{FocusTarget, focus_target_view, page_focus_scope},
    pointer::{capture_pointer, offset_state},
    viewport::OnViewport,
};

use super::{columns::AgentPlace, data::PanelData};
use crate::{
    agent::{AgentData, replace_text, set_text, text_of},
    agent_input::file_with_line,
    main_split::MainSplitData,
    markdown_host::{
        RemoteImages, highlight, highlight_code, is_remote_image, local_image,
    },
    window_tab::WindowTabData,
};

/// The space between the message's text and the edge of its box.
const INPUT_PADDING: (f64, f64) = (8.0, 6.0);
/// The height of the message's box.
const INPUT_HEIGHT: f32 = 84.0;

/// The agent's column, between the left panels and the centre. It is as wide as
/// [`Columns`](super::columns::Columns) says, or has the centre's place.
pub fn agent_column(window_tab_data: Rc<WindowTabData>) -> impl View {
    let panel = window_tab_data.panel.clone();
    let config = window_tab_data.common.config;
    let current_width = RwSignal::new(0.0);
    let content = focus_target_view(
        agent_panel(&window_tab_data),
        window_tab_data.common.focus_targets,
        FocusTarget::Agent,
        Role::Group,
        || "Agent".to_string(),
    )
    // Tab goes through the column and not on to what is beside it.
    .style(|s| page_focus_scope(s.size_full()));
    Stack::new()
        .children((content, resize_handle(panel.clone(), current_width, config)))
        .on_event_stop(listener::LayoutChanged, move |_, e| {
            let width = e.new_box.size().width;
            if width != current_width.get_untracked() {
                current_width.set(width);
            }
        })
        .style(move |s| {
            let config = config.get();
            let s = s
                .height_full()
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::AGENT_PANEL_BACKGROUND))
                .color(config.color(LapceColor::PANEL_FOREGROUND));
            match panel.columns.get().agent {
                AgentPlace::Hidden => s.hide(),
                AgentPlace::Column(width) => {
                    s.width(width as f32).flex_shrink(0.0f32).border_right(1.0)
                }
                AgentPlace::Centre => {
                    s.flex_grow(1.0f32).flex_basis(0.0).min_width(0.0)
                }
            }
        })
        .debug_name("Agent Column")
}

/// The right edge of the column, which is dragged to resize it.
fn resize_handle(
    panel: PanelData,
    current_width: RwSignal<f64>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let columns = panel.columns;
    let drag_start: RwSignal<Option<f64>> = RwSignal::new(None);
    Empty::new()
        .on_event_stop(listener::PointerDown, move |cx, event| {
            capture_pointer(cx, event);
            drag_start.set(Some(event.state.logical_point().x));
        })
        .on_event_stop(listener::PointerMove, move |_, event| {
            if let Some(start) = drag_start.get_untracked() {
                // The points are in the handle, which moves with the edge.
                let moved = event.current.logical_point().x - start;
                panel.resize_agent(current_width.get_untracked() + moved);
            }
        })
        .on_event_stop(listener::PointerUp, move |_, _| {
            drag_start.set(None);
        })
        .style(move |s| {
            let caret = config.get().color(LapceColor::EDITOR_CARET);
            let marked = move |s: Style| {
                s.background(caret)
                    .cursor(CursorStyle::ColResize)
                    .z_index(2)
            };
            s.absolute()
                .width(4.0)
                .height_full()
                .margin_left(current_width.get() as f32 - 2.0)
                .apply_if(drag_start.get().is_some(), marked)
                .hover(marked)
                // There is no edge to drag in the centre's place.
                .apply_if(
                    !matches!(columns.get().agent, AgentPlace::Column(_)),
                    |s| s.hide(),
                )
        })
        .debug_name("Agent Column Edge")
}

/// The Agent panel of a window tab. The column is shown from the start, so the agent, which
/// costs memory and may cost money, is started only when the user turns to it: when the message
/// gets the focus, which writing and sending one needs.
fn agent_panel(window_tab_data: &WindowTabData) -> impl View + use<> {
    let agent = window_tab_data.agent.clone();
    let common = window_tab_data.common.clone();
    let config = common.config;
    let focus = common.focus;
    let internal_command = common.internal_command;
    let workspace = common.workspace.path.clone();

    {
        let panel = agent.panel.clone();
        Effect::new(move |_| {
            // Another thread may be shown while the message has the focus.
            panel.active.track();
            // Not while they pick another one: a new thread would start an agent for nothing.
            if focus.get() == Focus::Agent && !panel.is_leaving() {
                panel.focused();
            }
        });
        let shown = agent.panel.shown;
        let columns = window_tab_data.panel.columns;
        let in_front = window_tab_data.in_front;
        Effect::new(move |_| {
            let is_shown =
                in_front.get() && columns.get().agent != AgentPlace::Hidden;
            if shown.get_untracked() != is_shown {
                shown.set(is_shown);
            }
        });
    }

    let theme = Memo::new(move |_| Rc::new(agent_theme(&config.get())));
    let theme: ThemeFn = Rc::new(move || theme.get());

    let open = move |path: &Path, line: Option<u32>| {
        let path = in_workspace(workspace.as_deref(), path);
        // The agent counts lines from one.
        let position =
            line.map(|line| EditorPosition::Line(line.saturating_sub(1) as usize));
        internal_command.send(InternalCommand::JumpToLocation {
            location: EditorLocation {
                path,
                position,
                scroll_offset: None,
                ignore_unconfirmed: false,
                same_editor_tab: false,
            },
        });
    };

    let folder = common.workspace.path.clone();
    let main_split = window_tab_data.main_split.clone();
    let app_config = config;
    let config = AgentPanelConfig {
        theme,
        input: Some(input(&agent, &agent.editor, message_editor)),
        title_input: Some(input(&agent, &agent.title_editor, title_editor)),
        render_markdown: markdown_renderer(
            config,
            window_tab_data.main_split.clone(),
            agent.panel.clone(),
        ),
        open_path: Rc::new(open),
        open_diff: Rc::new(move |edit| {
            let path = in_workspace(folder.as_deref(), &edit.path);
            main_split.open_agent_edit(FileEdit {
                path,
                ..edit.clone()
            });
        }),
        highlight: Rc::new(move |path, code| {
            let language = LapceLanguage::from_path(path);
            app_config
                .with(|config| highlight(config, language, code))
                .unwrap_or_default()
        }),
        copy: Rc::new(|text| {
            let mut clipboard = SystemClipboard::new();
            clipboard.put_string(text);
        }),
    };

    agent.mark_mentions();
    let app_config = common.config;
    let is_dropping = RwSignal::new(false);
    let dragging = common.dragging;
    let dragged = move || match dragging.get_untracked() {
        Some(DragContent::Path(path)) => Some(path),
        _ => None,
    };
    let dropped = agent.clone();
    let dropped_path = agent.clone();
    // In a box of its own: the panel's place takes the name of the box, and the panel's views
    // keep theirs.
    Stack::new()
        .children(agent_ui::agent_panel(agent.panel.clone(), config).into_any())
        .on_event_cont(listener::PointerDown, move |_, _| {
            if focus.get_untracked() != Focus::Agent {
                focus.set(Focus::Agent);
            }
        })
        .on_event_cont(listener::FileDragEnter, move |_, _| is_dropping.set(true))
        .on_event_cont(listener::FileDragLeave, move |_, _| is_dropping.set(false))
        .on_event_stop(listener::FileDragDrop, move |_, files| {
            is_dropping.set(false);
            dropped.add_files(&files.paths);
        })
        .on_event_cont(listener::DragTargetEnter, move |_, _| {
            is_dropping.set(dragged().is_some())
        })
        .on_event_cont(listener::DragTargetLeave, move |_, _| {
            is_dropping.set(false)
        })
        .on_event(listener::DragTargetDrop, move |_, _| {
            is_dropping.set(false);
            match dragged() {
                Some(path) => {
                    dropped_path.add_files(&[path]);
                    EventPropagation::Stop
                }
                None => EventPropagation::Continue,
            }
        })
        .style(move |s| {
            let config = app_config.get();
            // The border is there always, so that nothing moves when it shows.
            let edge = if is_dropping.get() {
                config.color(LapceColor::EDITOR_CARET)
            } else {
                Color::TRANSPARENT
            };
            s.size_full().border(1.0).border_color(edge)
        })
        .debug_name("Agent Panel")
}

/// `path` as the agent names it: one that is not absolute is in the workspace's folder.
fn in_workspace(workspace: Option<&Path>, path: &Path) -> PathBuf {
    match workspace {
        Some(workspace) if path.is_relative() => workspace.join(path),
        _ => path.to_path_buf(),
    }
}

/// The panel's colours and fonts, from the app's.
fn agent_theme(config: &LapceConfig) -> AgentTheme {
    let color = |name: &str| config.color(name);
    let family = |family: &str| {
        let family = family.trim();
        (!family.is_empty()).then(|| family.to_string())
    };
    let font_size = config.ui.font_size() as f32;
    AgentTheme {
        panel_background: color(LapceColor::AGENT_PANEL_BACKGROUND),
        message_foreground: color(LapceColor::AGENT_MESSAGE_FOREGROUND),
        user_message_foreground: color(LapceColor::AGENT_USER_MESSAGE_FOREGROUND),
        user_message_background: color(LapceColor::AGENT_USER_MESSAGE_BACKGROUND),
        user_message_border: color(LapceColor::AGENT_USER_MESSAGE_BORDER),
        text: color(LapceColor::PANEL_FOREGROUND),
        dim_text: color(LapceColor::EDITOR_DIM),
        border: color(LapceColor::LAPCE_BORDER),
        accent: color(LapceColor::EDITOR_LINK),
        error: color(LapceColor::LAPCE_ERROR),
        warning: color(LapceColor::LAPCE_WARN),
        success: color(LapceColor::SOURCE_CONTROL_ADDED),
        tool_card_background: color(LapceColor::PANEL_BACKGROUND),
        code_background: color(LapceColor::EDITOR_BACKGROUND),
        input_background: color(LapceColor::EDITOR_BACKGROUND),
        button_background: color(LapceColor::PANEL_CURRENT_BACKGROUND),
        button_foreground: color(LapceColor::PANEL_FOREGROUND),
        primary_button_background: color(
            LapceColor::LAPCE_BUTTON_PRIMARY_BACKGROUND,
        ),
        primary_button_foreground: color(
            LapceColor::LAPCE_BUTTON_PRIMARY_FOREGROUND,
        ),
        hover_background: color(LapceColor::PANEL_HOVERED_BACKGROUND),
        active_background: color(LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND),
        font_family: family(&config.ui.font_family),
        mono_font_family: family(&config.editor.font_family),
        font_size,
        small_font_size: (font_size - 1.0).max(6.0),
    }
}

/// The look of a message's Markdown: the app's colours and fonts, with `text` as the colour of
/// its prose.
fn markdown_theme(config: &LapceConfig, text: Color) -> MarkdownTheme {
    let color = |name: &str| config.color(name);
    let background = color(LapceColor::AGENT_PANEL_BACKGROUND);
    let bright = |color: Color| {
        let color = color.to_rgba8();
        u32::from(color.r) + u32::from(color.g) + u32::from(color.b)
    };
    let dark = bright(background) < bright(text);
    let base = if dark {
        MarkdownTheme::dark()
    } else {
        MarkdownTheme::light()
    };
    let border = color(LapceColor::LAPCE_BORDER);
    let dim = color(LapceColor::EDITOR_DIM);
    let monospace = config.editor.font_family.trim();
    MarkdownTheme {
        dark,
        background,
        text,
        dim_text: dim,
        heading: color(LapceColor::PANEL_FOREGROUND),
        link: color(LapceColor::EDITOR_LINK),
        code_text: color(LapceColor::EDITOR_FOREGROUND),
        code_block_background: color(LapceColor::EDITOR_BACKGROUND),
        blockquote_bar: border,
        blockquote_text: color(LapceColor::MARKDOWN_BLOCKQUOTE),
        table_border: border,
        table_header_background: color(LapceColor::PANEL_BACKGROUND),
        rule: border,
        selection: color(LapceColor::EDITOR_SELECTION),
        error: color(LapceColor::LAPCE_ERROR),
        prose_font_family: config.ui.font_family.trim().to_string(),
        monospace_font_family: if monospace.is_empty() {
            base.monospace_font_family.clone()
        } else {
            monospace.to_string()
        },
        font_size: config.ui.font_size() as f32,
        // A message is in a narrow column of the panel, with the panel's own padding.
        block_spacing: 8.0,
        list_indent: 20.0,
        box_padding: 8.0,
        document_padding: 0.0,
        max_content_width: None,
        ..base
    }
}

/// Renders the messages with `markdown_view`, in the app's colours.
fn markdown_renderer(
    config: ReadSignal<Arc<LapceConfig>>,
    main_split: MainSplitData,
    panel: AgentPanelData,
) -> MarkdownRenderer {
    // The address of a picture can carry out what the agent has read, and an answer can be made
    // to have such a one. So nothing is fetched before the user says so.
    let wanted = RwSignal::new(HashSet::<String>::new());
    let remote = RemoteImages::new(Scope::current());
    Rc::new(move |args: MarkdownArgs| {
        let MarkdownArgs { text, kind, .. } = args;
        let main_split = main_split.clone();
        let panel = panel.clone();
        let callbacks = MarkdownCallbacks::new()
            .on_link(move |target, link| {
                let target = file_with_line(&target, &link.destination);
                main_split.follow_message_link(&target);
            })
            .highlight_code(move |language, code| {
                config.with(|config| highlight_code(config, language, code))
            })
            .load_image({
                let (panel, remote) = (panel.clone(), remote.clone());
                move |destination| {
                    if is_remote_image(destination) {
                        let is_wanted =
                            wanted.with(|wanted| wanted.contains(destination));
                        return is_wanted.then(|| remote.load(destination))?;
                    }
                    let thread = panel.active.get_untracked();
                    local_image(destination, |path| {
                        thread.file_named(Path::new(path))
                    })
                }
            })
            .offer_image(move |destination| {
                let is_wanted =
                    || wanted.with(|wanted| wanted.contains(destination));
                if !is_remote_image(destination) || is_wanted() {
                    return None;
                }
                let url = destination.to_string();
                Some(Rc::new(move || {
                    wanted.update(|wanted| {
                        wanted.insert(url.clone());
                    });
                }))
            })
            .copy_text(|text| {
                let mut clipboard = SystemClipboard::new();
                clipboard.put_string(text);
            });
        markdown_snippet(
            move || text.get(),
            move || {
                let config = config.get();
                let foreground = match kind {
                    MessageKind::User => LapceColor::AGENT_USER_MESSAGE_FOREGROUND,
                    MessageKind::Assistant | MessageKind::Tool => {
                        LapceColor::AGENT_MESSAGE_FOREGROUND
                    }
                    MessageKind::Thought => LapceColor::EDITOR_DIM,
                };
                markdown_theme(&config, config.color(foreground))
            },
            callbacks,
        )
        .into_view()
        .style(|s| s.width_full().min_width(0.0))
        .into_any()
    })
}

/// One of the app's editors as the panel takes an input, as the commit message of the Source
/// Control panel is. `build` makes its view.
fn input<V: View + 'static>(
    agent: &AgentData,
    editor: &EditorData,
    build: impl Fn(&AgentData) -> V + 'static,
) -> InputHandle {
    let text = {
        let editor = editor.clone();
        Rc::new(move || text_of(&editor))
    };
    let set = {
        let editor = editor.clone();
        Rc::new(move |text: &str| set_text(&editor, text))
    };
    let caret = {
        let editor = editor.clone();
        Rc::new(move || editor.cursor().with(|cursor| cursor.offset()))
    };
    let replace = {
        let editor = editor.clone();
        Rc::new(move |range: Range<usize>, text: &str| {
            replace_text(&editor, range, text)
        })
    };
    let focus = agent.common.focus;
    let agent = agent.clone();
    InputHandle {
        view: Rc::new(move || build(&agent).into_any()),
        text,
        set,
        caret,
        replace,
        focus: Rc::new(move || {
            if focus.get_untracked() != Focus::Agent {
                focus.set(Focus::Agent);
            }
        }),
    }
}

/// The input of another title of a thread. The window sends it the keys, as to the message.
fn title_editor(agent: &AgentData) -> impl View + use<> {
    let focus = agent.common.focus;
    TextInputBuilder::new()
        .routed()
        .is_focused(move || focus.get() == Focus::Agent)
        .build_editor(agent.title_editor.clone())
        .semantics(|node| node.set_label("Thread title"))
        .style(|s| s.width_full())
}

/// The editor of the message in a box of a fixed height that scrolls.
fn message_editor(agent: &AgentData) -> impl View + use<> {
    let config = agent.common.config;
    let focus = agent.common.focus;
    let editor = agent.editor.clone();
    let doc = editor.doc_signal();
    let cursor = editor.cursor();
    let viewport = editor.viewport();
    let window_origin = editor.window_origin();
    let scroll_to = editor.scroll_to();
    let editor = RwSignal::new(editor);
    let is_active = move |tracked| {
        let focus = if tracked {
            focus.get()
        } else {
            focus.get_untracked()
        };
        focus == Focus::Agent
    };
    let is_empty = Memo::new(move |_| {
        let doc = doc.get();
        doc.buffer.with(|b| b.len() == 0)
    });
    let debug_breakline = Memo::new(move |_| None);
    let padding = Vec2::new(INPUT_PADDING.0, INPUT_PADDING.1);

    let scroll = Scroll::new({
        let message =
            editor_view(editor.get_untracked(), debug_breakline, is_active)
                .style(|s| s.flex_grow(1.0).keyboard_navigable())
                .semantics(|node| node.set_label("Message the agent"));
        editor
            .get_untracked()
            .editor
            .editor_view_id
            .set(Some(message.id()));
        keep_first_line(editor);
        let hint = "Message the agent";
        Stack::new()
            .children((
                message,
                Label::new(hint).style(move |s| {
                    let config = config.get();
                    s.absolute()
                        .items_center()
                        .height(config.editor.line_height() as f32)
                        .color(config.color(LapceColor::EDITOR_DIM))
                        .apply_if(!is_empty.get(), |s| s.hide())
                        .selectable(false)
                }),
            ))
            .style(move |s| {
                s.absolute()
                    .min_size_full()
                    .padding_horiz(INPUT_PADDING.0)
                    .padding_vert(INPUT_PADDING.1)
                    .hover(|s| s.cursor(CursorStyle::Text))
            })
            .on_event_cont(listener::PointerDown, move |cx, event| {
                let mut pointer_event = event.clone();
                offset_state(&mut pointer_event.state, padding);
                capture_pointer(cx, event);
                editor.get_untracked().pointer_down(&pointer_event);
            })
            .on_event_stop(listener::PointerMove, move |_, event| {
                let mut pointer_event = event.clone();
                offset_state(&mut pointer_event.current, padding);
                editor.get_untracked().pointer_move(&pointer_event);
            })
            .on_event_stop(listener::PointerUp, move |_, event| {
                let mut pointer_event = event.clone();
                offset_state(&mut pointer_event.state, padding);
                editor.get_untracked().pointer_up(&pointer_event);
            })
    })
    .on_event_stop(listener::VisualChanged, move |_, e| {
        let pos = e.visual_window_origin();
        window_origin.set(pos + INPUT_PADDING);
    })
    .on_viewport(move |rect| {
        // Text is wrapped at its width, and has room on both sides.
        let x1 = rect.x1 - 2.0 * INPUT_PADDING.0;
        viewport.set(Rect { x1, ..rect });
        editor.with_untracked(EditorData::note_first_line);
    })
    .scroll_to(move || scroll_to.get().map(|to| to.to_point()))
    .ensure_visible(move || {
        let cursor = cursor.get();
        let offset = cursor.offset();
        let e_data = editor.get_untracked();
        e_data.doc_signal().track();
        e_data.kind.track();
        e_data.show_caret.track();
        let height = viewport.with_untracked(|viewport| viewport.height());
        e_data.lay_out_from_first_line(height);
        let LineRegion { x, width, rvline } = cursor_caret(
            &e_data.editor,
            offset,
            !cursor.is_insert(),
            cursor.affinity(),
        );
        let config = config.get_untracked();
        let line_height = config.editor.line_height();
        let vline = e_data.editor.vline_of_rvline(rvline);
        Rect::from_origin_size(
            (x, (vline.get() * line_height) as f64),
            (width, line_height as f64),
        )
        .inflate(30.0, 10.0)
    })
    .style(|s| s.absolute().size_full());

    Stack::new()
        .children(scroll)
        .style(|s| s.width_full().height(INPUT_HEIGHT))
        .debug_name("Agent Message")
}

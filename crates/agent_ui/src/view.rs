//! The floem views of the agent panel.
//!
//! # Accessible names
//!
//! UI tests find the panel's parts through the accessibility tree:
//!
//! | Node | Role | Name |
//! |---|---|---|
//! | whole panel | `Group` | `Agent Panel` |
//! | state of the agent | `Label` (value) | `Not started`, `Starting…`, `Ready`, `Working…`, `Stopping…`, `Failed`, `Stopped`, `Exited` |
//! | context usage | `Label` (value) | for example `12k / 200k (6%)` |
//! | buttons | `Button` | `New Thread`, `Send`, `Stop`, `Start`, `Retry`, `Restart`, `Jump to Latest`, `Copy Message` |
//! | transcript | `ScrollView` | `Transcript` |
//! | entries | `Group` | `User message`, `Agent message`, `Thought`, `Plan`, `Error`, `Turn ended: <reason>` |
//! | tool call card | `Group` | `<title> (<status>)`, for example `Run tests (completed)` |
//! | tool call header (toggles the details) | `Button` | `<title>` |
//! | file location / diff in a tool call | `Button` | `Open <path>` / `Open diff <path>` |
//! | permission option | `Button` | the option's name, for example `Allow` |
//! | answered permission | `Label` (value) | `Allowed: <name>`, `Rejected: <name>`, `Permission request cancelled` |

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
};

use acp::{
    PermissionOption, PermissionOptionKind, PlanEntry, PlanEntryPriority,
    PlanEntryStatus, StopReason, ToolCall, ToolCallContent, ToolCallStatus,
    UsageUpdate,
};
use floem::{
    AnyView, Clipboard, IntoView, ParentView,
    accesskit::Role,
    event::listener,
    kurbo::Point,
    peniko::Color,
    prelude::{KeyEvent, KeyboardEvent},
    reactive::{ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{CursorStyle, Style},
    ui_events::keyboard::{Key, NamedKey},
    views::{Button, Decorators, Empty, Label, Scroll, Stack},
};

use crate::{
    input::{InputHandle, default_input},
    model::{
        AgentPanelData, ConnectionState, Entry, EntryKind, PermissionRequest,
        PermissionState, StreamedText, ThoughtEntry, ToolCallEntry, TurnState,
    },
    theme::{AgentTheme, ThemeFn},
};

/// Which message a Markdown renderer is asked to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// A message of the user.
    User,
    /// A message of the agent.
    Assistant,
    /// Reasoning of the agent.
    Thought,
}

/// What a Markdown renderer gets.
#[derive(Clone)]
pub struct MarkdownArgs {
    /// The Markdown source. It grows while the message is streamed; the
    /// returned view has to follow it.
    pub text: ReadSignal<String>,
    /// Whose message it is.
    pub kind: MessageKind,
    /// The panel's theme.
    pub theme: ThemeFn,
}

/// Renders the text of a message. See [`plain_text_renderer`].
pub type MarkdownRenderer = Rc<dyn Fn(MarkdownArgs) -> AnyView>;

/// Called when a file location of a tool call is clicked: path and line.
pub type OpenPath = Rc<dyn Fn(&Path, Option<u32>)>;

/// Called when a diff of a tool call is clicked: path, old text (`None`
/// for a new file) and new text.
pub type OpenDiff = Rc<dyn Fn(&Path, Option<&str>, &str)>;

/// Called to put text on the clipboard.
pub type CopyText = Rc<dyn Fn(&str)>;

/// What the host injects into the panel view.
#[derive(Clone)]
pub struct AgentPanelConfig {
    /// Colours and fonts.
    pub theme: ThemeFn,
    /// The message input; `None` builds [`default_input`].
    pub input: Option<InputHandle>,
    /// Renderer of message text.
    pub render_markdown: MarkdownRenderer,
    /// Opens a file at a line.
    pub open_path: OpenPath,
    /// Opens a diff view.
    pub open_diff: OpenDiff,
    /// Copies text to the clipboard.
    pub copy: CopyText,
}

impl Default for AgentPanelConfig {
    /// The dark theme, the default input, plain text instead of Markdown,
    /// the system clipboard, and `open_*` callbacks that only log.
    fn default() -> Self {
        Self {
            theme: AgentTheme::dark().into_fn(),
            input: None,
            render_markdown: plain_text_renderer(),
            open_path: Rc::new(|path, line| {
                tracing::debug!(
                    "agent_ui: no open_path callback for {} line {line:?}",
                    path.display()
                );
            }),
            open_diff: Rc::new(|path, _, _| {
                tracing::debug!(
                    "agent_ui: no open_diff callback for {}",
                    path.display()
                );
            }),
            copy: Rc::new(|text| {
                if let Err(err) = Clipboard::set_contents(text.to_string()) {
                    tracing::warn!(
                        "agent_ui: could not copy to the clipboard: {err:?}"
                    );
                }
            }),
        }
    }
}

/// The default "Markdown" renderer: the source as plain, wrapped,
/// selectable text.
pub(crate) fn plain_text_renderer() -> MarkdownRenderer {
    Rc::new(|args: MarkdownArgs| {
        let MarkdownArgs { text, kind, theme } = args;
        Label::new(move || text.get())
            .style(move |s| {
                let theme = theme();
                let color = match kind {
                    MessageKind::User => theme.user_message_foreground,
                    MessageKind::Assistant => theme.message_foreground,
                    MessageKind::Thought => theme.dim_text,
                };
                s.color(color).text_wrap().min_width(0.0).max_width_full()
            })
            .into_any()
    })
}

/// Everything the entry views share.
#[derive(Clone)]
struct Cx {
    data: AgentPanelData,
    theme: ThemeFn,
    render_markdown: MarkdownRenderer,
    open_path: OpenPath,
    open_diff: OpenDiff,
    copy: CopyText,
}

/// Builds the agent panel for `data`.
///
/// The view fills its parent. It installs the input of `config` (or the
/// default input) in `data`, so [`AgentPanelData::submit`] works afterwards.
pub fn agent_panel(data: AgentPanelData, config: AgentPanelConfig) -> impl IntoView {
    let AgentPanelConfig {
        theme,
        input,
        render_markdown,
        open_path,
        open_diff,
        copy,
    } = config;
    let input = input.unwrap_or_else(|| default_input(&data, theme.clone()));
    data.set_input(input.clone());
    let cx = Cx {
        data: data.clone(),
        theme: theme.clone(),
        render_markdown,
        open_path,
        open_diff,
        copy,
    };

    let follow = data.scope().create_rw_signal(true);
    let to_bottom = data.scope().create_rw_signal(0u64);

    let keys = data.clone();
    Stack::vertical()
        .children((
            header(&cx),
            state_banner(&cx),
            transcript(&cx, follow, to_bottom),
            input_area(&cx, input, follow, to_bottom),
        ))
        .accessible_role(Role::Group)
        .accessible_label("Agent Panel")
        .on_event(listener::KeyDown, move |_, event: &KeyEvent| {
            let KeyEvent {
                event: KeyboardEvent { key, .. },
                ..
            } = event;
            if matches!(key, Key::Named(NamedKey::Escape)) && keys.on_escape() {
                floem::event::EventPropagation::Stop
            } else {
                floem::event::EventPropagation::Continue
            }
        })
        .style(move |s| {
            let theme = theme();
            s.flex_col()
                .size_full()
                .min_height(0.0)
                .min_width(0.0)
                .background(theme.panel_background)
                .color(theme.text)
                .font_size(theme.font_size)
                .apply_opt(theme.font_family.clone(), |s, family| {
                    s.font_family(family)
                })
        })
}

// -- small parts ---------------------------------------------------------------

/// A box around one child, for padding, borders and visibility.
fn wrap(child: impl IntoView + 'static) -> Stack {
    Stack::new().children(child.into_any())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ButtonKind {
    Plain,
    Primary,
    /// No background until hovered; for rows that act as buttons.
    Ghost,
}

fn button_style(
    s: Style,
    theme: &AgentTheme,
    kind: ButtonKind,
    disabled: bool,
) -> Style {
    let (background, foreground) = match kind {
        ButtonKind::Plain => {
            (Some(theme.button_background), theme.button_foreground)
        }
        ButtonKind::Primary => (
            Some(theme.primary_button_background),
            theme.primary_button_foreground,
        ),
        ButtonKind::Ghost => (None, theme.text),
    };
    let hover = theme.hover_background;
    let active = theme.active_background;
    let dim = theme.dim_text;
    let border = theme.border;
    let plain = theme.button_background;
    s.set_disabled(disabled)
        .padding_horiz(10.0)
        .padding_vert(4.0)
        .border_radius(6.0)
        .border(if kind == ButtonKind::Ghost { 0.0 } else { 1.0 })
        .border_color(border)
        .color(foreground)
        .selectable(false)
        .cursor(CursorStyle::Pointer)
        .apply_opt(background, |s, background| s.background(background))
        .apply_if(kind != ButtonKind::Primary, |s| {
            s.hover(|s| s.background(hover))
                .active(|s| s.background(active))
        })
        // Dim text is not readable on the primary colour.
        .disabled(|s| {
            s.color(dim)
                .cursor(CursorStyle::Default)
                .apply_if(kind == ButtonKind::Primary, |s| s.background(plain))
        })
}

/// A button with a fixed text that is also its accessible name.
fn text_button(
    name: &str,
    theme: &ThemeFn,
    kind: ButtonKind,
    disabled: impl Fn() -> bool + 'static,
    action: impl Fn() + 'static,
) -> Button {
    let theme = theme.clone();
    Button::new()
        .children(Label::new(name.to_string()))
        .accessible_label(name)
        .on_click(move |_| action())
        .style(move |s| button_style(s, &theme(), kind, disabled()))
}

fn dim_label(text: impl Into<String>, theme: &ThemeFn) -> Label {
    let theme = theme.clone();
    Label::new(text.into()).style(move |s| {
        let theme = theme();
        s.color(theme.dim_text)
            .font_size(theme.small_font_size)
            .text_wrap()
            .min_width(0.0)
    })
}

fn card_style(s: Style, theme: &AgentTheme) -> Style {
    s.flex_col()
        .width_full()
        .min_width(0.0)
        .padding(8.0)
        .gap(6.0)
        .border(1.0)
        .border_radius(6.0)
        .border_color(theme.border)
        .background(theme.tool_card_background)
}

fn code_block(text: String, theme: &ThemeFn) -> impl IntoView + use<> {
    let theme = theme.clone();
    Label::new(text).style(move |s| {
        let theme = theme();
        s.width_full()
            .min_width(0.0)
            .padding(6.0)
            .border_radius(4.0)
            .background(theme.code_background)
            .color(theme.text)
            .font_size(theme.small_font_size)
            .text_wrap()
            .apply_opt(theme.mono_font_family.clone(), |s, family| {
                s.font_family(family)
            })
    })
}

// -- header --------------------------------------------------------------------

/// The state of the agent as shown in the header.
fn status_text(
    connection: &ConnectionState,
    turn: TurnState,
    cancelling: bool,
) -> &'static str {
    match connection {
        ConnectionState::Idle => "Not started",
        ConnectionState::Starting => "Starting…",
        ConnectionState::Ready => match (turn, cancelling) {
            (TurnState::Running, true) => "Stopping…",
            (TurnState::Running, false) => "Working…",
            (TurnState::Idle, _) => "Ready",
        },
        ConnectionState::Failed { .. } => "Failed",
        ConnectionState::Exited { expected: true, .. } => "Stopped",
        ConnectionState::Exited {
            expected: false, ..
        } => "Exited",
    }
}

fn short_count(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{}k", tokens / 1_000)
    } else {
        tokens.to_string()
    }
}

/// Percentage of the context window in use, when the size is known.
fn usage_percent(usage: &UsageUpdate) -> Option<u64> {
    (usage.size > 0).then(|| usage.used.saturating_mul(100) / usage.size)
}

/// Compact text of the context usage, for example `12k / 200k (6%)`.
pub fn usage_text(usage: &UsageUpdate) -> String {
    match usage_percent(usage) {
        Some(percent) => format!(
            "{} / {} ({percent}%)",
            short_count(usage.used),
            short_count(usage.size)
        ),
        None => format!("{} tokens", short_count(usage.used)),
    }
}

fn header(cx: &Cx) -> impl IntoView + use<> {
    let data = cx.data.clone();
    let theme = cx.theme.clone();

    let name = {
        let data = data.clone();
        Label::new(move || {
            data.agent_name.get().unwrap_or_else(|| "Agent".to_string())
        })
        // In a narrow panel the name gives way, not the state or the button.
        .style(|s| {
            s.font_bold()
                .selectable(false)
                .min_width(0.0)
                .text_ellipsis()
        })
    };
    let status = {
        let data = data.clone();
        let theme = theme.clone();
        Label::new(move || {
            status_text(
                &data.connection.get(),
                data.turn.get(),
                data.cancelling.get(),
            )
        })
        .style(move |s| {
            let theme = theme();
            let color = match data.connection.get() {
                ConnectionState::Failed { .. }
                | ConnectionState::Exited {
                    expected: false, ..
                } => theme.error,
                ConnectionState::Ready if data.turn.get() == TurnState::Running => {
                    theme.accent
                }
                _ => theme.dim_text,
            };
            s.color(color)
                .font_size(theme.small_font_size)
                .selectable(false)
                .flex_shrink(0.0)
        })
    };
    let usage = {
        let usage = data.usage;
        let theme = theme.clone();
        Label::new(move || {
            usage
                .with(|usage| usage.as_ref().map(usage_text))
                .unwrap_or_default()
        })
        .style(move |s| {
            let theme = theme();
            let percent = usage.with(|usage| usage.as_ref().and_then(usage_percent));
            let color = match percent {
                Some(percent) if percent >= 100 => theme.error,
                Some(percent) if percent >= 80 => theme.warning,
                _ => theme.dim_text,
            };
            s.color(color)
                .font_size(theme.small_font_size)
                .selectable(false)
                .apply_if(usage.with(Option::is_none), |s| s.hide())
        })
    };
    let new_thread = {
        let enabled = data.clone();
        let action = data.clone();
        text_button(
            "New Thread",
            &theme,
            ButtonKind::Plain,
            move || enabled.connection.get() != ConnectionState::Ready,
            move || action.new_thread(),
        )
        .style(|s| s.flex_shrink(0.0))
    };

    Stack::horizontal()
        .children((
            name,
            status,
            Empty::new().style(|s| s.flex_grow(1.0)),
            usage,
            new_thread,
        ))
        .style(move |s| {
            let theme = theme();
            s.flex_row()
                .items_center()
                .width_full()
                .gap(8.0)
                .padding_horiz(10.0)
                .padding_vert(6.0)
                .border_bottom(1.0)
                .border_color(theme.border)
        })
}

// -- states without a conversation -----------------------------------------------

/// What the banner shows; `None` hides it.
#[derive(Clone, PartialEq)]
struct Banner {
    text: String,
    error: bool,
    /// Name of the button that starts the agent, if one is offered.
    button: Option<&'static str>,
}

fn banner_for(connection: &ConnectionState) -> Option<Banner> {
    match connection {
        ConnectionState::Idle => Some(Banner {
            text: "The agent is not running.".to_string(),
            error: false,
            button: Some("Start"),
        }),
        ConnectionState::Starting => Some(Banner {
            text: "Starting the agent…".to_string(),
            error: false,
            button: None,
        }),
        ConnectionState::Ready => None,
        ConnectionState::Failed { message } => Some(Banner {
            text: format!("The agent could not be started: {message}"),
            error: true,
            button: Some("Retry"),
        }),
        ConnectionState::Exited { expected: true, .. } => Some(Banner {
            text: "The agent was stopped.".to_string(),
            error: false,
            button: Some("Restart"),
        }),
        ConnectionState::Exited {
            expected: false,
            status,
        } => Some(Banner {
            text: match status {
                Some(status) => format!("The agent exited unexpectedly ({status})."),
                None => "The connection to the agent was lost.".to_string(),
            },
            error: true,
            button: Some("Restart"),
        }),
    }
}

fn state_banner(cx: &Cx) -> impl IntoView + use<> {
    let data = cx.data.clone();
    let theme = cx.theme.clone();
    let connection = data.connection;
    let build_theme = theme.clone();
    Stack::vertical()
        .children_from(
            move || connection.with(banner_for),
            move |banner| {
                let Some(banner) = banner else {
                    return Vec::new();
                };
                let theme = build_theme.clone();
                let error = banner.error;
                let mut views = vec![
                    Label::new(banner.text)
                        .style(move |s| {
                            let theme = theme();
                            s.color(if error { theme.error } else { theme.dim_text })
                                .text_wrap()
                                .min_width(0.0)
                        })
                        .into_any(),
                ];
                if let Some(name) = banner.button {
                    let data = data.clone();
                    views.push(
                        text_button(
                            name,
                            &build_theme,
                            ButtonKind::Primary,
                            || false,
                            move || data.start(),
                        )
                        .into_any(),
                    );
                }
                views
            },
        )
        .style(move |s| {
            let theme = theme();
            s.flex_col()
                .items_start()
                .width_full()
                .gap(8.0)
                .padding(10.0)
                .border_bottom(1.0)
                .border_color(theme.border)
                .apply_if(connection.get() == ConnectionState::Ready, |s| s.hide())
        })
}

// -- transcript ----------------------------------------------------------------

fn transcript(
    cx: &Cx,
    follow: RwSignal<bool>,
    to_bottom: RwSignal<u64>,
) -> impl IntoView + use<> {
    let data = cx.data.clone();
    let theme = cx.theme.clone();

    let entries = data.entries;
    let entry_cx = cx.clone();
    let list = Stack::vertical()
        .keyed_children(
            move || entries.get(),
            |entry| entry.id,
            move |entry| entry_view(entry, &entry_cx),
        )
        .style(|s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .gap(10.0)
                .padding(10.0)
        });
    // Height of the whole transcript, known after each layout.
    let content_height = Rc::new(Cell::new(0.0f64));
    let measured = content_height.clone();
    let list = list.on_event_cont(listener::LayoutChanged, move |_, change| {
        let height = change.new_box.height();
        let grew = height > measured.replace(height) + 0.5;
        if grew && follow.get_untracked() {
            // New content while following: stay at the end.
            to_bottom.update(|tick| *tick += 1);
        }
    });

    let last_top = Cell::new(0.0f64);
    let scroll = Scroll::new(list)
        .on_scroll(move |viewport| {
            let moved = (viewport.y0 - last_top.replace(viewport.y0)).abs() > 0.5;
            let at_end = viewport.y1 >= content_height.get() - 4.0;
            if at_end {
                follow.set(true);
            } else if moved {
                // The user moved away from the end.
                follow.set(false);
            } else if follow.get_untracked() {
                // The view itself got smaller: keep showing the end.
                to_bottom.update(|tick| *tick += 1);
            }
        })
        .scroll_to(move || {
            // The first run would scroll an empty list.
            (to_bottom.get() > 0).then(|| Point::new(0.0, 1.0e9))
        })
        .accessible_label("Transcript")
        .style(|s| s.absolute().inset(0.0).size_full());

    let empty_hint = {
        let data = data.clone();
        dim_label("Ask the agent something to begin.", &theme).style(move |s| {
            let shown = data.connection.get() == ConnectionState::Ready
                && data.entries.with(Vec::is_empty);
            s.absolute()
                .inset_left(10.0)
                .inset_top(10.0)
                .apply_if(!shown, |s| s.hide())
        })
    };

    let jump = text_button(
        "Jump to Latest",
        &theme,
        ButtonKind::Plain,
        || false,
        move || {
            follow.set(true);
            to_bottom.update(|tick| *tick += 1);
        },
    );
    let jump = wrap(jump).style(move |s| {
        s.absolute()
            .inset_right(16.0)
            .inset_bottom(8.0)
            .apply_if(follow.get(), |s| s.hide())
    });

    Stack::new()
        .children((scroll, empty_hint, jump))
        .style(|s| {
            s.width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(0.0)
        })
}

fn entry_view(entry: Entry, cx: &Cx) -> AnyView {
    match entry.kind {
        EntryKind::User(content) => user_message(content, cx).into_any(),
        EntryKind::Assistant(content) => assistant_message(content, cx).into_any(),
        EntryKind::Thought(thought) => thought_view(thought, cx).into_any(),
        EntryKind::ToolCall(tool) => tool_call_view(tool, cx).into_any(),
        EntryKind::Plan(plan) => plan_view(plan, cx).into_any(),
        EntryKind::TurnEnd(reason) => turn_end_view(&reason, cx).into_any(),
        EntryKind::Error(message) => error_view(message, cx).into_any(),
    }
}

fn markdown(text: RwSignal<String>, kind: MessageKind, cx: &Cx) -> AnyView {
    (cx.render_markdown)(MarkdownArgs {
        text: text.read_only(),
        kind,
        theme: cx.theme.clone(),
    })
}

fn user_message(content: StreamedText, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    wrap(markdown(content.text, MessageKind::User, cx))
        .accessible_role(Role::Group)
        .accessible_label("User message")
        .style(move |s| {
            let theme = theme();
            s.width_full()
                .min_width(0.0)
                .padding(8.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(theme.user_message_border)
                .background(theme.user_message_background)
                .color(theme.user_message_foreground)
        })
}

fn assistant_message(content: StreamedText, cx: &Cx) -> impl IntoView + use<> {
    let copy = cx.copy.clone();
    let text = content.text;
    let streaming = content.streaming;
    let copy_button = text_button(
        "Copy Message",
        &cx.theme,
        ButtonKind::Ghost,
        || false,
        move || text.with_untracked(|text| copy(text)),
    );
    let theme = cx.theme.clone();
    let copy_row = wrap(copy_button).style(move |s| {
        let theme = theme();
        s.font_size(theme.small_font_size)
            .apply_if(streaming.get(), |s| s.hide())
    });
    Stack::vertical()
        .children((markdown(text, MessageKind::Assistant, cx), copy_row))
        .accessible_role(Role::Group)
        .accessible_label("Agent message")
        .style(|s| {
            s.flex_col()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(2.0)
        })
}

fn thought_view(thought: ThoughtEntry, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let collapsed = thought.collapsed;
    let streaming = thought.content.streaming;

    let header_theme = theme.clone();
    let header = Button::new()
        .children(Label::new(move || {
            let arrow = if collapsed.get() { "▸" } else { "▾" };
            if streaming.get() {
                format!("{arrow} Thinking…")
            } else {
                format!("{arrow} Thought")
            }
        }))
        .semantics(move |node| {
            node.set_label("Thought");
            node.set_expanded(!collapsed.get());
        })
        .on_click(move |_| collapsed.update(|collapsed| *collapsed = !*collapsed))
        .style(move |s| {
            let theme = header_theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .padding_horiz(0.0)
                .padding_vert(0.0)
                .color(theme.dim_text)
                .font_size(theme.small_font_size)
        });

    let body_theme = theme.clone();
    let body = wrap(markdown(thought.content.text, MessageKind::Thought, cx)).style(
        move |s| {
            let theme = body_theme();
            s.width_full()
                .min_width(0.0)
                .padding_left(10.0)
                .border_left(2.0)
                .border_color(theme.border)
                .font_size(theme.small_font_size)
                .apply_if(collapsed.get(), |s| s.hide())
        },
    );

    Stack::vertical()
        .children((header, body))
        .accessible_role(Role::Group)
        .accessible_label("Thought")
        .style(|s| {
            s.flex_col()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(4.0)
        })
}

/// The status of a tool call as text, for names and tooltips.
fn status_name(status: &ToolCallStatus) -> &str {
    match status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::InProgress => "in progress",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
        ToolCallStatus::Other(other) => other,
    }
}

fn status_glyph(status: &ToolCallStatus) -> &'static str {
    match status {
        ToolCallStatus::Pending => "○",
        ToolCallStatus::InProgress => "◐",
        ToolCallStatus::Completed => "✓",
        ToolCallStatus::Failed => "✕",
        ToolCallStatus::Other(_) => "•",
    }
}

fn status_color(status: &ToolCallStatus, theme: &AgentTheme) -> Color {
    match status {
        ToolCallStatus::Pending | ToolCallStatus::Other(_) => theme.dim_text,
        ToolCallStatus::InProgress => theme.accent,
        ToolCallStatus::Completed => theme.success,
        ToolCallStatus::Failed => theme.error,
    }
}

/// The accessible name of a tool call card: `<title> (<status>)`.
pub(crate) fn tool_call_name(call: &ToolCall) -> String {
    format!("{} ({})", tool_title(call), status_name(&call.status))
}

fn tool_title(call: &ToolCall) -> &str {
    if call.title.is_empty() {
        "Tool call"
    } else {
        &call.title
    }
}

fn tool_call_view(tool: ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let call = tool.call;
    let expanded = tool.expanded;

    let glyph_theme = theme.clone();
    let glyph = Label::new(move || call.with(|call| status_glyph(&call.status)))
        .style(move |s| {
            let theme = glyph_theme();
            s.color(call.with(|call| status_color(&call.status, &theme)))
        });
    let kind_theme = theme.clone();
    let kind = Label::new(move || call.with(|call| call.kind.to_string())).style(
        move |s| {
            let theme = kind_theme();
            s.color(theme.dim_text).font_size(theme.small_font_size)
        },
    );
    let title = Label::new(move || call.with(|call| tool_title(call).to_string()))
        .style(|s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .text_ellipsis()
        });
    let arrow = Label::new(move || if expanded.get() { "▾" } else { "▸" });

    let header_theme = theme.clone();
    let header = Button::new()
        .children((glyph, kind, title, arrow))
        .semantics(move |node| {
            node.set_label(call.with(|call| tool_title(call).to_string()));
            node.set_expanded(expanded.get());
        })
        .on_click(move |_| expanded.update(|expanded| *expanded = !*expanded))
        .style(move |s| {
            button_style(s, &header_theme(), ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .padding_horiz(0.0)
                .padding_vert(0.0)
        });

    let details_cx = cx.clone();
    let details = Stack::vertical()
        .children_from(
            move || expanded.get().then(|| call.get()),
            move |call| match call {
                Some(call) => tool_details(&call, &details_cx),
                None => Vec::new(),
            },
        )
        .style(move |s| {
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .apply_if(!expanded.get(), |s| s.hide())
        });

    let permission = permission_view(&tool, cx);

    Stack::vertical()
        .children((header, details, permission))
        .semantics(move |node| {
            node.set_role(Role::Group);
            node.set_label(call.with(tool_call_name));
        })
        .style(move |s| card_style(s, &theme()))
}

fn tool_details(call: &ToolCall, cx: &Cx) -> Vec<AnyView> {
    let mut views = Vec::new();
    for location in &call.locations {
        let path: PathBuf = location.path.clone();
        let line = location.line;
        let text = match line {
            Some(line) => format!("{}:{line}", path.display()),
            None => path.display().to_string(),
        };
        let open_path = cx.open_path.clone();
        views.push(link_row(
            text,
            format!("Open {}", path.display()),
            &cx.theme,
            move || open_path(&path, line),
        ));
    }
    for content in &call.content {
        match content {
            ToolCallContent::Content(block) => {
                let text = match &block.content {
                    acp::ContentBlock::Text(text) => text.text.clone(),
                    acp::ContentBlock::ResourceLink(link) => link.uri.clone(),
                    acp::ContentBlock::Resource(resource) => resource
                        .resource
                        .text
                        .clone()
                        .unwrap_or_else(|| resource.resource.uri.clone()),
                    other => format!("[{}]", other.kind().unwrap_or("content")),
                };
                if !text.is_empty() {
                    views.push(code_block(text, &cx.theme).into_any());
                }
            }
            ToolCallContent::Diff(diff) => {
                let diff = diff.clone();
                let open_diff = cx.open_diff.clone();
                let what = if diff.old_text.is_some() {
                    "Diff"
                } else {
                    "New file"
                };
                views.push(link_row(
                    format!("{what}: {}", diff.path.display()),
                    format!("Open diff {}", diff.path.display()),
                    &cx.theme,
                    move || {
                        open_diff(
                            &diff.path,
                            diff.old_text.as_deref(),
                            &diff.new_text,
                        )
                    },
                ));
            }
            ToolCallContent::Terminal(terminal) => views.push(
                dim_label(format!("Terminal {}", terminal.terminal_id), &cx.theme)
                    .into_any(),
            ),
            ToolCallContent::Unknown(value) => {
                tracing::debug!(
                    "agent_ui: not showing unknown tool call content {:?}",
                    value.get(ToolCallContent::TAG)
                );
            }
        }
    }
    if call.content.is_empty()
        && let Some(input) = &call.raw_input
        && !input.is_null()
    {
        let mut text = match input {
            serde_json::Value::String(text) => text.clone(),
            // Without the line breaks if it cannot be written with them.
            other => serde_json::to_string_pretty(other)
                .unwrap_or_else(|_| other.to_string()),
        };
        const MAX_INPUT_CHARS: usize = 4000;
        if let Some((index, _)) = text.char_indices().nth(MAX_INPUT_CHARS) {
            text.truncate(index);
            text.push('…');
        }
        views.push(code_block(text, &cx.theme).into_any());
    }
    if views.is_empty() {
        views.push(dim_label("No details.", &cx.theme).into_any());
    }
    views
}

/// A one-line row that opens something when clicked.
fn link_row(
    text: String,
    name: String,
    theme: &ThemeFn,
    action: impl Fn() + 'static,
) -> AnyView {
    let theme = theme.clone();
    Button::new()
        .children(
            Label::new(text)
                .style(|s| s.min_width(0.0).max_width_full().text_ellipsis()),
        )
        .accessible_label(name)
        .on_click(move |_| action())
        .style(move |s| {
            let theme = theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .padding_horiz(4.0)
                .padding_vert(1.0)
                .max_width_full()
                .min_width(0.0)
                .color(theme.accent)
                .font_size(theme.small_font_size)
        })
        .into_any()
}

fn permission_view(tool: &ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let permission = tool.permission;
    let cx = cx.clone();
    Stack::horizontal()
        .children_from(
            move || permission.get(),
            move |request| match request {
                Some(request) => permission_parts(&request, &cx),
                None => Vec::new(),
            },
        )
        .style(move |s| {
            s.flex_row()
                .flex_wrap(floem::taffy::FlexWrap::Wrap)
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .apply_if(permission.with(Option::is_none), |s| s.hide())
        })
}

fn permission_parts(request: &PermissionRequest, cx: &Cx) -> Vec<AnyView> {
    let theme = cx.theme.clone();
    match &request.state {
        PermissionState::Pending => {
            let warning = theme.clone();
            let mut views = vec![
                Label::new("Permission required")
                    .style(move |s| {
                        let theme = warning();
                        s.color(theme.warning)
                            .font_size(theme.small_font_size)
                            .selectable(false)
                    })
                    .into_any(),
                Empty::new().style(|s| s.flex_grow(1.0)).into_any(),
            ];
            for option in &request.options {
                views.push(permission_button(request, option, cx));
            }
            views
        }
        PermissionState::Selected(_) => {
            let (text, allowed) = match request.selected_option() {
                Some(option) if option.kind.is_allow() => {
                    (format!("Allowed: {}", option.name), true)
                }
                Some(option) => (format!("Rejected: {}", option.name), false),
                None => ("Answered".to_string(), true),
            };
            vec![
                Label::new(text)
                    .style(move |s| {
                        let theme = theme();
                        s.color(if allowed { theme.success } else { theme.error })
                            .font_size(theme.small_font_size)
                    })
                    .into_any(),
            ]
        }
        PermissionState::Cancelled => {
            vec![dim_label("Permission request cancelled", &theme).into_any()]
        }
    }
}

fn permission_button(
    request: &PermissionRequest,
    option: &PermissionOption,
    cx: &Cx,
) -> AnyView {
    let data = cx.data.clone();
    let request_id = request.request_id;
    let option_id = option.option_id.clone();
    let kind = if option.kind == PermissionOptionKind::AllowOnce {
        ButtonKind::Primary
    } else {
        ButtonKind::Plain
    };
    let name = if option.name.is_empty() {
        option.option_id.to_string()
    } else {
        option.name.clone()
    };
    text_button(
        &name,
        &cx.theme,
        kind,
        || false,
        move || {
            data.respond_permission(request_id, option_id.clone());
        },
    )
    .into_any()
}

fn plan_view(plan: RwSignal<Vec<PlanEntry>>, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let row_theme = theme.clone();
    let title = Label::new("Plan").style(|s| s.font_bold().selectable(false));
    let rows = Stack::vertical()
        .children_from(
            move || plan.get(),
            move |entries| {
                entries
                    .into_iter()
                    .map(|entry| plan_row(entry, &row_theme))
                    .collect::<Vec<_>>()
            },
        )
        .style(|s| s.flex_col().width_full().min_width(0.0).gap(2.0));
    Stack::vertical()
        .children((title, rows))
        .accessible_role(Role::Group)
        .accessible_label("Plan")
        .style(move |s| card_style(s, &theme()))
}

fn plan_row(entry: PlanEntry, theme: &ThemeFn) -> AnyView {
    let glyph = match entry.status {
        PlanEntryStatus::Pending => "☐",
        PlanEntryStatus::InProgress => "◐",
        PlanEntryStatus::Completed => "☑",
        PlanEntryStatus::Other(_) => "•",
    };
    let priority = match &entry.priority {
        PlanEntryPriority::High => " (high)",
        PlanEntryPriority::Low => " (low)",
        PlanEntryPriority::Medium | PlanEntryPriority::Other(_) => "",
    };
    let status = entry.status.clone();
    let theme = theme.clone();
    Label::new(format!("{glyph} {}{priority}", entry.content))
        .style(move |s| {
            let theme = theme();
            let color = match status {
                PlanEntryStatus::Completed => theme.dim_text,
                PlanEntryStatus::InProgress => theme.accent,
                _ => theme.text,
            };
            s.color(color).text_wrap().min_width(0.0).max_width_full()
        })
        .into_any()
}

/// Text of the marker that ends a turn which did not end normally.
pub(crate) fn turn_end_text(reason: &StopReason) -> String {
    let reason = match reason {
        StopReason::EndTurn => "finished",
        StopReason::MaxTokens => "the token limit was reached",
        StopReason::MaxTurnRequests => "the request limit of the turn was reached",
        StopReason::Refusal => "the model refused to continue",
        StopReason::Cancelled => "cancelled",
        StopReason::Other(other) => other,
    };
    format!("Turn ended: {reason}")
}

fn turn_end_view(reason: &StopReason, cx: &Cx) -> impl IntoView + use<> {
    let text = turn_end_text(reason);
    let warn = !matches!(reason, StopReason::Cancelled | StopReason::EndTurn);
    let theme = cx.theme.clone();
    wrap(Label::new(text.clone()).style(move |s| {
        let theme = theme();
        s.color(if warn { theme.warning } else { theme.dim_text })
            .font_size(theme.small_font_size)
            .text_wrap()
            .min_width(0.0)
    }))
    .accessible_role(Role::Group)
    .accessible_label(text)
    .style(|s| s.width_full().min_width(0.0))
}

fn error_view(message: String, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let border = cx.theme.clone();
    wrap(Label::new(message).style(move |s| {
        s.color(theme().error)
            .text_wrap()
            .min_width(0.0)
            .max_width_full()
    }))
    .accessible_role(Role::Group)
    .accessible_label("Error")
    .style(move |s| {
        let theme = border();
        s.width_full()
            .min_width(0.0)
            .padding(8.0)
            .border(1.0)
            .border_radius(6.0)
            .border_color(theme.error)
    })
}

// -- input ---------------------------------------------------------------------

fn input_area(
    cx: &Cx,
    input: InputHandle,
    follow: RwSignal<bool>,
    to_bottom: RwSignal<u64>,
) -> impl IntoView + use<> {
    let data = cx.data.clone();
    let theme = cx.theme.clone();

    let box_theme = theme.clone();
    let input_view = wrap((input.view)()).style(move |s| {
        let theme = box_theme();
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .border(1.0)
            .border_radius(6.0)
            .border_color(theme.border)
            .background(theme.input_background)
    });

    let running = {
        let data = data.clone();
        move || data.turn.get() == TurnState::Running
    };

    let send = {
        let enabled = data.clone();
        let action = data.clone();
        let text = input.text.clone();
        text_button(
            "Send",
            &theme,
            ButtonKind::Primary,
            move || !enabled.can_send() || text().trim().is_empty(),
            move || {
                if action.submit() {
                    follow.set(true);
                    to_bottom.update(|tick| *tick += 1);
                }
            },
        )
    };
    let send = { wrap(send).style(move |s| s.apply_if(running(), |s| s.hide())) };

    let stop = {
        let enabled = data.clone();
        let action = data.clone();
        text_button(
            "Stop",
            &theme,
            ButtonKind::Plain,
            move || enabled.cancelling.get(),
            move || action.cancel(),
        )
    };
    let stop = wrap(stop).style(move |s| s.apply_if(!running(), |s| s.hide()));

    Stack::horizontal()
        .children((input_view, send, stop))
        .style(move |s| {
            let theme = theme();
            s.flex_row()
                .items_end()
                .width_full()
                .gap(8.0)
                .padding(10.0)
                .border_top(1.0)
                .border_color(theme.border)
        })
}

//! A tool call: one line that says what is done and how it went, and under it, when it is open,
//! what went in and came out.

use std::path::PathBuf;

use acp::{ToolCall, ToolCallContent, ToolCallStatus, ToolKind};
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    reactive::{Effect, Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    views::{Button, Decorators, Label, Stack},
};

use super::{
    context::{Cx, MessageKind},
    diff::{counts_view, diff_view},
    icons,
    output::output_view,
    parts::{
        ButtonKind, Does, button_style, card_style, chevron, code_block, dim_label,
        folds, icon, icon_button, link_row, spinner,
    },
    permission::permission_view,
    subagent::subagent_view,
};
use crate::{
    changes::{FileEdit, counts, edits_of},
    tool::{
        ToolClass, class_of, command_of, description_of, output_of, text_of,
        tool_name,
    },
    transcript::ToolCallEntry,
};

/// The status of a tool call as text, for its name.
fn status_name(status: &ToolCallStatus) -> &str {
    match status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::InProgress => "in progress",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
        ToolCallStatus::Other(other) => other,
    }
}

/// The accessible name of a tool call: `<title> (<status>)`.
fn tool_call_name(tool: &ToolCallEntry) -> String {
    let runs_on = tool.runs_in_background();
    tool.call.with(|call| {
        let status = if runs_on {
            "in progress"
        } else {
            status_name(&call.status)
        };
        format!("{} ({status})", tool_title(call))
    })
}

pub(crate) fn tool_title(call: &ToolCall) -> &str {
    if call.title.is_empty() {
        "Tool call"
    } else {
        &call.title
    }
}

/// What the line of a tool call says: for a command what it is for, when the agent has told.
pub(crate) fn tool_summary(call: &ToolCall) -> String {
    let description = match class_of(call) {
        ToolClass::Command => description_of(call),
        _ => None,
    };
    let title = description.unwrap_or_else(|| tool_title(call));
    // It is one line. A script is known by its start.
    let mut lines = title.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() {
        format!("{first} …")
    } else {
        first.to_string()
    }
}

pub(crate) fn tool_icon(call: &ToolCall) -> &'static str {
    match (class_of(call), &call.kind) {
        (ToolClass::Command, _) => icons::TERMINAL,
        (ToolClass::Look, ToolKind::Read) => icons::FILE,
        (ToolClass::Look, ToolKind::Fetch) => icons::LINK,
        (ToolClass::Look, _) => icons::SEARCH,
        (ToolClass::Edit, _) => icons::EDIT,
        (ToolClass::Plan, _) => icons::PLAN,
        (ToolClass::Agent, _) => icons::AGENT,
        (ToolClass::Other, _) => icons::TOOL,
    }
}

/// What the end of a line shows.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Running,
    Failed,
    None,
}

/// How it goes: a spinner with the time, or a red mark.
pub(crate) fn tool_mark(tool: &ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let since = tool.since;
    let theme = cx.theme.clone();
    let of = tool.clone();
    let mark = Memo::new(move |_| {
        // What waits for the user does not run.
        if of.is_asking() {
            Mark::None
        } else if of.is_running() {
            Mark::Running
        } else if of.call.with(|call| call.status == ToolCallStatus::Failed) {
            Mark::Failed
        } else {
            Mark::None
        }
    });
    Stack::horizontal()
        .children_from(
            move || mark.get(),
            move |mark| match mark {
                Mark::Running => vec![spinner(since, &theme).into_any()],
                Mark::Failed => {
                    let mark = icon(|| icons::FAILED, &theme, |theme| theme.error);
                    vec![mark.accessible_label("Failed").into_any()]
                }
                Mark::None => Vec::new(),
            },
        )
        .style(|s| s.flex_shrink(0.0))
}

/// The button that stops `tool` alone, while it runs and can be.
pub(crate) fn stop_button(tool: &ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let data = cx.data.clone();
    let stopped = tool.clone();
    let name = tool.call.with_untracked(tool_summary);
    let of = tool.clone();
    icon_button(icons::STOP, format!("Stop {name}"), &cx.theme, move || {
        data.stop_task(&stopped)
    })
    .style(move |s| s.apply_if(!of.is_task(), |s| s.hide()))
}

pub(crate) fn tool_call_view(tool: ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let call = tool.call;
    // Reads are a list, the rest are cards.
    let is_card = move || call.with(class_of) != ToolClass::Look;

    let open = tool.clone();
    let details_cx = cx.clone();
    let of = tool.clone();
    let details = Stack::vertical()
        .children_from(
            move || {
                let is_asking = open.is_asking();
                open.is_open().then(|| (call.get(), is_asking))
            },
            move |shown| match shown {
                Some((call, is_asking)) => {
                    tool_details(&of, &call, is_asking, &details_cx)
                }
                None => Vec::new(),
            },
        )
        .style({
            let open = tool.clone();
            move |s| {
                s.flex_col()
                    .width_full()
                    .min_width(0.0)
                    .gap(6.0)
                    .apply_if(!open.is_open(), |s| s.hide())
            }
        });

    let named = tool.clone();
    Stack::vertical()
        .children((
            tool_line(&tool, cx),
            details,
            subagent_view(&tool, cx),
            permission_view(&tool, cx),
        ))
        .semantics(move |node| {
            node.set_role(Role::Group);
            node.set_label(tool_call_name(&named));
        })
        .style(move |s| {
            if is_card() {
                card_style(s, &theme()).padding_vert(4.0)
            } else {
                s.flex_col().width_full().min_width(0.0).gap(6.0)
            }
        })
}

/// The line, which opens and closes the rest.
fn tool_line(tool: &ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let call = tool.call;
    let drawing = icon(move || call.with(tool_icon), &theme, |theme| theme.dim_text);
    let text_theme = theme.clone();
    let text = Label::new(move || call.with(tool_summary)).style(move |s| {
        let theme = text_theme();
        let is_code = call.with(|call| {
            class_of(call) == ToolClass::Command && description_of(call).is_none()
        });
        let family = theme.mono_font_family.clone().filter(|_| is_code);
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .text_ellipsis()
            .apply_opt(family, |s, family| {
                s.font_family(family).font_size(theme.small_font_size)
            })
    });
    let shown = tool.clone();
    let toggled = tool.clone();
    let described = tool.clone();
    let thread = cx.data.active.get_untracked();
    let style_theme = theme.clone();
    let line = Button::new()
        .children((drawing, text))
        .semantics(move |node| {
            node.set_label(call.with(|call| tool_title(call).to_string()));
            node.set_expanded(shown.is_open());
        })
        .does(
            move || folds(Effect::untrack(|| described.is_open()), "the details"),
            &theme,
        )
        .on_click(move |_| {
            let is_open = toggled.is_open();
            thread.resizes(!is_open);
            toggled.expanded.set(Some(!is_open));
        })
        .style(move |s| {
            button_style(s, &style_theme(), ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .gap(6.0)
                .padding_horiz(0.0)
                .padding_vert(1.0)
        });
    let open = tool.clone();
    Stack::horizontal()
        .children((
            line,
            edit_parts(tool, cx),
            tool_mark(tool, cx),
            stop_button(tool, cx),
            chevron(move || open.is_open(), &theme),
        ))
        .style(|s| {
            s.flex_row()
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
        })
}

/// The counts of an edit and the button that shows it whole.
fn edit_parts(tool: &ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let call = tool.call;
    let edits = Memo::new(move |_| call.with(edits_of));
    let tool = tool.clone();
    let cx = cx.clone();
    Stack::horizontal()
        .children_from(
            move || edits.get(),
            move |edits| {
                if edits.is_empty() {
                    return Vec::new();
                }
                let hunks = edits.iter().flat_map(|edit| &edit.hunks);
                let mut views = vec![counts_view(counts(hunks), &cx.theme)];
                if let [edit] = &edits[..] {
                    let name = format!("Open diff {}", edit.path.display());
                    let open = open_edit(&tool, edit, &cx);
                    let button = icon_button(icons::DIFF, name, &cx.theme, open);
                    views.push(button.into_any());
                }
                views
            },
        )
        .style(|s| s.flex_row().items_center().flex_shrink(0.0).gap(6.0))
}

/// What shows the whole of `edit`.
fn open_edit(
    tool: &ToolCallEntry,
    edit: &FileEdit,
    cx: &Cx,
) -> impl Fn() + 'static + use<> {
    let thread = cx.data.active.get_untracked();
    let open_diff = cx.open_diff.clone();
    let (tool, edit) = (tool.clone(), edit.clone());
    move || open_diff(&thread.with_later(&tool, edit.clone()))
}

fn tool_details(
    tool: &ToolCallEntry,
    call: &ToolCall,
    is_asking: bool,
    cx: &Cx,
) -> Vec<AnyView> {
    match class_of(call) {
        ToolClass::Command => command_details(call, is_asking, cx),
        // Its own view has all of it.
        ToolClass::Agent => Vec::new(),
        _ => {
            let has_subagent = tool.children.with_untracked(Option::is_some);
            other_details(tool, call, has_subagent, cx)
        }
    }
}

/// The whole command, and what it has printed or why it is asked about.
fn command_details(call: &ToolCall, is_asking: bool, cx: &Cx) -> Vec<AnyView> {
    let command = command_of(call).unwrap_or_else(|| tool_title(call));
    let mut views = vec![code_block(command.to_string(), &cx.theme).into_any()];
    let output = output_of(call);
    let output = output.trim_end();
    // Before the command has run, the content is what the agent says about it.
    let is_said = !matches!(
        call.status,
        ToolCallStatus::Completed | ToolCallStatus::Failed
    ) && tool_name(call).is_some()
        || is_asking;
    if is_said {
        if !output.is_empty() {
            views.push(dim_label(output, &cx.theme).into_any());
        }
    } else if !output.trim().is_empty() {
        views.push(output_view(output, &cx.theme).into_any());
    } else if call.status == ToolCallStatus::Completed {
        views.push(dim_label("No output.", &cx.theme).into_any());
    }
    views
}

fn other_details(
    tool: &ToolCallEntry,
    call: &ToolCall,
    has_subagent: bool,
    cx: &Cx,
) -> Vec<AnyView> {
    let mut views = Vec::new();
    let thread = cx.data.active.get_untracked();
    for (at, location) in call.locations.iter().enumerate() {
        let path: PathBuf = location.path.clone();
        // An edit names its file for each part.
        if call.locations[..at].iter().any(|of| of.path == path) {
            continue;
        }
        let line = location.line;
        let name = path.strip_prefix(&thread.cwd).unwrap_or(&path).display();
        let text = match line {
            Some(line) => format!("{name}:{line}"),
            None => name.to_string(),
        };
        let open_path = cx.open_path.clone();
        views.push(link_row(
            text,
            format!("Open {}", path.display()),
            &cx.theme,
            move || open_path(&path, line),
        ));
    }
    let class = class_of(call);
    for content in &call.content {
        match content {
            ToolCallContent::Content(block) if class == ToolClass::Look => {
                let text = output_of(&ToolCall {
                    content: vec![ToolCallContent::Content(block.clone())],
                    ..ToolCall::default()
                });
                if !text.trim().is_empty() {
                    views.push(output_view(&text, &cx.theme).into_any());
                }
            }
            ToolCallContent::Content(block) => {
                let text = text_of(&block.content);
                if !text.is_empty() {
                    let kind = if class == ToolClass::Plan {
                        // The plan is what the agent says.
                        MessageKind::Assistant
                    } else {
                        MessageKind::Tool
                    };
                    views.push(cx.markdown(RwSignal::new(text), kind));
                }
            }
            // They are shown by file.
            ToolCallContent::Diff(_) => {}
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
    let edits = edits_of(call);
    let is_one = edits.len() == 1;
    for edit in edits {
        if !is_one {
            let name = format!("Open diff {}", edit.path.display());
            let text = edit.path.display().to_string();
            views.push(link_row(text, name, &cx.theme, open_edit(tool, &edit, cx)));
        }
        views.push(diff_view(&edit.path, &edit.hunks, cx).into_any());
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
    if views.is_empty() && !has_subagent {
        views.push(dim_label("No details.", &cx.theme).into_any());
    }
    views
}

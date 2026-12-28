//! The card of a tool call, with what the agent asks before it.

use std::path::PathBuf;

use acp::{ToolCall, ToolCallContent, ToolCallStatus, ToolKind};
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    peniko::Color,
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
    views::{Button, Decorators, Label, Stack},
};

use super::{
    context::{Cx, MessageKind},
    parts::{ButtonKind, button_style, card_style, code_block, dim_label, link_row},
    permission::permission_view,
};
use crate::{theme::AgentTheme, transcript::ToolCallEntry};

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
        ToolCallStatus::InProgress => "●",
        ToolCallStatus::Completed => "✓",
        ToolCallStatus::Failed => "×",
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

pub(crate) fn tool_call_view(tool: ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let call = tool.call;
    let expanded = tool.expanded;
    let children = tool.children;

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
                Some(call) => {
                    let has_subagent = children.with_untracked(Option::is_some);
                    tool_details(&call, has_subagent, &details_cx)
                }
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

    let subagent = subagent_view(&tool, cx);
    let permission = permission_view(&tool, cx);

    Stack::vertical()
        .children((header, details, subagent, permission))
        .semantics(move |node| {
            node.set_role(Role::Group);
            node.set_label(call.with(tool_call_name));
        })
        .style(move |s| card_style(s, &theme()))
}

fn tool_details(call: &ToolCall, has_subagent: bool, cx: &Cx) -> Vec<AnyView> {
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
                    let text = RwSignal::new(text);
                    let kind = if call.kind == ToolKind::SwitchMode {
                        // The plan is what the agent says.
                        MessageKind::Assistant
                    } else {
                        MessageKind::Tool
                    };
                    views.push(cx.markdown(text, kind));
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
    if views.is_empty() && !has_subagent {
        views.push(dim_label("No details.", &cx.theme).into_any());
    }
    views
}

/// How many of the last entries of a subagent are shown.
const SUBAGENT_ENTRIES: usize = 100;

/// What the subagent of the tool call said and did.
fn subagent_view(tool: &ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let children = tool.children;
    let expanded = tool.expanded;
    let is_shown = move || expanded.get() && children.with(Option::is_some);
    let cx = Cx {
        is_nested: true,
        ..cx.clone()
    };
    let border = cx.theme.clone();
    Stack::vertical()
        .children_from(
            move || children.get().filter(|_| expanded.get()),
            move |log| {
                let Some(log) = log else {
                    return Vec::new();
                };
                let entries = log.entries;
                let hidden = Label::new(move || {
                    let more = entries.with(Vec::len).max(SUBAGENT_ENTRIES);
                    format!("{} earlier steps", more - SUBAGENT_ENTRIES)
                })
                .style(move |s| {
                    let few = entries.with(Vec::len) <= SUBAGENT_ENTRIES;
                    s.apply_if(few, |s| s.hide())
                });
                let entry_cx = cx.clone();
                let list = Stack::vertical()
                    .keyed_children(
                        move || {
                            entries.with(|entries| {
                                let first =
                                    entries.len().saturating_sub(SUBAGENT_ENTRIES);
                                entries[first..].to_vec()
                            })
                        },
                        |entry| entry.id,
                        move |entry| (entry_cx.entry)(entry, &entry_cx),
                    )
                    .style(|s| s.flex_col().width_full().min_width(0.0).gap(6.0));
                vec![hidden.into_any(), list.into_any()]
            },
        )
        .style(move |s| {
            let theme = border();
            s.flex_col()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .padding_left(10.0)
                .border_left(2.0)
                .border_color(theme.border)
                .apply_if(!is_shown(), |s| s.hide())
        })
}

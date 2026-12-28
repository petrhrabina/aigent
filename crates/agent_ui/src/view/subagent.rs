//! What a subagent was asked, did and reports, inside of the tool call that runs it.

use acp::ToolCall;
use floem::{
    AnyView, IntoView, ParentView,
    reactive::{Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    views::{Button, Decorators, Label, Stack},
};

use super::{
    context::{Cx, MessageKind},
    parts::{ButtonKind, Does, button_style, chevron, dim_label, folds, wrap},
};
use crate::{
    tool::{ToolClass, class_of, output_of},
    transcript::{EntryKind, Log, ToolCallEntry},
    turns::{Item, Row, Shown, Turns},
};

/// How many of the last rows of a subagent are shown.
const ROWS: usize = 100;

pub(crate) fn subagent_view(tool: &ToolCallEntry, cx: &Cx) -> impl IntoView + use<> {
    let call = tool.call;
    let children = tool.children;
    let is_shown = {
        let tool = tool.clone();
        move || {
            tool.is_open()
                && (children.with(Option::is_some)
                    || call.with(class_of) == ToolClass::Agent)
        }
    };
    let cx = Cx {
        is_nested: true,
        ..cx.clone()
    };
    let border = cx.theme.clone();
    let tool = tool.clone();
    let has_view = is_shown.clone();
    Stack::vertical()
        .children_from(
            move || has_view().then(|| children.get()),
            move |log| match log {
                Some(log) => subagent_parts(&tool, log, &cx),
                None => Vec::new(),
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

fn subagent_parts(tool: &ToolCallEntry, log: Option<Log>, cx: &Cx) -> Vec<AnyView> {
    let mut views = Vec::new();
    let prompt = tool.call.with_untracked(prompt_of);
    if let Some(prompt) = prompt {
        views.push(prompt_view(prompt, cx).into_any());
    }
    if let Some(log) = &log {
        views.push(rows_view(tool, log, cx).into_any());
    }
    views.push(report_view(tool, log, cx).into_any());
    views
}

fn prompt_of(call: &ToolCall) -> Option<String> {
    let prompt = call.raw_input.as_ref()?.get("prompt")?.as_str()?;
    (!prompt.trim().is_empty()).then(|| prompt.to_string())
}

/// What the subagent was asked, which is long and seldom read.
fn prompt_view(prompt: String, cx: &Cx) -> impl IntoView + use<> {
    let is_open = RwSignal::new(false);
    let theme = cx.theme.clone();
    let thread = cx.data.active.get_untracked();
    let header = Button::new()
        .children((
            chevron(move || is_open.get(), &theme),
            dim_label("Prompt", &theme),
        ))
        .semantics(move |node| {
            node.set_label("Prompt");
            node.set_expanded(is_open.get());
        })
        .does(
            move || folds(is_open.get_untracked(), "what the subagent was asked"),
            &theme,
        )
        .on_click(move |_| {
            thread.resizes(!is_open.get_untracked());
            is_open.update(|is_open| *is_open = !*is_open);
        })
        .style(move |s| {
            button_style(s, &theme(), ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .gap(6.0)
                .padding(0.0)
        });
    let cx = cx.clone();
    let body = Stack::vertical()
        .children_from(
            move || is_open.get(),
            move |is_open| {
                let text = is_open.then(|| RwSignal::new(prompt.clone()));
                let body = text.map(|text| cx.markdown(text, MessageKind::Thought));
                Vec::from_iter(body)
            },
        )
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .apply_if(!is_open.get(), |s| s.hide())
        });
    Stack::vertical().children((header, body)).style(|s| {
        s.flex_col()
            .items_start()
            .width_full()
            .min_width(0.0)
            .gap(4.0)
    })
}

/// What it said and did. When it is done, that is its last message after the folded steps.
fn rows_view(tool: &ToolCallEntry, log: &Log, cx: &Cx) -> impl IntoView + use<> {
    let entries = log.entries;
    let open = cx.data.active.get_untracked().open_rows;
    let tool = tool.clone();
    let rows = Memo::new(move |_| {
        let is_working = tool.is_running();
        entries.with(|entries| {
            open.with(|open| {
                let how = Shown {
                    open,
                    is_working,
                    is_nested: true,
                };
                Turns::default().rows(entries, &how)
            })
        })
    });
    let theme = cx.theme.clone();
    let hidden = Label::new(move || {
        let more = rows.with(Vec::len).saturating_sub(ROWS);
        format!("{more} earlier steps")
    })
    .style(move |s| {
        let theme = theme();
        s.color(theme.dim_text)
            .font_size(theme.small_font_size)
            .apply_if(rows.with(Vec::len) <= ROWS, |s| s.hide())
    });
    let cx = cx.clone();
    let list = Stack::vertical()
        .keyed_children(
            move || {
                rows.with(|rows| rows[rows.len().saturating_sub(ROWS)..].to_vec())
            },
            // The place in the entries may change; what the row shows is the rest.
            |row: &Row| (row.id, row.of.len(), row.steps, row.is_open),
            move |row| {
                let item =
                    entries.with_untracked(|entries| Item::new(entries, &row));
                match item {
                    Some(item) => (cx.item)(RwSignal::new(item), &cx),
                    None => wrap(Label::new("")).into_any(),
                }
            },
        )
        .style(|s| s.flex_col().width_full().min_width(0.0).gap(6.0));
    Stack::vertical()
        .children((hidden, list))
        .style(|s| s.flex_col().width_full().min_width(0.0).gap(6.0))
}

/// What the tool call has returned, unless that is what the subagent has said already.
fn report_view(
    tool: &ToolCallEntry,
    log: Option<Log>,
    cx: &Cx,
) -> impl IntoView + use<> {
    let (call, task) = (tool.call, tool.task);
    let report = Memo::new(move |_| {
        let has_said = log.as_ref().is_some_and(|log| {
            log.entries.with(|entries| {
                entries
                    .iter()
                    .any(|entry| matches!(entry.kind, EntryKind::Assistant(_)))
            })
        });
        if has_said {
            return None;
        }
        let of_task = task.get().map(|task| task.with(output_of));
        let report = of_task
            .filter(|report| !report.is_empty())
            .unwrap_or_else(|| call.with(output_of));
        // Until it has returned, the content is the prompt.
        let is_prompt = call.with(prompt_of).as_ref() == Some(&report);
        (!is_prompt && !report.trim().is_empty()).then_some(report)
    });
    let cx = cx.clone();
    Stack::vertical()
        .children_from(
            move || report.get(),
            move |report| {
                let report = report.map(RwSignal::new);
                let report =
                    report.map(|text| cx.markdown(text, MessageKind::Assistant));
                Vec::from_iter(report)
            },
        )
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .apply_if(report.with(Option::is_none), |s| s.hide())
        })
}

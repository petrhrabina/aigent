//! The bars over the message: what runs in the background, the plan of the turn, and why
//! something was not done. One list is open at a time.

use std::rc::Rc;

use acp::{PlanEntry, PlanEntryStatus};
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    reactive::{Effect, Memo, SignalGet, SignalUpdate, SignalWith},
    views::{Button, Decorators, Label, Stack},
};

use super::{
    context::Cx,
    icons,
    messages::plan_row,
    parts::{
        ButtonKind, Does, button_style, chevron, folds, icon, icon_button,
        low_scroll, spinner,
    },
    tool_call::{stop_button, tool_icon, tool_summary, tool_title},
};
use crate::{
    theme::ThemeFn,
    thread::Bar,
    tool::{ToolClass, class_of},
    transcript::ToolCallEntry,
};

/// How high an open list is before it scrolls.
const HEIGHT: f64 = 180.0;

pub(crate) fn bars(cx: &Cx) -> impl IntoView + use<> {
    Stack::vertical()
        .children((notice(cx), tasks_bar(cx), plan_bar(cx)))
        .style(|s| s.flex_col().width_full().min_width(0.0).flex_shrink(0.0))
}

fn bar_style(s: floem::style::Style, theme: &ThemeFn) -> floem::style::Style {
    let theme = theme();
    s.flex_col()
        .width_full()
        .min_width(0.0)
        .padding_horiz(10.0)
        .padding_vert(4.0)
        .gap(2.0)
        .border_top(1.0)
        .border_color(theme.border)
        .background(theme.tool_card_background)
}

/// The line of a bar, which opens and closes its list.
fn bar_header(
    bar: Bar,
    name: Memo<String>,
    children: Vec<AnyView>,
    cx: &Cx,
) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let active = cx.data.active;
    let is_open = move || active.get().open_bar.get() == Some(bar);
    let data = cx.data.clone();
    let mut parts = vec![chevron(is_open, &theme).into_any()];
    parts.extend(children);
    Button::new()
        .children(parts)
        .semantics(move |node| {
            node.set_label(name.get());
            node.set_expanded(is_open());
        })
        .does(
            move || folds(Effect::untrack(is_open), "the list"),
            &cx.theme,
        )
        .on_click(move |_| data.toggle_bar(bar))
        .style(move |s| {
            let theme = theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .padding_horiz(0.0)
                .padding_vert(2.0)
                .color(theme.dim_text)
        })
}

/// The list of a bar, while it is open.
fn bar_list<T: PartialEq + Clone + 'static>(
    bar: Bar,
    content: impl Fn() -> T + 'static,
    build: impl Fn(T) -> Vec<AnyView> + 'static,
    cx: &Cx,
) -> AnyView {
    let active = cx.data.active;
    let is_open = move || active.get().open_bar.get() == Some(bar);
    let content = Memo::new(move |_| is_open().then(&content));
    let build = Rc::new(build);
    Stack::vertical()
        .children_from(
            move || content.get(),
            move |content| {
                let Some(content) = content else {
                    return Vec::new();
                };
                let list = Stack::vertical().children(build(content)).style(|s| {
                    // The scroll bar lies over the right edge, where the buttons are.
                    s.flex_col()
                        .width_full()
                        .min_width(0.0)
                        .gap(2.0)
                        .padding_right(14.0)
                });
                vec![low_scroll(list.into_any(), HEIGHT).into_any()]
            },
        )
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .apply_if(!is_open(), |s| s.hide())
        })
        .into_any()
}

/// Subagents come first, then commands, then the rest.
fn order(tool: &ToolCallEntry) -> usize {
    match tool.call.with(class_of) {
        ToolClass::Agent => 0,
        ToolClass::Command => 1,
        _ => 2,
    }
}

const KINDS: [(&str, &str); 3] = [
    (icons::AGENT, "subagent"),
    (icons::TERMINAL, "command"),
    (icons::TOOL, "other task"),
];

fn tasks_bar(cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let active = cx.data.active;
    let tasks = move || {
        let mut tasks = active.get().tasks.get();
        // Those that started first stay first.
        tasks.sort_by_key(order);
        tasks
    };
    let counts = Memo::new(move |_| {
        let mut counts = [0usize; 3];
        for task in tasks() {
            counts[order(&task)] += 1;
        }
        counts
    });
    let name = Memo::new(move |_| {
        let parts = counts.get().into_iter().zip(KINDS);
        let parts =
            parts
                .filter(|(count, _)| *count > 0)
                .map(|(count, (_, kind))| {
                    let plural = if count == 1 { "" } else { "s" };
                    format!("{count} {kind}{plural}")
                });
        format!("Background: {}", parts.collect::<Vec<_>>().join(", "))
    });
    let count_theme = theme.clone();
    let kinds = Stack::horizontal()
        .children_from(
            move || counts.get(),
            move |counts| {
                let shown = counts.into_iter().zip(KINDS);
                let shown = shown.filter(|(count, _)| *count > 0);
                shown
                    .map(|(count, (svg, _))| {
                        let drawing =
                            icon(move || svg, &count_theme, |theme| theme.dim_text);
                        Stack::horizontal()
                            .children((Label::new(count.to_string()), drawing))
                            .style(|s| s.flex_row().items_center().gap(3.0))
                            .into_any()
                    })
                    .collect::<Vec<_>>()
            },
        )
        .style(|s| s.flex_row().items_center().gap(10.0));
    let header = bar_header(
        Bar::Tasks,
        name,
        vec![Label::new("Background").into_any(), kinds.into_any()],
        cx,
    );
    let ids = move || {
        let tasks = tasks();
        tasks
            .iter()
            .map(|task| task.tool_call_id.clone())
            .collect::<Vec<_>>()
    };
    let row_cx = cx.clone();
    let list = bar_list(
        Bar::Tasks,
        ids,
        move |ids| {
            let tasks = active.get_untracked().tasks.get_untracked();
            let task = |id| tasks.iter().find(|task| task.tool_call_id == id);
            let tasks = ids.into_iter().filter_map(task);
            tasks.map(|task| task_row(task, &row_cx)).collect()
        },
        cx,
    );
    Stack::vertical()
        .children((header, list))
        .accessible_role(Role::Group)
        .accessible_label("Background")
        .style(move |s| {
            bar_style(s, &theme)
                .apply_if(active.get().tasks.with(Vec::is_empty), |s| s.hide())
        })
}

/// A subagent or a command that runs. A click shows it in the transcript.
fn task_row(task: &ToolCallEntry, cx: &Cx) -> AnyView {
    let theme = cx.theme.clone();
    let call = task.call;
    let drawing = icon(move || call.with(tool_icon), &theme, |theme| theme.dim_text);
    let text = Label::new(move || call.with(tool_summary)).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .text_ellipsis()
    });
    let thread = cx.data.active.get_untracked();
    let shown = task.clone();
    let style_theme = theme.clone();
    let line = Button::new()
        .children((drawing, text))
        .semantics(move |node| {
            node.set_label(call.with(|call| format!("Show {}", tool_title(call))));
        })
        .does(|| "Show it in the conversation", &theme)
        .on_click(move |_| thread.reveal(&shown))
        .style(move |s| {
            button_style(s, &style_theme(), ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .gap(6.0)
                .padding_horiz(4.0)
                .padding_vert(2.0)
        });
    Stack::horizontal()
        .children((line, spinner(task.since, &theme), stop_button(task, cx)))
        .style(|s| s.flex_row().items_center().width_full().gap(6.0))
        .into_any()
}

/// The entry of the plan the agent works on, or comes to next.
fn current(plan: &[PlanEntry]) -> Option<&PlanEntry> {
    let of = |status| plan.iter().find(|entry| entry.status == status);
    of(PlanEntryStatus::InProgress).or_else(|| of(PlanEntryStatus::Pending))
}

fn plan_bar(cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let active = cx.data.active;
    // While the turn runs. Then the plan is among its steps.
    let plan = Memo::new(move |_| {
        let thread = active.get();
        let plan = thread.plan.get().filter(|_| thread.is_working());
        plan.map(|plan| plan.get()).unwrap_or_default()
    });
    let name = Memo::new(move |_| {
        plan.with(|plan| match current(plan) {
            Some(entry) => format!("Current: {}", entry.content),
            None => "Plan is done".to_string(),
        })
    });
    let left = move || {
        let left = plan.with(|plan| {
            let mut entries = plan.iter().map(|entry| &entry.status);
            entries
                .by_ref()
                .filter(|status| **status != PlanEntryStatus::Completed)
                .count()
        });
        format!("{left} left")
    };
    let text = Label::new(move || name.get()).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .text_ellipsis()
    });
    let header = bar_header(
        Bar::Plan,
        name,
        vec![text.into_any(), Label::new(left).into_any()],
        cx,
    );
    let row_theme = theme.clone();
    let list = bar_list(
        Bar::Plan,
        move || plan.get(),
        move |plan| {
            let rows = plan.into_iter().map(|entry| plan_row(entry, &row_theme));
            rows.collect()
        },
        cx,
    );
    Stack::vertical()
        .children((header, list))
        .accessible_role(Role::Group)
        .accessible_label("Plan of the turn")
        .style(move |s| {
            bar_style(s, &theme).apply_if(plan.with(Vec::is_empty), |s| s.hide())
        })
}

/// Why something the user asked for was not done.
fn notice(cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let active = cx.data.active;
    let text = move || active.get().notice.get();
    let text_theme = theme.clone();
    let label = Label::new(move || text().unwrap_or_default()).style(move |s| {
        let theme = text_theme();
        s.color(theme.warning)
            .font_size(theme.small_font_size)
            .flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .text_wrap()
    });
    let close = icon_button(icons::FAILED, "Dismiss", &theme, move || {
        active.get_untracked().notice.set(None);
    });
    Stack::horizontal()
        .children((label, close))
        .accessible_role(Role::Group)
        .accessible_label("Notice")
        .style(move |s| {
            bar_style(s, &theme)
                .flex_row()
                .items_center()
                .apply_if(text().is_none(), |s| s.hide())
        })
}

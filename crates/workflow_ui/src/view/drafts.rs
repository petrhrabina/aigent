//! The drafts of a run: comments for the merge request the user approves, edits and sends.

use bridge::workflow::Draft;
use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    event::listener,
    reactive::{Memo, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    views::{Decorators, Label, Stack},
};
use settings::color::LapceColor;
use ui::{
    focus_target::navigable,
    keyed_stack::keyed_stack,
    widgets::{Does, checkbox},
};

use super::{
    editor_box::editor_box,
    parts::{
        Emphasis, button_row, confirm, dim, error, outcome_line, text_button,
        wrapped,
    },
};
use crate::{
    format,
    model::{Loaded, Place},
    panel::WorkflowsPanel,
};

pub(super) fn drafts_view(panel: &WorkflowsPanel, run: &str) -> impl View + use<> {
    let config = panel.common.config;
    let workflows = panel.workflows.clone();
    let drafts = workflows.drafts;
    let notice = {
        let run = run.to_string();
        Memo::new(move |_| {
            drafts.with(|drafts| match drafts.get(&run)? {
                Loaded::Loading => {
                    Some(("Loading the drafts\u{2026}".to_string(), false))
                }
                Loaded::Failed(message) => Some((message.clone(), true)),
                Loaded::Ready(drafts) if drafts.is_empty() => {
                    Some(("This run wrote no drafts.".to_string(), false))
                }
                Loaded::Ready(_) => None,
            })
        })
    };
    let notice = Stack::new().children_from(
        move || notice.get(),
        move |notice| {
            notice
                .map(|(text, has_failed)| {
                    if has_failed {
                        error(text, config)
                    } else {
                        dim(text, config)
                    }
                })
                .into_iter()
                .collect::<Vec<_>>()
        },
    );
    let ids = {
        let run = run.to_string();
        Memo::new(move |_| {
            drafts.with(|drafts| {
                let drafts = drafts.get(&run).and_then(Loaded::ready);
                drafts.map_or_else(Vec::new, |drafts| {
                    drafts.iter().map(|draft| draft.id.clone()).collect()
                })
            })
        })
    };
    let row = {
        let (panel, run) = (panel.clone(), run.to_string());
        move |id: String| draft_view(&panel, &run, &id)
    };
    let count = {
        let (workflows, run) = (workflows.clone(), run.to_string());
        Memo::new(move |_| workflows.drafts_to_send(&run))
    };
    let place = Place::Drafts(run.to_string());
    let is_busy = {
        let (workflows, place) = (workflows.clone(), place.clone());
        Memo::new(move |_| {
            workflows
                .outcome(&place)
                .is_some_and(|outcome| outcome.is_busy())
        })
    };
    let send = {
        let (panel, run) = (panel.clone(), run.to_string());
        text_button(
            move || match count.get() {
                0 => "No Approved Drafts".to_string(),
                count => format!("Send {} to GitLab\u{2026}", format::drafts(count)),
            },
            "Send to GitLab",
            Emphasis::Primary,
            move || count.get() == 0 || is_busy.get(),
            config,
            move || ask_to_send(&panel, &run, count.get_untracked()),
        )
    };
    let send = Stack::new()
        .children(send)
        .style(move |s| s.apply_if(ids.with(Vec::is_empty), |s| s.hide()));
    Stack::new()
        .children((
            notice,
            keyed_stack(move || ids.get(), |id| id.clone(), row)
                .style(|s| s.width_full().flex_col().gap(6.0)),
            outcome_line(&workflows, place, config),
            send,
        ))
        .accessible_role(Role::Group)
        .accessible_label("Drafts")
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .min_width(0.0)
                .flex_col()
                .gap(6.0)
                .padding(8.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
        })
}

fn ask_to_send(panel: &WorkflowsPanel, run: &str, count: u32) {
    let workflows = panel.workflows.clone();
    let run = run.to_string();
    let drafts = format::drafts(count);
    confirm(
        &panel.common,
        format!("Send {drafts} to GitLab?"),
        "They become draft notes of the merge request. Only you see them until you publish \
         the review in GitLab.",
        &format!("Send {drafts}"),
        move || workflows.send_drafts(&run, count),
    );
}

fn draft_view(panel: &WorkflowsPanel, run: &str, id: &str) -> impl View + use<> {
    let config = panel.common.config;
    let workflows = panel.workflows.clone();
    let place = Place::Draft(run.to_string(), id.to_string());
    let draft = {
        let (workflows, run, id) =
            (workflows.clone(), run.to_string(), id.to_string());
        Memo::new(move |_| workflows.draft(&run, &id))
    };
    let is_edited = {
        let edited = (run.to_string(), id.to_string());
        let editing = workflows.editing;
        Memo::new(move |_| editing.with(|editing| editing.as_ref() == Some(&edited)))
    };
    let content = {
        let (panel, run) = (panel.clone(), run.to_string());
        Stack::new()
            .children_from(
                move || (draft.get(), is_edited.get()),
                move |(draft, is_edited)| {
                    draft
                        .map(|draft| draft_content(&panel, &run, &draft, is_edited))
                        .into_iter()
                        .collect::<Vec<AnyView>>()
                },
            )
            .style(|s| s.width_full().min_width(0.0))
    };
    Stack::new()
        .children((content, outcome_line(&workflows, place, config)))
        .semantics(move |node| {
            node.set_role(Role::Group);
            let title =
                draft.with(|draft| draft.as_ref().map(|draft| draft.title.clone()));
            node.set_label(format!("Draft {}", title.unwrap_or_default()));
        })
        .style(|s| s.width_full().min_width(0.0).flex_col().gap(4.0))
}

fn draft_content(
    panel: &WorkflowsPanel,
    run: &str,
    draft: &Draft,
    is_edited: bool,
) -> AnyView {
    let config = panel.common.config;
    let workflows = &panel.workflows;
    let is_busy = {
        let workflows = workflows.clone();
        let place = Place::Draft(run.to_string(), draft.id.clone());
        Memo::new(move |_| {
            workflows
                .outcome(&place)
                .is_some_and(|outcome| outcome.is_busy())
        })
    };
    let is_sent = draft.sent_at.is_some();
    let is_approved = draft.approved;

    let approve = {
        let (workflows, run, id) =
            (workflows.clone(), run.to_string(), draft.id.clone());
        let name = format!("Approve {}", draft.title);
        checkbox(move || is_approved, config)
            .semantics(move |node| node.set_label(name.clone()))
            .does(|| "Approve the draft, so that it can be sent", config)
            .on_event_stop(listener::Click, move |_, _| {
                if !is_sent && !is_busy.get_untracked() {
                    workflows.approve(&run, &id, !is_approved);
                }
            })
            .style(move |s| {
                navigable(s, &config.get())
                    .flex_shrink(0.0f32)
                    .margin_top(3.0)
                    .set_disabled(is_sent || is_busy.get())
                    .cursor(CursorStyle::Pointer)
            })
    };
    let title = Stack::new()
        .children((
            approve,
            Label::new(draft.title.clone()).style(|s| wrapped(s).font_bold()),
        ))
        .style(|s| s.width_full().min_width(0.0).gap(6.0).items_start());
    let mut views = vec![title.into_any()];

    let place = match (&draft.file, draft.line) {
        (Some(file), Some(line)) => Some(format!("{file}:{line}")),
        (Some(file), None) => Some(file.clone()),
        (None, _) => None,
    };
    let sent = draft
        .sent_at
        .as_ref()
        .map(|at| format!("sent {}", format::moment(at)));
    let about: Vec<String> = place.into_iter().chain(sent).collect();
    if !about.is_empty() {
        views.push(dim(about.join(" \u{b7} "), config).into_any());
    }

    if is_edited {
        views.push(editor_box(panel).into_any());
        views.push(edit_buttons(panel, run, &draft.id, is_busy));
    } else {
        views.push(
            Label::new(draft.message.clone())
                .style(|s| wrapped(s).selectable(true))
                .into_any(),
        );
        if !is_sent {
            let editing = workflows.editing;
            let (panel, run) = (panel.clone(), run.to_string());
            let draft = draft.clone();
            let button = text_button(
                "Edit",
                &format!("Edit {}", draft.title),
                Emphasis::Plain,
                // There is one editor.
                move || is_busy.get() || editing.with(Option::is_some),
                config,
                move || panel.edit(&run, &draft),
            );
            views.push(button.into_any());
        }
    }
    Stack::new()
        .children(views)
        .style(|s| {
            s.width_full()
                .min_width(0.0)
                .flex_col()
                .items_start()
                .gap(4.0)
        })
        .into_any()
}

fn edit_buttons(
    panel: &WorkflowsPanel,
    run: &str,
    draft: &str,
    is_busy: Memo<bool>,
) -> AnyView {
    let config = panel.common.config;
    let save = {
        let (panel, run, draft) =
            (panel.clone(), run.to_string(), draft.to_string());
        text_button(
            "Save",
            "Save the draft",
            Emphasis::Primary,
            move || is_busy.get(),
            config,
            move || {
                let text = panel.draft_text();
                panel.workflows.save_draft(&run, &draft, text);
            },
        )
    };
    let discard = {
        let editing = panel.workflows.editing;
        text_button(
            "Discard",
            "Discard the changes",
            Emphasis::Plain,
            move || is_busy.get(),
            config,
            move || editing.set(None),
        )
    };
    let restore = {
        let (workflows, run, draft) =
            (panel.workflows.clone(), run.to_string(), draft.to_string());
        text_button(
            "Agent's Text",
            "Bring back the agent's text",
            Emphasis::Plain,
            move || is_busy.get(),
            config,
            move || workflows.save_draft(&run, &draft, String::new()),
        )
    };
    button_row().children((save, discard, restore)).into_any()
}

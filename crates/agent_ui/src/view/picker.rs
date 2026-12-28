//! The choices of what a thread runs with, over the end of the transcript: right above the
//! message, on the side of the button that shows them. Those of the account of a new thread are
//! under its button.

use bridge::agent::Choice;
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    event::listener,
    prelude::UnitExt,
    reactive::{Memo, SignalGet, SignalWith},
    views::{Button, Decorators, Empty, Label, Scroll, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, button_style, dim_label},
};
use crate::setup::{Picker, Setting};

/// The width of the choices, less in a narrow panel.
const WIDTH: f32 = 300.0;

fn title(what: Picker) -> &'static str {
    match what {
        Picker::Setting(setting) => setting.name(),
        Picker::Profile => "Account",
    }
}

/// The choices and what is around them, which closes them when it is clicked.
pub(crate) fn picker(cx: &Cx) -> impl IntoView + use<> {
    let picking = cx.data.setup.picking;
    // The rows are not built again when the mark moves.
    let what = Memo::new(move |_| {
        picking.with(|picking| picking.map(|picking| picking.what))
    });
    let what = move || what.get();
    let around = {
        let data = cx.data.clone();
        Empty::new()
            .on_event_stop(listener::PointerDown, move |_, _| data.close_picker())
            .style(|s| s.absolute().inset(0.0).size_full())
    };
    let list = {
        let cx = cx.clone();
        Stack::new()
            .children_from(what, move |what| {
                Vec::from_iter(what.map(|what| choices(what, &cx)))
            })
            .style(move |s| {
                let s = s
                    .absolute()
                    .margin(6.0)
                    .width(WIDTH)
                    .max_width(96.0.pct())
                    .max_height(96.0.pct());
                match what() {
                    Some(Picker::Setting(Setting::Mode)) => {
                        s.inset_left(0.0).inset_bottom(0.0)
                    }
                    Some(Picker::Profile) => s.inset_right(0.0).inset_top(0.0),
                    _ => s.inset_right(0.0).inset_bottom(0.0),
                }
            })
    };
    Stack::new().children((around, list)).style(move |s| {
        s.absolute()
            .inset(0.0)
            .size_full()
            .z_index(3)
            .apply_if(what().is_none(), |s| s.hide())
    })
}

fn choices(what: Picker, cx: &Cx) -> AnyView {
    let data = cx.data.clone();
    let theme = cx.theme.clone();
    let rows = {
        let data = data.clone();
        let cx = cx.clone();
        Stack::vertical()
            .children_from(
                move || data.choices(what),
                move |known| match known {
                    None => vec![note("Starting the agent…", &cx)],
                    Some((choices, _)) if choices.is_empty() => {
                        vec![note("There is nothing to choose from.", &cx)]
                    }
                    Some((choices, current)) => choices
                        .into_iter()
                        .enumerate()
                        .map(|(at, choice)| {
                            let is_current = current.as_ref() == Some(&choice.id);
                            row(what, at, choice, is_current, &cx)
                        })
                        .collect(),
                },
            )
            .style(|s| s.flex_col().width_full().min_width(0.0))
    };
    let heading = match what {
        Picker::Profile => "New thread with the account",
        Picker::Setting(setting) => setting.name(),
    };
    let heading = dim_label(heading, &theme)
        .style(|s| s.padding_horiz(8.0).padding_vert(4.0).selectable(false));
    let content = Stack::vertical()
        .children((heading, rows))
        .style(|s| s.flex_col().width_full().min_width(0.0).padding(4.0));
    Scroll::new(content)
        .accessible_role(Role::ListBox)
        .accessible_label(title(what))
        .style(move |s| {
            let theme = theme();
            s.width_full()
                .min_width(0.0)
                .max_height_full()
                .border(1.0)
                .border_radius(6.0)
                .border_color(theme.border)
                .background(theme.tool_card_background)
        })
        .into_any()
}

fn note(text: &str, cx: &Cx) -> AnyView {
    dim_label(text, &cx.theme)
        .style(|s| s.padding(8.0).selectable(false))
        .into_any()
}

fn row(
    what: Picker,
    at: usize,
    choice: Choice,
    is_current: bool,
    cx: &Cx,
) -> AnyView {
    let theme = cx.theme.clone();
    let Choice {
        id,
        name,
        description,
    } = choice;
    let sign = Label::new(if is_current { "✓" } else { "" })
        .style(|s| s.width(16.0).flex_shrink(0.0).selectable(false));
    let mut texts = vec![
        Label::new(name.clone())
            .style(|s| s.min_width(0.0).text_wrap().selectable(false))
            .into_any(),
    ];
    let marked = cx.data.clone();
    let is_marked = move || marked.picked_at() == Some(at);
    texts.extend(description.clone().map(|description| {
        let theme = theme.clone();
        let is_marked = is_marked.clone();
        dim_label(description, &theme)
            .style(move |s| {
                // Dim text is not readable on the mark of every theme.
                s.selectable(false)
                    .apply_if(is_marked(), |s| s.color(theme().text))
            })
            .into_any()
    }));
    let texts = Stack::vertical()
        .children(texts)
        .style(|s| s.flex_col().flex_grow(1.0).flex_basis(0.0).min_width(0.0));
    let data = cx.data.clone();
    let pointed = cx.data.clone();
    let selected = is_marked.clone();
    Button::new()
        .children((sign, texts))
        .semantics(move |node| {
            node.set_role(Role::ListBoxOption);
            node.set_label(name.clone());
            node.set_selected(selected());
            if let Some(description) = &description {
                node.set_description(description.clone());
            }
        })
        .on_click(move |_| data.pick(what, &id))
        // The pointer and the arrows move one mark.
        .on_event_cont(listener::PointerEnter, move |_, _| pointed.mark(at))
        .style(move |s| {
            let theme = theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .flex_row()
                .items_start()
                .justify_start()
                .width_full()
                .min_width(0.0)
                .padding_horiz(6.0)
                .apply_if(is_marked(), |s| s.background(theme.active_background))
        })
        .into_any()
}

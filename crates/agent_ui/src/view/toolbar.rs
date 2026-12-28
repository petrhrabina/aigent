//! The row under the message, left of the Send button: what the thread runs with.

use floem::{
    IntoView, ParentView,
    reactive::{SignalGet, SignalWith},
    views::{Decorators, Stack},
};

use super::{context::Cx, parts::dim_label};

pub(crate) fn toolbar(cx: &Cx) -> impl IntoView + use<> {
    let active = cx.data.active;
    let theme = cx.theme.clone();
    // The names of what the thread runs with, which cannot be changed here yet.
    let names = move || {
        active.get().options.with(|options| {
            let options = options.as_ref()?;
            let name = |choices: &[bridge::agent::Choice], id: &str| {
                let choice = choices.iter().find(|choice| choice.id == id);
                choice.map(|choice| choice.name.clone())
            };
            let effort = options.effort.as_deref().unwrap_or_default();
            let names = [
                name(&options.modes, &options.mode),
                name(&options.models, &options.model),
                name(&options.efforts, effort),
            ];
            Some(names.into_iter().flatten().collect::<Vec<_>>().join(" · "))
        })
    };
    Stack::horizontal()
        .children_from(names, move |names| {
            let names = names.filter(|names| !names.is_empty());
            Vec::from_iter(names.map(|names| dim_label(names, &theme)))
        })
        .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0))
}

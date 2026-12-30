//! A button with the chosen value, whose menu offers the others.

use std::rc::Rc;

use gpui_kit::component::{
    Sizable,
    button::Button,
    menu::{DropdownMenu, PopupMenuItem},
};
use gpui_kit::{App, ElementId, IntoElement, SharedString, Window};

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct Choice {
    pub(crate) label: String,
    pub(crate) is_chosen: bool,
    act: Act,
}

impl Choice {
    pub(crate) fn new(
        label: impl Into<String>,
        is_chosen: bool,
        act: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            is_chosen,
            act: Rc::new(act),
        }
    }
}

pub(crate) fn choose(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tooltip: &'static str,
    choices: Vec<Choice>,
) -> impl IntoElement {
    Button::new(id)
        .small()
        .outline()
        .label(label)
        .tooltip(tooltip)
        .dropdown_caret(true)
        .dropdown_menu(move |menu, _, _| {
            choices.iter().fold(menu, |menu, choice| {
                let act = choice.act.clone();
                menu.item(
                    PopupMenuItem::new(choice.label.clone())
                        .checked(choice.is_chosen)
                        .on_click(move |_, window, cx| act(window, cx)),
                )
            })
        })
}

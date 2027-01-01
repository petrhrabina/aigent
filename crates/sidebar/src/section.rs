//! A part of a panel with a title, put together from the menu of the library.

use std::rc::Rc;

use gpui_kit::component::{
    IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    sidebar::{SidebarGroup, SidebarMenu},
};
use gpui_kit::{App, ParentElement, Styled, Window, assets};

/// The switch that makes a list show only archived items.
pub(crate) struct ArchiveToggle {
    pub id: &'static str,
    pub is_on: bool,
    pub toggle: Rc<dyn Fn(&mut App)>,
}

type Create = Rc<dyn Fn(&mut Window, &mut App)>;

/// The button "+".
pub(crate) struct AddButton {
    pub id: &'static str,
    pub tooltip: &'static str,
    pub create: Create,
}

/// A group that has the switch of the archive and the button "+" at the end of its title.
pub(crate) fn group_with_actions(
    title: &'static str,
    archive: ArchiveToggle,
    add: AddButton,
    menu: SidebarMenu,
) -> SidebarGroup<SidebarMenu> {
    let group = SidebarGroup::new(title).suffix(move |_, _| {
        // The title is drawn again and again, each button gets a reference to the same
        // function.
        let (toggle, create) = (archive.toggle.clone(), add.create.clone());
        h_flex()
            .gap_1()
            .child(
                Button::new(archive.id)
                    .ghost()
                    .xsmall()
                    .icon(assets::IconName::Archive)
                    .selected(archive.is_on)
                    .tooltip(if archive.is_on {
                        "Hide archived"
                    } else {
                        "Show archived"
                    })
                    .on_click(move |_, _, cx| toggle(cx)),
            )
            .child(
                Button::new(add.id)
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip(add.tooltip)
                    .on_click(move |_, window, cx| create(window, cx)),
            )
    });
    group.child(menu)
}

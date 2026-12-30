//! The parts of the panel, put together from the menu of the library.

use std::rc::Rc;

use gpui_kit::component::{
    Collapsible, IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    sidebar::{SidebarGroup, SidebarItem, SidebarMenu},
};
use gpui_kit::{App, ElementId, IntoElement, ParentElement, Styled, Window, assets};

/// A part of the panel. `Sidebar` takes items of one type only, the enum joins a menu without a
/// title and a group with one. TS: `SidebarMenu | SidebarGroup`.
#[derive(Clone)]
pub enum Section {
    // `Box` keeps the large value outside of the enum, or each element would take that much space.
    Menu(Box<SidebarMenu>),
    Group(SidebarGroup<SidebarMenu>),
}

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

impl Section {
    pub fn menu(menu: SidebarMenu) -> Self {
        Self::Menu(Box::new(menu))
    }

    pub fn group(title: &'static str, menu: SidebarMenu) -> Self {
        Self::Group(SidebarGroup::new(title).child(menu))
    }

    /// A group that has the switch of the archive and the button "+" at the end of its title.
    pub(crate) fn group_with_actions(
        title: &'static str,
        archive: ArchiveToggle,
        add: AddButton,
        menu: SidebarMenu,
    ) -> Self {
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
        Self::Group(group.child(menu))
    }
}

impl Collapsible for Section {
    fn is_collapsed(&self) -> bool {
        match self {
            Self::Menu(menu) => menu.is_collapsed(),
            Self::Group(group) => group.is_collapsed(),
        }
    }

    fn collapsed(self, collapsed: bool) -> Self {
        match self {
            Self::Menu(menu) => Self::Menu(Box::new(menu.collapsed(collapsed))),
            Self::Group(group) => Self::Group(group.collapsed(collapsed)),
        }
    }
}

impl SidebarItem for Section {
    fn render(
        self,
        id: impl Into<ElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        match self {
            Self::Menu(menu) => menu.render(id, window, cx).into_any_element(),
            Self::Group(group) => group.render(id, window, cx).into_any_element(),
        }
    }
}

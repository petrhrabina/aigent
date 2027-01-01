//! The tab of something where Claude works, a workspace or a thread: its name and the state, which is seen
//! without reading. Both rows of such tabs are made of it.
//!
//! It is the unstyled tab of the kit. That of its `TabBar` takes the focus from the editor with each click and
//! is known only by its index, and a line on its bottom edge has no place in it.

use gpui_kit::assets::IconName;
use gpui_kit::base::Tab;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, spinner::Spinner};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Rems, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div, px, relative,
    rems,
};
use thread::Attention;

/// A longer name is cut on the tab, the tooltip has it whole.
pub(crate) const WIDTH: Rems = rems(12.5);

/// How thick the line of the state on the bottom edge is.
const LINE: Pixels = px(2.);

/// A tab scrolled to the edge of its row can be this far beyond it, as the kit rounds how far it scrolls.
const ROUNDING: Pixels = px(0.1);

/// What is seen on a tab.
pub(crate) struct Look {
    pub(crate) id: SharedString,
    pub(crate) name: SharedString,
    /// What kind of thing it is, when that is not seen from its row.
    pub(crate) icon: Option<IconName>,
    /// What is wrong with it, for a screen reader. The others see a muted name with a warning.
    pub(crate) trouble: Option<&'static str>,
    pub(crate) attention: Option<Attention>,
    pub(crate) is_selected: bool,
}

/// A spinner says that Claude works. On the bottom edge yellow waits for the user, red is an error and faint
/// green "finished while you were not looking".
pub(crate) fn state_tab(look: Look, cx: &App) -> Tab {
    let Look {
        id,
        name,
        icon,
        trouble,
        attention,
        is_selected,
    } = look;
    let theme = cx.theme();
    let (line, state) = match attention {
        None => (None, None),
        Some(Attention::Done) => {
            (Some(theme.success.opacity(0.45)), Some("finished"))
        }
        Some(Attention::Working) => (None, Some("working")),
        Some(Attention::Waiting) => (Some(theme.warning), Some("waits for you")),
        Some(Attention::Failed) => (Some(theme.danger), Some("failed")),
    };
    let spoken = trouble.into_iter().chain(state);
    let spoken = spoken.fold(name.to_string(), |all, it| format!("{all}, {it}"));
    let is_working = attention == Some(Attention::Working);
    let line = line.map(|color| {
        div()
            .id(SharedString::from(format!("line-{id}")))
            .test_support()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(LINE)
            .bg(color)
    });
    let spinner = SharedString::from(format!("spinner-{id}"));

    Tab::new(id)
        .accessibility_label(spoken)
        .selected(is_selected)
        .relative()
        .flex_shrink_0()
        .justify_start()
        .h_full()
        .max_w(WIDTH)
        .gap_1p5()
        .px_2()
        .text_sm()
        .line_height(relative(1.25))
        .border_r_1()
        .border_color(theme.border)
        .cursor_pointer()
        .text_color(theme.tab_foreground)
        .hover(|this| this.bg(theme.secondary_hover))
        .when(is_selected, |this| {
            this.bg(theme.background).text_color(theme.foreground)
        })
        .when(trouble.is_some(), |this| {
            this.text_color(theme.muted_foreground)
                .child(Icon::new(IconName::TriangleAlert).xsmall())
        })
        .when(is_working, |this| {
            let spinner = div().id(spinner).test_support().flex_shrink_0();
            this.child(spinner.child(Spinner::new().xsmall()))
        })
        .children(icon.map(|it| Icon::new(it).xsmall().flex_shrink_0()))
        .child(div().min_w_0().truncate().child(name))
        .children(line)
}

/// How a row of tabs is scrolled.
pub(crate) struct Strip<T> {
    scroll: ScrollHandle,
    /// For which tab, for how many of them and in how large a window it was scrolled the last time.
    revealed: Option<(Option<T>, usize, Pixels, Pixels)>,
    /// Which tab was the selected one in the last frame.
    index: Option<usize>,
}

impl<T: PartialEq> Strip<T> {
    pub(crate) fn new() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            revealed: None,
            index: None,
        }
    }

    /// Scrolls the row so that the selected tab is seen. Only when another one was selected, a tab was added
    /// or the window or its letters have another size, or the row would run away under the user's hand.
    ///
    /// One that is whole stays so, whatever grows beside the row or in it, such as the name of a branch.
    pub(crate) fn reveal(
        &mut self,
        selected: Option<T>,
        tabs: &[T],
        window: &Window,
    ) {
        let width = window.viewport_size().width;
        let index = tabs.iter().position(|it| Some(it) == selected.as_ref());
        let now = Some((selected, tabs.len(), width, window.rem_size()));
        let was_whole = self.index.is_some_and(|it| self.is_whole(it));
        if let Some(index) = index
            && (was_whole || self.revealed != now)
        {
            self.scroll.scroll_to_item(index);
        }
        self.revealed = now;
        self.index = index;
    }

    /// Was the tab whole in the last frame, and has the user not scrolled it away since?
    fn is_whole(&self, index: usize) -> bool {
        let (row, offset) = (self.scroll.bounds(), self.scroll.offset().x);
        self.scroll.bounds_for_item(index).is_some_and(|tab| {
            tab.left() + offset >= row.left() - ROUNDING
                && tab.right() + offset <= row.right() + ROUNDING
        })
    }

    /// The tabs next to each other. When they do not fit, they scroll.
    pub(crate) fn draw(
        &self,
        id: &'static str,
        label: &'static str,
        tabs: impl IntoIterator<Item = AnyElement>,
        cx: &App,
    ) -> Div {
        // The line on the left is on the wrapper. On the scrolled row it would shift by its width the tab
        // that the row is to show whole.
        h_flex()
            .h_full()
            .min_w_0()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .id(id)
                    .test_support()
                    .role(Role::TabList)
                    .aria_label(label)
                    .h_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.scroll)
                    .children(tabs),
            )
    }
}

/// Why there are no tabs, a click reads them again.
pub(crate) fn retry<A: Fn(&ClickEvent, &mut Window, &mut App) + 'static>(
    id: &'static str,
    error: &dyn std::error::Error,
    act: A,
    cx: &App,
) -> impl IntoElement + use<A> {
    h_flex()
        .id(id)
        .test_support()
        .min_w_0()
        .gap_1()
        .px_2()
        .text_sm()
        .cursor_pointer()
        .text_color(cx.theme().danger)
        .child(Icon::new(IconName::TriangleAlert).xsmall().flex_shrink_0())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(format!("{error}, click to retry")),
        )
        // In the title bar a press would begin to move the window.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(act)
}

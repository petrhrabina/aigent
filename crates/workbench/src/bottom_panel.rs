//! The bottom panel: the tabs of the terminals and the selected one.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::Workbench;
use crate::actions::{NewTerminal, ToggleBottom};

impl Workbench {
    pub(crate) fn bottom_panel(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.state.read(cx);
        let theme = cx.theme();
        let terminals = state.terminals.items();
        let selected = state.terminal.as_ref();
        let selected = terminals.iter().position(|it| Some(&it.id) == selected);
        let ids: Vec<_> = terminals.iter().map(|it| it.id.clone()).collect();

        let tabs = terminals.iter().enumerate().map(|(ix, terminal)| {
            let (closing, id) = (self.state.clone(), terminal.id.clone());
            Tab::new()
                .label(terminal.title.clone())
                .prefix(Icon::new(IconName::SquareTerminal).xsmall().ml_2())
                .suffix(
                    Button::new(("close-terminal", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Close the terminal")
                        .mr_1()
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            closing.update(cx, |state, cx| {
                                state.close_terminal(id.clone(), cx)
                            });
                        }),
                )
        });
        let selecting = self.state.clone();
        let buttons = h_flex()
            .gap_0p5()
            .px_1()
            .child(
                Button::new("new-terminal")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip("New terminal")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(NewTerminal), cx)
                    }),
            )
            .child(
                Button::new("hide-bottom")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronDown)
                    .tooltip("Hide the panel")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(ToggleBottom), cx)
                    }),
            );

        v_flex()
            .size_full()
            .border_t_1()
            .border_color(theme.border)
            .child(
                TabBar::new("terminal-tabs")
                    .w_full()
                    .when_some(selected, TabBar::selected_index)
                    .on_click(move |ix, _, cx| {
                        if let Some(id) = ids.get(*ix).cloned() {
                            selecting.update(cx, |state, cx| {
                                state.select_terminal(id, cx)
                            });
                        }
                    })
                    .children(tabs)
                    .suffix(buttons),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(self.terminal.clone()),
            )
    }
}

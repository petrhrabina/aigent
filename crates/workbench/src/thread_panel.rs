//! The panel on the right: one thread. The header has its name, the archive and the closing of the
//! panel, below it is the conversation.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement, Styled, TestSupportExt,
    Window, div,
};

use crate::{Workbench, kept};

impl Workbench {
    pub(crate) fn thread_panel(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.state.read(cx);
        let theme = cx.theme();
        let id = state.selected_thread.as_ref();
        // A thread that has just been made need not be in the list yet, the loaded conversation has
        // its name too.
        let listed = id.and_then(|id| state.find_thread(id, cx));
        let loaded = state.conversation(cx).map(|detail| &detail.thread);
        let thread = listed.or(loaded.filter(|it| Some(&it.id) == id));
        let title =
            thread.map_or_else(|| "Thread".to_string(), |it| it.title.clone());

        // The workspace is not here, it is seen in the sidebar and in the field of the palette.
        let breadcrumb = h_flex()
            .id("thread-title")
            .test_support()
            .flex_1()
            .min_w_0()
            .gap_1()
            .text_sm()
            .child(div().min_w_0().truncate().font_medium().child(title));
        let closing = self.state.clone();
        let header = h_flex()
            .w_full()
            .h_9()
            .flex_shrink_0()
            .gap_2()
            .pl_3()
            .pr_2()
            .border_b_1()
            .border_color(theme.border)
            .child(breadcrumb)
            .child(self.thread.read(cx).actions(cx))
            .child(
                Button::new("close-thread-panel")
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .tooltip("Close the panel")
                    .on_click(move |_, _, cx| {
                        closing.update(cx, window::WindowState::close_thread_panel);
                    }),
            );

        v_flex()
            .id("thread-panel")
            .test_support()
            .size_full()
            .min_w_0()
            .border_l_1()
            .border_color(theme.border)
            .child(header)
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .child(kept(&self.thread, window)),
            )
    }
}

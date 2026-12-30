//! The panel on the right: one thread. The header has its project and name, the move to a project,
//! the archive and the closing of the panel, below it is the conversation.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div,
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
        let project = thread.and_then(|it| state.project_of(it, cx));

        // The workspace is not here, it is seen in the sidebar and in the field of the palette.
        let breadcrumb = h_flex()
            .id("thread-title")
            .test_support()
            .flex_1()
            .min_w_0()
            .gap_1()
            .text_sm()
            .children(project.map(|project| {
                let (opening, id) = (self.state.clone(), project.id.clone());
                h_flex()
                    .id("thread-project")
                    .test_support()
                    .flex_shrink_0()
                    .max_w_40()
                    .gap_1()
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|this| this.text_color(theme.foreground))
                    .child(div().truncate().child(project.name.clone()))
                    .child(Icon::new(IconName::ChevronRight).xsmall())
                    .on_click(move |_, _, cx| {
                        opening.update(cx, |state, cx| {
                            state.open_project(id.clone(), cx);
                        });
                    })
            }))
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

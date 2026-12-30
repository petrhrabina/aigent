//! The look of the dock with terminals: that of the kit, but for the line between two of them, whose
//! colour is a setting.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::ResizeHandleContext;
use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockAreaRenderer, DockContext, DockPlacement, DockSkin,
    NodeId, PanelState, PanelStyle, TabGroupRenderer,
};
use gpui_kit::{
    AnyElement, App, AppContext, Axis, Div, Entity, Hsla, IntoElement, Pixels,
    Stateful, Styled, Window, div, px,
};

pub(crate) struct Skin {
    kit: Rc<DockSkin>,
    line: Cell<Hsla>,
}

impl Skin {
    /// An empty dock with this look.
    pub(crate) fn dock_area(
        line: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) -> (Entity<DockArea>, Rc<Self>) {
        let mut skin = None;
        let area = cx.new(|cx| {
            let this = Rc::new(Self {
                kit: DockSkin::new(cx),
                line: Cell::new(line),
            });
            skin = Some(this.clone());
            DockArea::new("terminals", None, window, cx).with_renderer(this)
        });
        let skin = skin.expect("the area is made before this");
        skin.kit.set_panel_style(PanelStyle::TabBar, cx);
        skin.kit.set_toggle_button_visible(false, cx);
        (area, skin)
    }

    /// Returns whether it is another one.
    pub(crate) fn set_line(&self, line: Hsla) -> bool {
        self.line.replace(line) != line
    }
}

impl DockAreaRenderer for Skin {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.kit.frame(window, cx)
    }

    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.kit.split_frame(node, axis, window, cx)
    }

    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.kit.center_frame(window, cx)
    }

    fn render_split_handle(
        &self,
        handle: &ResizeHandleContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<AnyElement> {
        let line = div().flex_none().bg(self.line.get());
        let line = match handle.axis() {
            Axis::Horizontal => line.w(px(1.)).h_full(),
            Axis::Vertical => line.h(px(1.)).w_full(),
        };
        Some(line.into_any_element())
    }

    fn closed_dock_extent(&self, placement: DockPlacement) -> Pixels {
        self.kit.closed_dock_extent(placement)
    }

    fn render_dock(
        &self,
        dock: &DockContext,
        content: AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.kit.render_dock(dock, content, window, cx)
    }

    fn build_placeholder(
        &self,
        state: &PanelState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<dyn BasePanelView>> {
        self.kit.build_placeholder(state, window, cx)
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        self.kit.tab_group_renderer()
    }
}

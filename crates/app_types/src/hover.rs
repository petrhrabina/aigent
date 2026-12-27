use floem::{
    peniko::kurbo::Rect,
    reactive::{RwSignal, Scope},
    text::AttrsList,
    views::editor::id::EditorId,
};
use rpc::buffer::BufferId;

#[derive(Clone)]
pub enum MarkdownContent {
    /// Text and its attributes.
    Text(String, AttrsList),
    Image {
        url: String,
        title: String,
    },
    Separator,
}

#[derive(Clone)]
pub struct HoverData {
    pub active: RwSignal<bool>,
    pub offset: RwSignal<usize>,
    pub editor_id: RwSignal<EditorId>,
    /// The file it is of, as a preview's editor takes one after the other.
    pub buffer_id: RwSignal<Option<BufferId>>,
    pub content: RwSignal<Vec<MarkdownContent>>,
    pub layout_rect: RwSignal<Rect>,
}

impl HoverData {
    pub fn new(cx: Scope) -> Self {
        Self {
            active: cx.create_rw_signal(false),
            offset: cx.create_rw_signal(0),
            content: cx.create_rw_signal(Vec::new()),
            editor_id: cx.create_rw_signal(EditorId::next()),
            buffer_id: cx.create_rw_signal(None),
            layout_rect: cx.create_rw_signal(Rect::ZERO),
        }
    }
}

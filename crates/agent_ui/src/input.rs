//! The inputs of the panel, as an interface the host can fill with its own editor widget.

use std::{ops::Range, rc::Rc};

use floem::{
    AnyView, IntoView,
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
};

/// Replaces a part of a text, in bytes.
type Replace = Rc<dyn Fn(Range<usize>, &str)>;

/// The message input as the panel sees it.
///
/// A host with its own editor widget builds one of these around it and
/// routes the keys itself: Enter to
/// [`on_enter`](crate::AgentPanelData::on_enter)`(shift)`, Escape to
/// [`on_escape`](crate::AgentPanelData::on_escape) and what is written to
/// [`on_text`](crate::AgentPanelData::on_text); when they return `false` the key belongs
/// to the widget.
#[derive(Clone)]
pub struct InputHandle {
    /// Builds the input view. Called once, when the panel view is built.
    pub view: Rc<dyn Fn() -> AnyView>,
    /// The current text. Must be reactive: when called inside an effect or
    /// a style closure it has to subscribe to changes of the text (the Send
    /// button uses it to know whether the input is empty).
    pub text: Rc<dyn Fn() -> String>,
    /// Replaces the text.
    pub set: Rc<dyn Fn(&str)>,
    /// The place of the caret in the text, in bytes. Reactive like the text.
    pub caret: Rc<dyn Fn() -> usize>,
    /// Replaces a part of the text and puts the caret behind it.
    pub replace: Replace,
    /// Moves the keyboard focus into the input.
    pub focus: Rc<dyn Fn()>,
}

impl std::fmt::Debug for InputHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputHandle").finish_non_exhaustive()
    }
}

impl InputHandle {
    /// An input without a view whose text is `text`: for tests, and for
    /// hosts that show the input somewhere else. The caret is always at its end.
    pub fn from_signal(text: RwSignal<String>) -> Self {
        Self {
            view: Rc::new(|| floem::views::Empty::new().into_any()),
            text: Rc::new(move || text.get()),
            set: Rc::new(move |new| text.set(new.to_string())),
            caret: Rc::new(move || text.with(String::len)),
            replace: Rc::new(move |range, new| {
                text.update(|text| text.replace_range(range, new))
            }),
            focus: Rc::new(|| {}),
        }
    }
}

//! The inputs of the panel, as an interface the host can fill with its own editor widget.

use std::rc::Rc;

use floem::{
    AnyView, IntoView,
    reactive::{RwSignal, SignalGet, SignalUpdate},
};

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
    /// hosts that show the input somewhere else.
    pub fn from_signal(text: RwSignal<String>) -> Self {
        Self {
            view: Rc::new(|| floem::views::Empty::new().into_any()),
            text: Rc::new(move || text.get()),
            set: Rc::new(move |new| text.set(new.to_string())),
            focus: Rc::new(|| {}),
        }
    }
}

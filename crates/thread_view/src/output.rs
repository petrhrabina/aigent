//! What a tool was called with and what it has returned. A long text is cut, and all of it opens in an
//! editor, which draws only the lines in sight.

use std::rc::Rc;

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{ActiveTheme, Sizable, button::Button, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement,
    Pixels, Styled, px,
};
use ui::code;

/// The most lines and letters in a line that are shown at once.
const LINES: usize = 40;
const LETTERS: usize = 1_000;

const HEIGHT: Pixels = px(320.);

/// Which part of a long text is shown.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Part {
    /// Of a file and of what a tool was called with.
    Start,
    /// What a command says in the end is mostly its result.
    End,
}

/// Is called before the user opens or closes something, while the list still knows where it is.
pub(crate) type OnToggle = Rc<dyn Fn(&mut App)>;

/// The state of one such text.
pub(crate) struct Output {
    /// All of it, once the user asks for it.
    whole: Option<Entity<EditorState>>,
    on_toggle: OnToggle,
}

impl Output {
    pub(crate) fn new(on_toggle: OnToggle) -> Self {
        Self {
            whole: None,
            on_toggle,
        }
    }

    pub(crate) fn close(&mut self) {
        self.whole = None;
    }

    /// `of` finds this state in its view, `id` is unique in it.
    pub(crate) fn element<V: 'static>(
        &self,
        id: &'static str,
        (text, language, part): (&str, &str, Part),
        of: fn(&mut V) -> &mut Self,
        cx: &Context<V>,
    ) -> AnyElement {
        let on_toggle = self.on_toggle.clone();
        // The name of the language is shown, and this one says nothing.
        let language = if language == "text" { "" } else { language };
        if let Some(whole) = &self.whole {
            return v_flex()
                .w_full()
                .gap_1()
                .items_start()
                .child(
                    Editor::new(whole)
                        .readonly(true)
                        .w_full()
                        .h(HEIGHT)
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(cx.theme().mono_font_size),
                )
                .child(
                    Button::new((id, 1usize))
                        .xsmall()
                        .outline()
                        .label("Show less")
                        .tooltip("Show only a part of the text")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            on_toggle(cx);
                            of(view).close();
                            cx.notify();
                        })),
                )
                .into_any_element();
        }

        let (shown, count) = cut(text, part);
        let Some(count) = count else {
            return code(id.to_string(), language, &shown).into_any_element();
        };
        let (all, name) = (text.to_string(), language.to_string());
        let button = Button::new((id, 0usize))
            .xsmall()
            .outline()
            .label(format!("Show all {count} lines"))
            .tooltip("Show the whole text, not only a part of it")
            .on_click(cx.listener(move |view, _, window, cx| {
                on_toggle(cx);
                let whole = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language(name.clone())
                        .line_number(true)
                        .soft_wrap(false)
                        .default_value(all.clone())
                });
                of(view).whole = Some(whole);
                cx.notify();
            }));
        let text = code(id.to_string(), language, &shown);
        v_flex()
            .w_full()
            .gap_1()
            .items_start()
            .map(|this| match part {
                Part::Start => this.child(text).child(button),
                Part::End => this.child(button).child(text),
            })
            .into_any_element()
    }
}

/// The part that is shown, and the number of all lines when it is not the whole text.
fn cut(text: &str, part: Part) -> (String, Option<usize>) {
    let count = text.lines().count();
    let is_long = text.lines().any(|line| line.len() > LETTERS);
    if count <= LINES && !is_long {
        return (text.to_string(), None);
    }
    let skipped = match part {
        Part::Start => 0,
        Part::End => count.saturating_sub(LINES),
    };
    let lines = text.lines().skip(skipped).take(LINES);
    let lines = lines.map(|line| match line.char_indices().nth(LETTERS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    });
    (lines.collect::<Vec<_>>().join("\n"), Some(count))
}

#[cfg(test)]
mod tests {
    use super::{LETTERS, Part, cut};

    #[test]
    fn long_text_is_cut_from_the_right_side() {
        assert_eq!(cut("a\nb", Part::End), ("a\nb".to_string(), None));

        let numbers = |range: std::ops::Range<usize>| {
            let lines: Vec<_> = range.map(|it| it.to_string()).collect();
            lines.join("\n")
        };
        let text = numbers(0..100);
        assert_eq!(cut(&text, Part::Start), (numbers(0..40), Some(100)));
        assert_eq!(cut(&text, Part::End), (numbers(60..100), Some(100)));

        let (shown, count) = cut(&"ž".repeat(2_000), Part::Start);
        assert_eq!((shown.chars().count(), count), (LETTERS + 1, Some(1)));
    }
}

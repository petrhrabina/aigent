//! How large a file the editor takes. Measured by `cargo run --release -p workbench --example large`,
//! why they are so is in `docs/products/editor.md`.

use std::rc::Rc;

use gpui_kit::component::input::InputHighlighterFactory;

const MB: usize = 1024 * 1024;

/// Up to here a whole file is read again within a second after a letter, in the background. A larger
/// one would hold a core for seconds, and its colours would come late.
const WITH_COLOURS: usize = 5 * MB;

/// Up to here a letter is drawn in the next frame of the screen.
const WITH_EDITS: usize = 50 * MB;

/// A file that is too large for something that the editor does with the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLarge {
    /// Its size, rounded up.
    pub megabytes: usize,
    /// For edits too, not only for colours.
    pub is_read_only: bool,
}

impl TooLarge {
    pub(crate) fn of(length: usize) -> Option<Self> {
        (length > WITH_COLOURS).then(|| Self {
            megabytes: length.div_ceil(MB),
            is_read_only: length > WITH_EDITS,
        })
    }
}

/// Makes no colours. The kit has a switch only for its languages, and the one of the file is still to
/// say how it is edited.
pub(crate) fn no_colours() -> InputHighlighterFactory {
    Rc::new(|_| None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_larger_file_loses_its_colours_and_then_the_edits() {
        let of =
            |length| TooLarge::of(length).map(|it| (it.megabytes, it.is_read_only));
        assert_eq!(of(0), None);
        assert_eq!(of(5 * MB), None);
        assert_eq!(of(5 * MB + 1), Some((6, false)));
        assert_eq!(of(50 * MB), Some((50, false)));
        assert_eq!(of(50 * MB + 1), Some((51, true)));
    }
}

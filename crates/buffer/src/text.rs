//! The text of an open file by the changes that it is told of.

use floem_rope::{Rope, RopeDelta};

use crate::OutOfStep;

/// The text and the number of its last change.
#[derive(Clone, Debug)]
pub struct Text {
    rope: Rope,
    rev: u64,
    /// Whether an edit was refused since the text was last known to be that of the editor.
    is_out_of_step: bool,
}

impl Text {
    /// The text after the change `rev`.
    #[must_use]
    pub fn new(rope: Rope, rev: u64) -> Self {
        Self {
            rope,
            rev,
            is_out_of_step: false,
        }
    }

    #[must_use]
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    #[must_use]
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Makes the edits of one change, each in the text after the one before it. `rev` is the number
    /// of the change, by one greater than that of the last one.
    ///
    /// # Errors
    ///
    /// [`OutOfStep`] when it is not the next change or an edit does not fit the text. The text
    /// stays as it was.
    pub fn update(
        &mut self,
        deltas: &[RopeDelta],
        rev: u64,
    ) -> Result<(), OutOfStep> {
        let mut rope = self.rope.clone();
        let fits = self.rev + 1 == rev
            && deltas.iter().all(|delta| {
                let fits = can_follow(delta, &rope);
                if fits {
                    rope = delta.apply(&rope);
                }
                fits
            });
        if !fits {
            return Err(OutOfStep);
        }
        self.rope = rope;
        self.rev = rev;
        Ok(())
    }

    /// Says that an edit was refused, and returns whether that is news. The edits that come before
    /// the whole text does are refused too.
    pub fn falls_out_of_step(&mut self) -> bool {
        !std::mem::replace(&mut self.is_out_of_step, true)
    }

    /// Takes the whole text of the editor in place of its own, and returns that as an edit.
    pub fn replace(&mut self, text: &str, rev: u64) -> RopeDelta {
        let before = self.rope.len();
        *self = Self::new(Rope::from(text), rev);
        RopeDelta::simple_edit(.., self.rope.clone(), before)
    }
}

/// Whether the delta was made for a text of this length and cuts no character of it. Applying
/// another one would panic or make a mess.
fn can_follow(delta: &RopeDelta, rope: &Rope) -> bool {
    let (interval, new_len) = delta.summary();
    let (start, end) = interval.start_end();
    let base_len = delta.new_document_len() + (end - start) - new_len;
    base_len == rope.len()
        && rope.is_codepoint_boundary(start)
        && rope.is_codepoint_boundary(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` in place of the bytes `range` of a text of `len` bytes.
    fn edit(range: std::ops::Range<usize>, text: &str, len: usize) -> RopeDelta {
        RopeDelta::simple_edit(range, Rope::from(text), len)
    }

    #[test]
    fn an_edit_that_does_not_follow_the_text_changes_nothing() {
        let mut text = Text::new(Rope::from("héllo"), 1);
        let now = |text: &Text| (text.rope().to_string(), text.rev());
        // Two edits of one change, the second in the text after the first.
        let both = [edit(0..1, "J", 6), edit(6..6, "!", 6)];
        assert_eq!(text.update(&both, 2), Ok(()));
        assert_eq!(now(&text), ("Jéllo!".to_string(), 2));

        let fits = || edit(0..0, "x", 7);
        for (what, deltas, rev) in [
            ("a repeated one", vec![fits()], 2),
            ("one after a lost one", vec![fits()], 4),
            ("one of a longer text", vec![edit(0..0, "x", 8)], 3),
            ("one of a shorter text", vec![edit(0..0, "x", 6)], 3),
            ("a cut character", vec![edit(2..3, "", 7)], 3),
            ("a wrong second edit", vec![fits(), fits()], 3),
        ] {
            assert_eq!(text.update(&deltas, rev), Err(OutOfStep), "{what}");
            assert_eq!(now(&text), ("Jéllo!".to_string(), 2), "{what}");
        }
        assert!(text.falls_out_of_step());
        assert!(!text.falls_out_of_step(), "it is told once");
        let whole = text.replace("all of it", 9);
        assert_eq!(whole.apply(&Rope::from("Jéllo!")).to_string(), "all of it");
        assert_eq!(text.update(&[edit(0..3, "each", 9)], 10), Ok(()));
        assert_eq!(now(&text), ("each of it".to_string(), 10));
        assert!(text.falls_out_of_step(), "the next time is news again");
    }
}

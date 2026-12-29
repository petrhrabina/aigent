//! What a drag selects that began with a double or a triple click: whole words or lines, and never
//! less than what the click has selected.

/// The selection from the unit the drag began in to the one it has come to, each with its start
/// and end. The first goes along whole, whichever way the drag goes.
pub(crate) fn selected(first: (usize, usize), to: (usize, usize)) -> (usize, usize) {
    if to.0 < first.0 {
        (first.1, to.0)
    } else {
        (first.0, to.1.max(first.1))
    }
}

#[cfg(test)]
mod tests {
    use super::selected;

    #[test]
    fn a_drag_keeps_the_word_it_began_in() {
        assert_eq!(selected((6, 10), (6, 10)), (6, 10), "no move");
        assert_eq!(selected((6, 10), (11, 16)), (6, 16), "forward");
        assert_eq!(selected((6, 10), (0, 5)), (10, 0), "back");
        assert_eq!(selected((6, 10), (8, 8)), (6, 10), "within");
    }
}

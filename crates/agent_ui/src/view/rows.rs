//! Where the rows of a long column are, of which only those near the viewport are laid out.

use std::ops::Range;

use crate::turns::{RowId, ScrollPlace};

/// The height a row is taken to have until it is laid out.
const ESTIMATE: f64 = 80.0;

/// The rows of a column with their heights.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    rows: Vec<(RowId, f64)>,
    /// How far the first row is from the top of the column. When a row above the viewport turns
    /// out to have another height than it was taken to have, this takes the difference, so that
    /// what shows stays without a scroll, which would end the one the user makes. It is zero
    /// when the first row is laid out.
    start: f64,
    /// The place the viewport was put to, or was found at after the user scrolled.
    place: Option<ScrollPlace>,
    /// The viewport is at `place`, or was until rows changed.
    is_there: bool,
}

/// What to lay out and where.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Plan {
    /// The rows to lay out.
    pub(crate) range: Range<usize>,
    /// The space for the rows before them.
    pub(crate) before: f64,
    /// The space for the rows after them.
    pub(crate) after: f64,
    /// Where to scroll to, when the viewport is not where it should be. Infinite for the end.
    pub(crate) scroll: Option<f64>,
    /// The end shows, be it the place or not.
    pub(crate) is_end: bool,
}

impl Rows {
    /// Takes the rows there are now. Those that stay keep their heights.
    pub(crate) fn set(&mut self, ids: impl ExactSizeIterator<Item = RowId> + Clone) {
        let same = ids
            .clone()
            .zip(&self.rows)
            .take_while(|(new, (old, _))| new == old)
            .count();
        if same == self.rows.len() {
            // The usual change: rows are added to the end.
            self.rows.extend(ids.skip(same).map(|id| (id, ESTIMATE)));
            return;
        }
        let known: std::collections::HashMap<RowId, f64> =
            self.rows.iter().copied().collect();
        self.rows = ids
            .map(|id| (id, known.get(&id).copied().unwrap_or(ESTIMATE)))
            .collect();
    }

    /// Notes the height a row was laid out with. Returns whether it is another one.
    pub(crate) fn measured(&mut self, id: RowId, height: f64) -> bool {
        // It is one of the last, mostly.
        let row = self.rows.iter_mut().rev().find(|(of, _)| *of == id);
        match row {
            Some((_, known)) if (*known - height).abs() > 0.1 => {
                *known = height;
                true
            }
            _ => false,
        }
    }

    fn height(&self, range: Range<usize>) -> f64 {
        self.rows[range].iter().map(|(_, height)| height).sum()
    }

    /// The row at `y` and how much of it is above.
    fn at(&self, y: f64) -> Option<(usize, f64)> {
        let mut top = self.start;
        for (index, (_, height)) in self.rows.iter().enumerate() {
            if y < top + height {
                return Some((index, (y - top).max(0.0)));
            }
            top += height;
        }
        let last = self.rows.len().checked_sub(1)?;
        Some((last, self.rows[last].1))
    }

    /// The user has scrolled to `y`, which `is_end` or not. Returns the place that is.
    pub(crate) fn scrolled(&mut self, y: f64, is_end: bool) -> ScrollPlace {
        let place = match self.at(y) {
            Some((index, above)) if !is_end => {
                ScrollPlace::At(self.rows[index].0, above)
            }
            _ => ScrollPlace::End,
        };
        self.place = Some(place);
        self.is_there = true;
        place
    }

    /// What to lay out so that the viewport, which starts at `y` and is `height` high, shows
    /// `place`.
    pub(crate) fn plan(&mut self, place: ScrollPlace, y: f64, height: f64) -> Plan {
        if self.place != Some(place) {
            self.place = Some(place);
            self.is_there = false;
        }
        let anchor = match place {
            ScrollPlace::End => None,
            ScrollPlace::At(id, above) => self
                .rows
                .iter()
                .position(|(of, _)| *of == id)
                .map(|index| (index, above)),
        };
        let Some((index, above)) = anchor else {
            return self.plan_end(y, height);
        };
        let len = self.rows.len();
        let wanted = self.height(0..index) + above;
        self.start = if self.is_there { y - wanted } else { 0.0 };
        let mut range = self.near(self.start + wanted, height);
        let before = self.start + self.height(0..range.start);
        if range.start == 0 || before <= 0.0 {
            // There is no space before the first row that could take a difference.
            self.start = 0.0;
            range = self.near(wanted, height);
        }
        let to = self.start + wanted;
        if to + height > self.start + self.height(0..len) + 0.5 {
            // There is less after it than the viewport has room for.
            return self.plan_end(y, height);
        }
        let scroll = ((to - y).abs() > 0.5).then_some(to);
        self.is_there = scroll.is_none();
        self.planned(range, scroll, false)
    }

    fn plan_end(&mut self, y: f64, height: f64) -> Plan {
        self.start = 0.0;
        let total = self.height(0..self.rows.len());
        let range = self.near(total - height, height);
        let scroll = (y + height + 0.5 < total).then_some(f64::INFINITY);
        self.planned(range, scroll, true)
    }

    fn planned(
        &self,
        range: Range<usize>,
        scroll: Option<f64>,
        is_end: bool,
    ) -> Plan {
        Plan {
            before: self.start + self.height(0..range.start),
            after: self.height(range.end..self.rows.len()),
            range,
            scroll,
            is_end,
        }
    }

    /// The rows in a viewport of `height` at `y`, and one such viewport around it.
    fn near(&self, y: f64, height: f64) -> Range<usize> {
        let first = self.at(y - height).map_or(0, |(index, _)| index);
        let last = self.at(y + 2.0 * height).map_or(0, |(index, _)| index + 1);
        first..last.max(first)
    }
}

#[cfg(test)]
mod tests {
    use super::{ESTIMATE, Rows};
    use crate::{
        transcript::EntryId,
        turns::{RowId, ScrollPlace},
    };

    fn row(id: u64) -> RowId {
        RowId::Entry(EntryId(id))
    }

    const VIEW: f64 = 400.0;

    fn rows(count: u64) -> Rows {
        let mut rows = Rows::default();
        rows.set((0..count).map(row).collect::<Vec<_>>().into_iter());
        rows
    }

    #[test]
    fn the_end_is_shown_and_little_else_is_laid_out() {
        let mut rows = rows(10_000);
        let plan = rows.plan(ScrollPlace::End, 0.0, VIEW);
        assert_eq!(plan.scroll, Some(f64::INFINITY));
        assert_eq!(plan.range.end, 10_000);
        assert!(plan.range.len() < 20, "{plan:?}");
        assert_eq!(plan.after, 0.0);
        let total = plan.before + plan.range.len() as f64 * ESTIMATE;
        assert_eq!(total, 10_000.0 * ESTIMATE);
        // There, it stays until something is added.
        let plan = rows.plan(ScrollPlace::End, total - VIEW, VIEW);
        assert_eq!(plan.scroll, None);
        rows.set((0..10_001).map(row).collect::<Vec<_>>().into_iter());
        let plan = rows.plan(ScrollPlace::End, total - VIEW, VIEW);
        assert_eq!(plan.scroll, Some(f64::INFINITY));
    }

    #[test]
    fn a_height_above_that_was_not_known_moves_nothing_that_shows() {
        let mut rows = rows(1000);
        let y = 500.0 * ESTIMATE + 10.0;
        let place = rows.scrolled(y, false);
        assert_eq!(place, ScrollPlace::At(row(500), 10.0));
        let before = rows.plan(place, y, VIEW);
        assert!(rows.measured(row(499), 300.0));
        assert!(!rows.measured(row(499), 300.0));
        let plan = rows.plan(place, y, VIEW);
        assert_eq!(plan.scroll, None);
        let difference = 300.0 - ESTIMATE;
        let above =
            |start: usize, before: f64| before + (500 - start) as f64 * ESTIMATE;
        assert_eq!(
            above(plan.range.start, plan.before) + difference,
            above(before.range.start, before.before),
            "the space above took the difference"
        );
    }

    #[test]
    fn at_the_first_row_the_space_is_given_back() {
        let mut rows = rows(100);
        let y = 20.0 * ESTIMATE;
        let place = rows.scrolled(y, false);
        rows.measured(row(18), 10.0);
        rows.plan(place, y, VIEW);
        // The rows are lower than they were thought to be, so the first is not at the top.
        let y = 2.0 * ESTIMATE;
        let place = rows.scrolled(y, false);
        let plan = rows.plan(place, y, VIEW);
        assert_eq!((plan.range.start, plan.before), (0, 0.0));
        let ScrollPlace::At(RowId::Entry(EntryId(index)), above) = place else {
            panic!("{place:?}");
        };
        assert_eq!(plan.scroll, Some(index as f64 * ESTIMATE + above));
    }

    #[test]
    fn a_place_that_was_kept_is_scrolled_to() {
        let mut rows = rows(1000);
        let place = ScrollPlace::At(row(700), 5.0);
        let plan = rows.plan(place, 0.0, VIEW);
        assert_eq!(plan.scroll, Some(700.0 * ESTIMATE + 5.0));
        assert!(plan.range.contains(&700));
        // A row that is gone cannot be, so it is the end.
        let gone = ScrollPlace::At(row(5000), 5.0);
        assert_eq!(rows.plan(gone, 0.0, VIEW).scroll, Some(f64::INFINITY));
    }

    #[test]
    fn no_rows_are_no_trouble() {
        let mut rows = rows(0);
        let plan = rows.plan(ScrollPlace::End, 0.0, VIEW);
        assert_eq!((plan.range, plan.scroll), (0..0, None));
        assert_eq!(rows.scrolled(0.0, false), ScrollPlace::End);
    }
}

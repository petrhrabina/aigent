//! Where a preview tab has been, as the history of a browser's tab.

use app_types::markdown_preview::MarkdownPreviewSource;
use markdown_view::ScrollPlace;

/// A stop in the history of a tab.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Visit {
    pub source: MarkdownPreviewSource,
    /// Where in it to scroll. `None` leaves it to the view: the start, or where the editor of
    /// the source is.
    pub place: Option<ScrollPlace>,
}

/// The stops of a tab and the one it is at. There is always one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct History {
    visits: Vec<Visit>,
    at: usize,
}

impl History {
    pub(crate) fn new(visit: Visit) -> Self {
        Self {
            visits: vec![visit],
            at: 0,
        }
    }

    pub(crate) fn now(&self) -> &Visit {
        &self.visits[self.at]
    }

    /// What the tab was opened for.
    pub(crate) fn origin(&self) -> &MarkdownPreviewSource {
        &self.visits[0].source
    }

    /// Goes to `visit` from the current stop, which was left scrolled by `offset`. What was
    /// ahead is forgotten.
    pub(crate) fn go(&mut self, visit: Visit, offset: f64) {
        if *self.now() == visit {
            return;
        }
        self.leave(offset);
        self.visits.truncate(self.at + 1);
        self.visits.push(visit);
        self.at += 1;
    }

    pub(crate) fn can_step(&self, forward: bool) -> bool {
        if forward {
            self.at + 1 < self.visits.len()
        } else {
            self.at > 0
        }
    }

    /// Goes to the stop after or before the current one, which was left scrolled by `offset`.
    /// False when there is none.
    pub(crate) fn step(&mut self, forward: bool, offset: f64) -> bool {
        if !self.can_step(forward) {
            return false;
        }
        self.leave(offset);
        if forward {
            self.at += 1;
        } else {
            self.at -= 1;
        }
        true
    }

    fn leave(&mut self, offset: f64) {
        self.visits[self.at].place = Some(ScrollPlace::Offset(offset));
    }
}

#[cfg(test)]
mod tests {
    use app_types::markdown_preview::MarkdownPreviewSource;
    use markdown_view::ScrollPlace;

    use super::{History, Visit};

    fn page(route: &str, place: Option<ScrollPlace>) -> Visit {
        Visit {
            source: MarkdownPreviewSource::Page(route.to_string()),
            place,
        }
    }

    fn at(offset: f64) -> Option<ScrollPlace> {
        Some(ScrollPlace::Offset(offset))
    }

    #[test]
    fn back_and_forward_return_to_where_the_reader_was() {
        let mut history = History::new(page("/a", None));
        assert!(!history.step(false, 0.0) && !history.step(true, 0.0));
        let anchor = Some(ScrollPlace::Anchor("x".to_string()));
        history.go(page("/a", anchor), 10.0);
        history.go(page("/b", None), 20.0);

        assert!(history.step(false, 30.0));
        assert_eq!(*history.now(), page("/a", at(20.0)));
        assert!(history.step(false, 21.0));
        assert_eq!(*history.now(), page("/a", at(10.0)));
        assert!(!history.can_step(false));
        assert!(history.step(true, 10.0) && history.step(true, 21.0));
        assert_eq!(*history.now(), page("/b", at(30.0)));
        assert_eq!(*history.origin(), page("/a", None).source);
    }

    #[test]
    fn a_new_stop_forgets_what_was_ahead() {
        let mut history = History::new(page("/a", None));
        history.go(page("/b", None), 0.0);
        history.step(false, 0.0);
        history.go(page("/c", None), 0.0);
        assert!(!history.can_step(true));
        // The place that shows is no new stop.
        history.go(page("/c", None), 5.0);
        history.step(false, 0.0);
        assert_eq!(history.now().source, page("/a", None).source);
    }
}

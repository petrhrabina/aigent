use std::time::Duration;

use floem::{Timer, reactive::Scope};

thread_local! {
    /// Scopes waiting for [`dispose_after_update`], in the order given.
    static ENDING: std::cell::RefCell<Vec<Scope>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Disposes `scope` once the current update has finished: after the views removed with it and
/// after the effects that rerun on its removal, which still read its signals until then.
/// Disposing it earlier stops those readers, and floem reports each one. Scopes given in one
/// update are disposed together, in the order given, since a later one's signals may be read
/// by an earlier one's effects: views clean up children first, so pass a scope from the view
/// that reads it.
pub fn dispose_after_update(scope: Scope) {
    let first = ENDING.with_borrow_mut(|ending| {
        ending.push(scope);
        ending.len() == 1
    });
    if first {
        Timer::after(Duration::ZERO, || {
            for scope in ENDING.take() {
                scope.dispose();
            }
        });
    }
}

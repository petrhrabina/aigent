//! Which views were built, for the tests that guard what a change of one view leaves alone. A view that
//! is kept as it was drawn is not built. The application counts nothing.

#[cfg(feature = "test-support")]
use std::cell::RefCell;
#[cfg(feature = "test-support")]
use std::collections::BTreeMap;

#[cfg(feature = "test-support")]
thread_local! {
    static BUILT: RefCell<BTreeMap<&'static str, usize>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Says that the view of this name is built. It is the first thing in the `render` of a view that the
/// window keeps as it was drawn.
#[inline]
#[cfg_attr(
    not(feature = "test-support"),
    expect(unused_variables, reason = "only a test counts the views")
)]
pub fn built(view: &'static str) {
    #[cfg(feature = "test-support")]
    BUILT.with_borrow_mut(|built| *built.entry(view).or_default() += 1);
}

/// How many times each view was built on this thread since the last call.
#[cfg(feature = "test-support")]
#[must_use]
pub fn take_built() -> BTreeMap<&'static str, usize> {
    BUILT.with_borrow_mut(std::mem::take)
}

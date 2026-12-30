//! The end of the application that the system asks for: Quit in the Dock, a log out, a restart.
//!
//! GPUI 0.3 ends at once then, its delegate of the application has no method for the question of the
//! system whether it may. So this adds the method to its class. The close button of the window asks
//! by itself.

use std::cell::RefCell;

use gpui_kit::App;
use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::sel;

/// The class that GPUI registers before `main`.
const DELEGATE: &std::ffi::CStr = c"GPUIApplicationDelegate";

/// `NSApplicationTerminateReply`.
const CANCEL: usize = 0;
const NOW: usize = 1;

type MayEnd = Box<dyn FnMut() -> bool>;

thread_local! {
    /// The system asks on the main thread only.
    static MAY_END: RefCell<Option<MayEnd>> = const { RefCell::new(None) };
}

/// Prepares the question. Is called before the application starts, as the system may look only once
/// for what its delegate can do.
pub(crate) fn install() {
    if !add_method() {
        tracing::error!("Quit in the Dock will not ask about unsaved files");
    }
}

/// Has the system ask `may_end`. When that says no, it has to end the application by itself later.
pub(crate) fn ask(mut may_end: impl FnMut(&mut App) -> bool + 'static, cx: &App) {
    let cx = cx.to_async();
    let may_end = move || cx.update(&mut may_end);
    MAY_END.with_borrow_mut(|asked| *asked = Some(Box::new(may_end)));
}

#[expect(
    unsafe_code,
    reason = "GPUI 0.3 registers the delegate of the application and gives no way to add to it, so the method goes to its class through the runtime of Objective-C, which has only unsafe calls"
)]
fn add_method() -> bool {
    let Some(class) = AnyClass::get(DELEGATE) else {
        return false;
    };
    let method: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize =
        should_terminate;
    // SAFETY: the class is registered and stays, adding a method to such a class is allowed. The
    // types say what the function takes: an unsigned number for the object, the selector and an
    // object.
    unsafe {
        let method = std::mem::transmute::<
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize,
            Imp,
        >(method);
        class_addMethod(
            std::ptr::from_ref(class).cast_mut(),
            sel!(applicationShouldTerminate:),
            method,
            c"Q@:@".as_ptr(),
        )
        .as_bool()
    }
}

extern "C-unwind" fn should_terminate(
    _: &AnyObject,
    _: Sel,
    _: *mut AnyObject,
) -> usize {
    // Out of its place while it is called, as it can be asked again from inside.
    let Some(mut may_end) = MAY_END.take() else {
        return NOW;
    };
    let answer = match may_end() {
        true => NOW,
        false => CANCEL,
    };
    MAY_END.set(Some(may_end));
    answer
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use objc2::msg_send;
    use objc2::rc::Retained;

    use super::*;

    #[gpui_kit::test]
    fn the_system_asks_before_the_end(cx: &mut TestAppContext) {
        assert!(add_method());
        let class = AnyClass::get(DELEGATE).unwrap();
        #[expect(
            unsafe_code,
            reason = "objc2 can send a message only by an unsafe call: the compiler cannot check that the object has the method"
        )]
        // SAFETY: a plain object of the class, `new` takes nothing.
        let delegate: Retained<AnyObject> = unsafe { msg_send![class, new] };
        #[expect(
            unsafe_code,
            reason = "objc2 can send a message only by an unsafe call: the compiler cannot check that the object has the method"
        )]
        let asked = || -> usize {
            let sender: *mut AnyObject = std::ptr::null_mut();
            // SAFETY: the method was added above with these types.
            unsafe { msg_send![&*delegate, applicationShouldTerminate: sender] }
        };
        assert_eq!(asked(), NOW, "nothing is open yet");
        let may_end = Rc::new(Cell::new(false));
        let answer = may_end.clone();
        cx.update(|cx| ask(move |_| answer.get(), cx));
        assert_eq!(asked(), CANCEL);
        may_end.set(true);
        assert_eq!(asked(), NOW);
    }
}

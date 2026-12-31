//! The keys of the kit in a test. The tests on GitHub run on Linux, where the kit binds `ctrl` in the
//! place of `cmd`, and they are to press what the user of a Mac does.

use gpui_kit::{App, KeyBinding};

/// Starts the kit with the keys it has on macOS.
///
/// # Panics
///
/// When the kit has a binding that cannot be read again.
pub fn start_kit(cx: &mut App) {
    gpui_kit::init(cx);
    if std::env::consts::OS == "macos" {
        return;
    }
    let os = cx.platform_info().os;
    let keymap = cx.key_bindings();
    let bindings: Vec<_> = keymap
        .borrow()
        .bindings()
        .map(|binding| {
            let keys = binding.keystrokes().iter().map(|key| {
                let mut key = key.inner().clone();
                key.modifiers.platform |= std::mem::take(&mut key.modifiers.control);
                key.unparse(os)
            });
            KeyBinding::load(
                &keys.collect::<Vec<_>>().join(" "),
                binding.action().boxed_clone(),
                binding.predicate(),
                false,
                binding.action_input(),
                cx,
            )
            .expect("a binding of the kit cannot be read")
        })
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

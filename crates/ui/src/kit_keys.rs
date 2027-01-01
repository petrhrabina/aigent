//! The keys of the kit in a test. The tests on GitHub run on Linux, where the kit binds `ctrl` in the
//! place of `cmd`, and they are to press what the user of a Mac does.

use gpui_kit::component::input::{
    DeleteToBeginningOfLine, DeleteToEndOfLine, DeleteToNextWordEnd,
    DeleteToPreviousWordStart, MoveEnd, MoveHome, MoveToEnd, MoveToNextWord,
    MoveToPreviousWord, MoveToStart, SelectToEnd, SelectToEndOfLine, SelectToStart,
    SelectToStartOfLine,
};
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
    bind_words_and_lines(cx);
}

/// For a word a Mac has `alt` where the others have `ctrl`. There `cmd` is for the line and the whole
/// text, which the others have under `home` and `end`.
fn bind_words_and_lines(cx: &mut App) {
    let input = Some("Input");
    cx.bind_keys([
        KeyBinding::new("alt-left", MoveToPreviousWord, input),
        KeyBinding::new("alt-right", MoveToNextWord, input),
        KeyBinding::new("alt-backspace", DeleteToPreviousWordStart, input),
        KeyBinding::new("alt-delete", DeleteToNextWordEnd, input),
        KeyBinding::new("cmd-left", MoveHome, input),
        KeyBinding::new("cmd-right", MoveEnd, input),
        KeyBinding::new("cmd-shift-left", SelectToStartOfLine, input),
        KeyBinding::new("cmd-shift-right", SelectToEndOfLine, input),
        KeyBinding::new("cmd-backspace", DeleteToBeginningOfLine, input),
        KeyBinding::new("cmd-delete", DeleteToEndOfLine, input),
        KeyBinding::new("cmd-up", MoveToStart, input),
        KeyBinding::new("cmd-down", MoveToEnd, input),
        KeyBinding::new("cmd-shift-up", SelectToStart, input),
        KeyBinding::new("cmd-shift-down", SelectToEnd, input),
    ]);
}

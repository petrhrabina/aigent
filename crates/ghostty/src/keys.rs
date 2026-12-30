//! A pressed key of GPUI as the terminal has it. What the program gets for it is up to the library.

use gpui_kit::{Keystroke, Modifiers};
use libghostty_vt::key::{Action, Key, Mods};

use crate::emulator::KeyInput;

pub(crate) fn mods(modifiers: Modifiers) -> Mods {
    let mut mods = Mods::empty();
    mods.set(Mods::SHIFT, modifiers.shift);
    mods.set(Mods::ALT, modifiers.alt);
    mods.set(Mods::CTRL, modifiers.control);
    mods.set(Mods::SUPER, modifiers.platform);
    mods
}

/// `None` for a key that the terminal does not know at all.
pub(crate) fn input(pressed: &Keystroke, action: Action) -> Option<KeyInput> {
    let named = named(&pressed.key);
    let mut letters = pressed.key.chars();
    let letter = letters.next().filter(|_| letters.next().is_none());
    let key = named
        .or_else(|| letter.map(written))
        .filter(|key| *key != Key::Unidentified || letter.is_some())?;
    let modifiers = mods(pressed.modifiers);
    let text = pressed
        .key_char
        .clone()
        .filter(|text| !text.is_empty() && !text.contains(char::is_control));
    let mut consumed = Mods::empty();
    if let Some(text) = &text
        && named.is_none()
    {
        consumed.set(Mods::SHIFT, pressed.modifiers.shift);
        // Option has written another character than the key has.
        consumed.set(Mods::ALT, pressed.modifiers.alt && *text != pressed.key);
    }
    Some(KeyInput {
        action,
        key,
        modifiers,
        consumed,
        text,
        unshifted: if key == Key::Space {
            ' '
        } else {
            letter.unwrap_or('\0')
        },
    })
}

/// Whether the keyboard writes something by it. Such a key goes through the input of macOS, which puts
/// the accents of a Czech keyboard and the languages of Asia together.
pub(crate) fn is_written(pressed: &Keystroke) -> bool {
    let modifiers = pressed.modifiers;
    named(&pressed.key).is_none()
        && !modifiers.control
        && !modifiers.platform
        && !modifiers.function
}

fn named(name: &str) -> Option<Key> {
    Some(match name {
        "enter" => Key::Enter,
        "escape" => Key::Escape,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "space" => Key::Space,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "home" => Key::Home,
        "end" => Key::End,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        "f13" => Key::F13,
        "f14" => Key::F14,
        "f15" => Key::F15,
        "f16" => Key::F16,
        "f17" => Key::F17,
        "f18" => Key::F18,
        "f19" => Key::F19,
        "f20" => Key::F20,
        _ => return None,
    })
}

/// The key of an American keyboard that writes the letter. macOS says only what a key writes, not where
/// it is.
fn written(letter: char) -> Key {
    match letter.to_ascii_lowercase() {
        'a' => Key::A,
        'b' => Key::B,
        'c' => Key::C,
        'd' => Key::D,
        'e' => Key::E,
        'f' => Key::F,
        'g' => Key::G,
        'h' => Key::H,
        'i' => Key::I,
        'j' => Key::J,
        'k' => Key::K,
        'l' => Key::L,
        'm' => Key::M,
        'n' => Key::N,
        'o' => Key::O,
        'p' => Key::P,
        'q' => Key::Q,
        'r' => Key::R,
        's' => Key::S,
        't' => Key::T,
        'u' => Key::U,
        'v' => Key::V,
        'w' => Key::W,
        'x' => Key::X,
        'y' => Key::Y,
        'z' => Key::Z,
        '0' => Key::Digit0,
        '1' => Key::Digit1,
        '2' => Key::Digit2,
        '3' => Key::Digit3,
        '4' => Key::Digit4,
        '5' => Key::Digit5,
        '6' => Key::Digit6,
        '7' => Key::Digit7,
        '8' => Key::Digit8,
        '9' => Key::Digit9,
        '`' => Key::Backquote,
        '\\' => Key::Backslash,
        '[' => Key::BracketLeft,
        ']' => Key::BracketRight,
        ',' => Key::Comma,
        '=' => Key::Equal,
        '-' => Key::Minus,
        '.' => Key::Period,
        '\'' => Key::Quote,
        ';' => Key::Semicolon,
        '/' => Key::Slash,
        _ => Key::Unidentified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(key: &'static str, text: Option<&str>) -> KeyInput {
        let mut pressed = Keystroke::parse(key).unwrap();
        pressed.key_char = text.map(str::to_string);
        input(&pressed, Action::Press).unwrap()
    }

    #[test]
    fn a_letter_has_its_text_and_shift_is_used_for_it() {
        let input = typed("shift-a", Some("A"));
        assert_eq!((input.key, input.unshifted), (Key::A, 'a'));
        assert_eq!(input.text.as_deref(), Some("A"));
        assert_eq!(
            (input.modifiers, input.consumed),
            (Mods::SHIFT, Mods::SHIFT)
        );
    }

    #[test]
    fn a_letter_that_no_american_key_has_is_known_by_its_text() {
        let input = typed("ě", Some("ě"));
        assert_eq!((input.key, input.unshifted), (Key::Unidentified, 'ě'));
        // Option writes the other characters of the keyboard.
        let input = typed("alt-ě", Some("@"));
        assert_eq!(input.consumed, Mods::ALT);
    }

    #[test]
    fn a_named_key_has_no_text() {
        let input = typed("enter", Some("\n"));
        assert_eq!((input.key, input.text), (Key::Enter, None));
        assert_eq!(typed("space", Some(" ")).text.as_deref(), Some(" "));
        let unknown = Keystroke::parse("f35").unwrap();
        assert_eq!(super::input(&unknown, Action::Press), None);
    }

    #[test]
    fn only_what_is_written_goes_through_the_input_of_the_system() {
        let is_written = |key| is_written(&Keystroke::parse(key).unwrap());
        assert!(is_written("a") && is_written("alt-2") && is_written("shift-a"));
        assert!(!is_written("ctrl-a") && !is_written("cmd-a") && !is_written("up"));
    }
}

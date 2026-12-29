//! What a terminal gets for a key.

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use gpui_kit::Keystroke;

/// The text for the program, `None` for a key that says nothing to it. Those with the command key are for
/// the window, but for a few that work as in every text field of macOS.
pub(crate) fn keys_for(key: &Keystroke, mode: TermMode) -> Option<String> {
    let modifiers = key.modifiers;
    if let Some(keys) = edit_keys(key) {
        return Some(keys.to_string());
    }
    if modifiers.platform {
        return None;
    }
    if let Some(keys) = named_keys(key, mode) {
        return Some(keys);
    }
    if modifiers.control {
        let control = control_key(&key.key)?;
        let meta = if modifiers.alt { "\x1b" } else { "" };
        return Some(format!("{meta}{control}"));
    }
    match &key.key_char {
        // With option too: a Czech keyboard writes `@` and `{` with it.
        Some(text) => Some(text.clone()),
        None if key.key.chars().count() == 1 => Some(match modifiers.alt {
            true => format!("\x1b{}", key.key),
            false => key.key.clone(),
        }),
        None => None,
    }
}

/// How far a key moves in the history. A program with the whole screen has none and gets the key.
pub(crate) fn scroll_for(key: &Keystroke, mode: TermMode) -> Option<Scroll> {
    if mode.contains(TermMode::ALT_SCREEN) {
        return None;
    }
    let modifiers = key.modifiers;
    let is_shift = modifiers.shift && modifiers.number_of_modifiers() == 1;
    let is_command = modifiers.platform && modifiers.number_of_modifiers() == 1;
    match key.key.as_str() {
        "pageup" if is_shift || is_command => Some(Scroll::PageUp),
        "pagedown" if is_shift || is_command => Some(Scroll::PageDown),
        "home" if is_shift || is_command => Some(Scroll::Top),
        "end" if is_shift || is_command => Some(Scroll::Bottom),
        _ => None,
    }
}

/// The wheel in a program with the whole screen, which has no history to move in: it gets the arrows.
pub(crate) fn wheel_keys(lines: i32, mode: TermMode) -> Option<String> {
    if !mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        return None;
    }
    let key = if lines > 0 { "A" } else { "B" };
    let count = usize::try_from(lines.unsigned_abs()).unwrap_or(0);
    Some(format!("{}{key}", cursor_prefix(mode)).repeat(count))
}

/// What the text fields of macOS do with option and command, as the keys that the line editor of a
/// shell understands: by word with option, to the end of the line with command.
fn edit_keys(key: &Keystroke) -> Option<&'static str> {
    let modifiers = key.modifiers;
    if modifiers.control || modifiers.shift {
        return None;
    }
    let (by_word, by_line) = match (modifiers.alt, modifiers.platform) {
        (true, false) => (true, false),
        (false, true) => (false, true),
        _ => return None,
    };
    Some(match key.key.as_str() {
        "left" if by_word => "\x1bb",
        "right" if by_word => "\x1bf",
        "backspace" if by_word => "\x1b\x7f",
        "delete" if by_word => "\x1bd",
        "left" if by_line => "\x01",
        "right" if by_line => "\x05",
        "backspace" if by_line => "\x15",
        "delete" if by_line => "\x0b",
        _ => return None,
    })
}

/// The keys that have a name, as xterm says them.
fn named_keys(key: &Keystroke, mode: TermMode) -> Option<String> {
    let modifiers = key.modifiers;
    let code = 1
        + u8::from(modifiers.shift)
        + 2 * u8::from(modifiers.alt)
        + 4 * u8::from(modifiers.control);
    // With modifiers it is `CSI 1 ; code letter`.
    let letter = |letter: &str, plain: &str| match code {
        1 => format!("{plain}{letter}"),
        _ => format!("\x1b[1;{code}{letter}"),
    };
    let number = |number: u8| match code {
        1 => format!("\x1b[{number}~"),
        _ => format!("\x1b[{number};{code}~"),
    };
    let cursor = cursor_prefix(mode);
    let meta = if modifiers.alt { "\x1b" } else { "" };
    Some(match key.key.as_str() {
        "enter" => format!("{meta}\r"),
        "escape" => format!("{meta}\x1b"),
        "tab" if modifiers.shift => "\x1b[Z".to_string(),
        "tab" => format!("{meta}\t"),
        "backspace" if modifiers.control => format!("{meta}\x08"),
        "backspace" => format!("{meta}\x7f"),
        "space" if modifiers.control => format!("{meta}\0"),
        "space" => match &key.key_char {
            // Option and space is a space that no program wants.
            Some(text) if !modifiers.alt => text.clone(),
            _ => format!("{meta} "),
        },
        "up" => letter("A", cursor),
        "down" => letter("B", cursor),
        "right" => letter("C", cursor),
        "left" => letter("D", cursor),
        "home" => letter("H", cursor),
        "end" => letter("F", cursor),
        "insert" => number(2),
        "delete" => number(3),
        "pageup" => number(5),
        "pagedown" => number(6),
        "f1" => letter("P", "\x1bO"),
        "f2" => letter("Q", "\x1bO"),
        "f3" => letter("R", "\x1bO"),
        "f4" => letter("S", "\x1bO"),
        "f5" => number(15),
        "f6" => number(17),
        "f7" => number(18),
        "f8" => number(19),
        "f9" => number(20),
        "f10" => number(21),
        "f11" => number(23),
        "f12" => number(24),
        _ => return None,
    })
}

/// Before the letter of an arrow. A program can ask for the other one, and `less` or `vim` do.
fn cursor_prefix(mode: TermMode) -> &'static str {
    match mode.contains(TermMode::APP_CURSOR) {
        true => "\x1bO",
        false => "\x1b[",
    }
}

/// `ctrl-h` is the eighth character of ASCII and so on.
fn control_key(key: &str) -> Option<char> {
    let mut letters = key.chars();
    let (letter, None) = (letters.next()?, letters.next()) else {
        return None;
    };
    let control = match letter {
        'a'..='z' | '@' | '[' | '\\' | ']' | '^' | '_' => {
            letter.to_ascii_uppercase() as u8 & 0x1f
        }
        // Undo of a shell is `ctrl-_`, which is this key on an American keyboard.
        '-' | '/' => 0x1f,
        _ => return None,
    };
    Some(control.into())
}

#[cfg(test)]
mod tests {
    use super::{keys_for, scroll_for, wheel_keys};
    use alacritty_terminal::grid::Scroll;
    use alacritty_terminal::term::TermMode;
    use gpui_kit::Keystroke;

    const NONE: TermMode = TermMode::NONE;

    fn keys(key: &'static str, mode: TermMode) -> Option<String> {
        keys_for(&Keystroke::parse(key).unwrap(), mode)
    }

    #[track_caller]
    fn expect(mode: TermMode, table: &[(&'static str, &str)]) {
        for (key, expected) in table {
            assert_eq!(keys(key, mode).as_deref(), Some(*expected), "{key}");
        }
    }

    #[test]
    fn option_goes_by_words_and_command_by_lines() {
        expect(
            NONE,
            &[
                ("alt-left", "\x1bb"),
                ("alt-right", "\x1bf"),
                ("alt-backspace", "\x1b\x7f"),
                ("alt-delete", "\x1bd"),
                ("cmd-left", "\x01"),
                ("cmd-right", "\x05"),
                ("cmd-backspace", "\x15"),
                ("cmd-delete", "\x0b"),
            ],
        );
        // It is so in every mode, the line editor of zsh asks for the other arrows.
        expect(TermMode::APP_CURSOR, &[("alt-left", "\x1bb")]);
    }

    #[test]
    fn arrows_and_the_ends_follow_the_mode_of_the_program() {
        expect(
            NONE,
            &[
                ("up", "\x1b[A"),
                ("down", "\x1b[B"),
                ("right", "\x1b[C"),
                ("left", "\x1b[D"),
                ("home", "\x1b[H"),
                ("end", "\x1b[F"),
            ],
        );
        expect(
            TermMode::APP_CURSOR,
            &[
                ("up", "\x1bOA"),
                ("left", "\x1bOD"),
                ("home", "\x1bOH"),
                ("end", "\x1bOF"),
                // With a modifier there is only one form.
                ("shift-up", "\x1b[1;2A"),
            ],
        );
    }

    #[test]
    fn modifiers_are_a_number_in_the_sequence() {
        expect(
            NONE,
            &[
                ("shift-right", "\x1b[1;2C"),
                ("alt-up", "\x1b[1;3A"),
                ("alt-shift-left", "\x1b[1;4D"),
                ("ctrl-left", "\x1b[1;5D"),
                ("ctrl-shift-left", "\x1b[1;6D"),
                ("ctrl-alt-left", "\x1b[1;7D"),
                ("ctrl-alt-shift-left", "\x1b[1;8D"),
                ("ctrl-delete", "\x1b[3;5~"),
                ("shift-f5", "\x1b[15;2~"),
                ("ctrl-f1", "\x1b[1;5P"),
            ],
        );
    }

    #[test]
    fn keys_with_a_name() {
        expect(
            NONE,
            &[
                ("enter", "\r"),
                ("escape", "\x1b"),
                ("tab", "\t"),
                ("shift-tab", "\x1b[Z"),
                ("backspace", "\x7f"),
                ("ctrl-backspace", "\x08"),
                ("space", " "),
                ("ctrl-space", "\0"),
                ("alt-space", "\x1b "),
                ("insert", "\x1b[2~"),
                ("delete", "\x1b[3~"),
                ("pageup", "\x1b[5~"),
                ("pagedown", "\x1b[6~"),
                ("f1", "\x1bOP"),
                ("f4", "\x1bOS"),
                ("f5", "\x1b[15~"),
                ("f6", "\x1b[17~"),
                ("f10", "\x1b[21~"),
                ("f11", "\x1b[23~"),
                ("f12", "\x1b[24~"),
            ],
        );
    }

    #[test]
    fn control_makes_the_characters_a_shell_needs() {
        expect(
            NONE,
            &[
                ("ctrl-a", "\x01"),
                ("ctrl-c", "\x03"),
                ("ctrl-d", "\x04"),
                ("ctrl-r", "\x12"),
                ("ctrl-z", "\x1a"),
                ("ctrl-[", "\x1b"),
                ("ctrl-\\", "\x1c"),
                ("ctrl-]", "\x1d"),
                ("ctrl--", "\x1f"),
                ("ctrl-alt-h", "\x1b\x08"),
            ],
        );
        assert_eq!(keys("ctrl-1", NONE), None);
    }

    #[test]
    fn a_letter_is_what_the_keyboard_writes() {
        let typed = |key: &'static str, text: Option<&str>| {
            let mut key = Keystroke::parse(key).unwrap();
            key.key_char = text.map(str::to_string);
            keys_for(&key, NONE)
        };
        assert_eq!(typed("a", Some("a")).as_deref(), Some("a"));
        assert_eq!(typed("shift-a", Some("A")).as_deref(), Some("A"));
        assert_eq!(typed("2", Some("ě")).as_deref(), Some("ě"));
        // Option writes the other characters of the keyboard. Where it writes none, it is meta.
        assert_eq!(typed("alt-2", Some("@")).as_deref(), Some("@"));
        assert_eq!(typed("alt-b", None).as_deref(), Some("\x1bb"));
        // The rest is for the window.
        assert_eq!(typed("cmd-p", None), None);
        assert_eq!(typed("cmd-shift-p", None), None);
        assert_eq!(typed("f13", None), None);
    }

    #[test]
    fn the_history_moves_by_pages_unless_a_program_has_the_whole_screen() {
        let scroll = |key: &'static str, mode| {
            scroll_for(&Keystroke::parse(key).unwrap(), mode)
        };
        assert!(matches!(scroll("shift-pageup", NONE), Some(Scroll::PageUp)));
        assert!(matches!(scroll("cmd-end", NONE), Some(Scroll::Bottom)));
        assert!(scroll("pageup", NONE).is_none());
        assert!(scroll("shift-pageup", TermMode::ALT_SCREEN).is_none());
    }

    #[test]
    fn the_wheel_is_arrows_for_a_program_with_the_whole_screen() {
        let whole = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        assert_eq!(wheel_keys(2, whole).as_deref(), Some("\x1b[A\x1b[A"));
        let mode = whole | TermMode::APP_CURSOR;
        assert_eq!(wheel_keys(-1, mode).as_deref(), Some("\x1bOB"));
        assert_eq!(wheel_keys(2, TermMode::ALTERNATE_SCROLL), None);
        assert_eq!(wheel_keys(2, TermMode::ALT_SCREEN), None);
    }
}

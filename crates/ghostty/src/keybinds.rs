//! What a key does in the window, written as in the configuration of Ghostty: `cmd+d=new_split:right`.

use std::collections::HashMap;

use gpui_kit::{Keystroke, Modifiers};
use libghostty_vt::selection::Adjustment;

/// The keys that the application has on macOS. Those whose action this terminal has not are left out.
const DEFAULTS: &str = "\
super+shift+,=reload_config
super+,=open_config
super+c=copy_to_clipboard
super+v=paste_from_clipboard
super+==increase_font_size:1
super++=increase_font_size:1
super+-=decrease_font_size:1
super+0=reset_font_size
shift+arrow_left=adjust_selection:left
shift+arrow_right=adjust_selection:right
shift+arrow_up=adjust_selection:up
shift+arrow_down=adjust_selection:down
shift+page_up=adjust_selection:page_up
shift+page_down=adjust_selection:page_down
shift+home=adjust_selection:home
shift+end=adjust_selection:end
ctrl+shift+tab=previous_tab
ctrl+tab=next_tab
super+1=goto_tab:1
super+2=goto_tab:2
super+3=goto_tab:3
super+4=goto_tab:4
super+5=goto_tab:5
super+6=goto_tab:6
super+7=goto_tab:7
super+8=goto_tab:8
super+9=last_tab
super+enter=toggle_fullscreen
super+shift+enter=toggle_split_zoom
super+q=quit
super+k=clear_screen
super+a=select_all
super+home=scroll_to_top
super+end=scroll_to_bottom
super+page_up=scroll_page_up
super+page_down=scroll_page_down
super+shift+arrow_up=jump_to_prompt:-1
super+shift+arrow_down=jump_to_prompt:1
super+n=new_window
super+w=close_surface
super+alt+w=close_tab
super+shift+w=close_window
super+t=new_tab
super+shift+[=previous_tab
super+shift+]=next_tab
super+d=new_split:right
super+shift+d=new_split:down
super+[=goto_split:previous
super+]=goto_split:next
super+alt+arrow_up=goto_split:up
super+alt+arrow_down=goto_split:down
super+alt+arrow_left=goto_split:left
super+alt+arrow_right=goto_split:right
super+ctrl+arrow_up=resize_split:up,10
super+ctrl+arrow_down=resize_split:down,10
super+ctrl+arrow_left=resize_split:left,10
super+ctrl+arrow_right=resize_split:right,10
super+ctrl+==equalize_splits
super+arrow_up=jump_to_prompt:-1
super+arrow_down=jump_to_prompt:1
super+f=start_search
super+e=search_selection
super+shift+f=end_search
escape=end_search
super+g=navigate_search:next
super+shift+g=navigate_search:previous
super+ctrl+f=toggle_fullscreen
super+arrow_right=text:\\x05
super+arrow_left=text:\\x01
super+backspace=text:\\x15
alt+arrow_left=esc:b
alt+arrow_right=esc:f";

/// The keys of an American keyboard with shift and without it.
const SHIFTED: [(char, char); 21] = [
    ('~', '`'),
    ('!', '1'),
    ('@', '2'),
    ('#', '3'),
    ('$', '4'),
    ('%', '5'),
    ('^', '6'),
    ('&', '7'),
    ('*', '8'),
    ('(', '9'),
    (')', '0'),
    ('_', '-'),
    ('+', '='),
    ('{', '['),
    ('}', ']'),
    ('|', '\\'),
    (':', ';'),
    ('"', '\''),
    ('<', ','),
    ('>', '.'),
    ('?', '/'),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            _ => return None,
        })
    }
}

/// Which split the user goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Go {
    Previous,
    Next,
    To(Direction),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FontSize {
    By(f32),
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scroll {
    Top,
    Bottom,
    /// By pages, up is negative.
    Pages(isize),
    Lines(isize),
    Prompts(isize),
}

/// What is about one terminal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SurfaceAction {
    /// Bytes for the program.
    Text(Vec<u8>),
    Copy,
    Paste,
    SelectAll,
    /// Moves the end of the selection. Without one the key goes to the program.
    AdjustSelection(Adjustment),
    Scroll(Scroll),
    ClearScreen,
    Reset,
    StartSearch,
    SearchSelection,
    /// Without an open search the key goes to the program.
    EndSearch,
    /// Whether to the next one, which is the older one.
    NavigateSearch(bool),
}

/// What a key does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    Surface(SurfaceAction),
    /// The key does nothing and the program does not get it either.
    Ignore,
    FontSize(FontSize),
    /// `None` splits the longer side.
    NewSplit(Option<Direction>),
    GoToSplit(Go),
    ResizeSplit(Direction, f32),
    EqualizeSplits,
    ToggleSplitZoom,
    NewTab,
    PreviousTab,
    NextTab,
    /// From one.
    GoToTab(usize),
    LastTab,
    CloseSurface,
    CloseTab,
    CloseWindow,
    NewWindow,
    ToggleFullscreen,
    ReloadConfig,
    OpenConfig,
    Quit,
}

impl Action {
    /// `name` or `name:value`.
    fn parse(text: &str) -> Option<Self> {
        let (name, value) = match text.split_once(':') {
            Some((name, value)) => (name, value),
            None => (text, ""),
        };
        if let Some(action) = SurfaceAction::parse(name, value) {
            return Some(Self::Surface(action));
        }
        Some(match name {
            "ignore" => Self::Ignore,
            "increase_font_size" => Self::FontSize(FontSize::By(number(value)?)),
            "decrease_font_size" => {
                Self::FontSize(FontSize::By(-number::<f32>(value)?))
            }
            "reset_font_size" => Self::FontSize(FontSize::Reset),
            "new_split" if matches!(value, "" | "auto") => Self::NewSplit(None),
            "new_split" => Self::NewSplit(Some(Direction::parse(value)?)),
            "goto_split" => Self::GoToSplit(match value {
                "previous" => Go::Previous,
                "next" => Go::Next,
                value => Go::To(Direction::parse(value)?),
            }),
            "resize_split" => {
                let (direction, by) = value.split_once(',')?;
                Self::ResizeSplit(Direction::parse(direction)?, number(by)?)
            }
            "equalize_splits" => Self::EqualizeSplits,
            "toggle_split_zoom" => Self::ToggleSplitZoom,
            "new_tab" => Self::NewTab,
            "previous_tab" => Self::PreviousTab,
            "next_tab" => Self::NextTab,
            "goto_tab" => Self::GoToTab(number(value)?),
            "last_tab" => Self::LastTab,
            "close_surface" => Self::CloseSurface,
            "close_tab" => Self::CloseTab,
            "close_window" => Self::CloseWindow,
            "new_window" => Self::NewWindow,
            "toggle_fullscreen" => Self::ToggleFullscreen,
            "reload_config" => Self::ReloadConfig,
            "open_config" => Self::OpenConfig,
            "quit" => Self::Quit,
            _ => return None,
        })
    }
}

impl SurfaceAction {
    fn parse(name: &str, value: &str) -> Option<Self> {
        Some(match name {
            "text" => Self::Text(bytes(value)),
            "csi" => Self::Text([b"\x1b[", value.as_bytes()].concat()),
            "esc" => Self::Text([b"\x1b", value.as_bytes()].concat()),
            "copy_to_clipboard" => Self::Copy,
            "paste_from_clipboard" => Self::Paste,
            "select_all" => Self::SelectAll,
            "adjust_selection" => Self::AdjustSelection(match value {
                "left" => Adjustment::Left,
                "right" => Adjustment::Right,
                "up" => Adjustment::Up,
                "down" => Adjustment::Down,
                "page_up" => Adjustment::PageUp,
                "page_down" => Adjustment::PageDown,
                "home" => Adjustment::Home,
                "end" => Adjustment::End,
                "beginning_of_line" => Adjustment::BeginningOfLine,
                "end_of_line" => Adjustment::EndOfLine,
                _ => return None,
            }),
            "scroll_to_top" => Self::Scroll(Scroll::Top),
            "scroll_to_bottom" => Self::Scroll(Scroll::Bottom),
            "scroll_page_up" => Self::Scroll(Scroll::Pages(-1)),
            "scroll_page_down" => Self::Scroll(Scroll::Pages(1)),
            "scroll_page_lines" => Self::Scroll(Scroll::Lines(number(value)?)),
            "jump_to_prompt" => Self::Scroll(Scroll::Prompts(number(value)?)),
            "clear_screen" => Self::ClearScreen,
            "reset" => Self::Reset,
            "start_search" => Self::StartSearch,
            "search_selection" => Self::SearchSelection,
            "end_search" => Self::EndSearch,
            "navigate_search" => Self::NavigateSearch(value == "next"),
            _ => return None,
        })
    }
}

fn number<T: std::str::FromStr>(value: &str) -> Option<T> {
    value.trim().parse().ok()
}

/// The text with the escapes of a string in Zig: `\x1b`, `\n`, `\\`.
fn bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        bytes.extend_from_slice(&rest.as_bytes()[..at]);
        rest = &rest[at + 1..];
        let (byte, length) = match rest.as_bytes().first() {
            Some(b'n') => (b'\n', 1),
            Some(b'r') => (b'\r', 1),
            Some(b't') => (b'\t', 1),
            Some(b'x') => {
                let code = rest.get(1..3);
                match code.and_then(|it| u8::from_str_radix(it, 16).ok()) {
                    Some(byte) => (byte, 3),
                    None => (b'\\', 0),
                }
            }
            Some(b'\\') => (b'\\', 1),
            _ => (b'\\', 0),
        };
        bytes.push(byte);
        rest = &rest[length..];
    }
    bytes.extend_from_slice(rest.as_bytes());
    bytes
}

/// A key with its modifiers, by the names of GPUI.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Trigger {
    modifiers: Modifiers,
    key: String,
}

impl Trigger {
    /// `ctrl+shift+arrow_left`. The key can be a plus itself.
    pub fn parse(text: &str) -> Option<Self> {
        let mut modifiers = Modifiers::default();
        let mut rest = text.trim();
        loop {
            // The first letter can be the key `+`.
            let end = rest.get(1..)?.find('+').map(|at| at + 1);
            let Some(end) = end.filter(|_| rest.len() > 1) else {
                break;
            };
            match &rest[..end] {
                "cmd" | "command" | "super" => modifiers.platform = true,
                "ctrl" | "control" => modifiers.control = true,
                "alt" | "opt" | "option" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                _ => return None,
            }
            rest = &rest[end + 1..];
        }
        let key = key(rest)?;
        Some(Self { modifiers, key })
    }

    /// The ways how a pressed key can be written. macOS takes shift for used when it has changed the
    /// character, `cmd+shift+[` comes as `cmd+{`.
    fn of(pressed: &Keystroke) -> Vec<Self> {
        let modifiers = Modifiers {
            function: false,
            ..pressed.modifiers
        };
        let mut ways = vec![Self {
            modifiers,
            key: pressed.key.clone(),
        }];
        let plain = SHIFTED
            .iter()
            .find(|(shifted, _)| pressed.key.chars().eq([*shifted]));
        if let Some((_, plain)) = plain {
            ways.push(Self {
                modifiers: Modifiers {
                    shift: true,
                    ..modifiers
                },
                key: plain.to_string(),
            });
        }
        ways
    }
}

fn key(name: &str) -> Option<String> {
    let name = name.strip_prefix("physical:").unwrap_or(name);
    let known = match name {
        "arrow_left" => "left",
        "arrow_right" => "right",
        "arrow_up" => "up",
        "arrow_down" => "down",
        "page_up" => "pageup",
        "page_down" => "pagedown",
        "return" => "enter",
        "plus" => "+",
        "minus" => "-",
        "equal" => "=",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "apostrophe" | "quote" => "'",
        "grave_accent" | "backquote" => "`",
        "bracket_left" | "left_bracket" => "[",
        "bracket_right" | "right_bracket" => "]",
        name => name
            .strip_prefix("digit_")
            .or(name.strip_prefix("key_"))
            .unwrap_or(name),
    };
    (!known.is_empty()).then(|| known.to_lowercase())
}

#[derive(Clone, Debug)]
pub(crate) struct Keybinds(HashMap<Trigger, Action>);

impl Default for Keybinds {
    fn default() -> Self {
        let mut keybinds = Self(HashMap::new());
        for line in DEFAULTS.lines() {
            if let Err(problem) = keybinds.add(line) {
                tracing::error!("a default key: {problem}");
            }
        }
        keybinds
    }
}

impl Keybinds {
    /// Adds what is written as `trigger=action`. The error is a sentence for the user.
    pub fn add(&mut self, text: &str) -> Result<(), String> {
        if text == "clear" {
            self.0.clear();
            return Ok(());
        }
        // The key can be an equals sign itself.
        let split = text
            .char_indices()
            .find(|(at, letter)| {
                *letter == '=' && *at > 0 && !text[..*at].ends_with('+')
            })
            .or_else(|| text.char_indices().rfind(|(_, letter)| *letter == '='));
        let Some((at, _)) = split else {
            return Err(format!("the key {text:?} has no action"));
        };
        let (trigger, action) = (&text[..at], text[at + 1..].trim());
        // These say when it holds. All keys of this terminal hold so.
        let trigger = ["unconsumed:", "performable:"]
            .iter()
            .fold(trigger, |it, prefix| it.strip_prefix(prefix).unwrap_or(it));
        if trigger.contains('>') && trigger.len() > 1 {
            return Err(format!(
                "a sequence of keys is not known here: {trigger:?}"
            ));
        }
        let Some(trigger) = Trigger::parse(trigger) else {
            return Err(format!("the key {trigger:?} is not known here"));
        };
        if action == "unbind" {
            self.0.remove(&trigger);
            return Ok(());
        }
        let Some(action) = Action::parse(action) else {
            return Err(format!("the action {action:?} is not known here"));
        };
        self.0.insert(trigger, action);
        Ok(())
    }

    #[cfg(test)]
    pub fn action(&self, trigger: &Trigger) -> Option<&Action> {
        self.0.get(trigger)
    }

    pub(crate) fn action_of(&self, pressed: &Keystroke) -> Option<&Action> {
        Trigger::of(pressed).iter().find_map(|it| self.0.get(it))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_of(keybinds: &Keybinds, pressed: &'static str) -> Option<Action> {
        let pressed = Keystroke::parse(pressed).unwrap();
        keybinds.action_of(&pressed).cloned()
    }

    fn text(text: &[u8]) -> Action {
        Action::Surface(SurfaceAction::Text(text.to_vec()))
    }

    #[test]
    fn all_default_keys_are_understood() {
        let mut keybinds = Keybinds(HashMap::new());
        for line in DEFAULTS.lines() {
            assert_eq!(keybinds.add(line), Ok(()), "{line}");
        }
        assert_eq!(keybinds.0.len(), DEFAULTS.lines().count());
    }

    #[test]
    fn a_plus_and_an_equals_sign_are_keys_too() {
        let keybinds = Keybinds::default();
        let bigger = Some(Action::FontSize(FontSize::By(1.)));
        assert_eq!(action_of(&keybinds, "cmd-="), bigger);
        assert_eq!(action_of(&keybinds, "cmd-+"), bigger);
        assert_eq!(
            action_of(&keybinds, "ctrl-cmd-="),
            Some(Action::EqualizeSplits)
        );
    }

    #[test]
    fn shift_that_has_changed_the_character_is_found() {
        let keybinds = Keybinds::default();
        assert_eq!(action_of(&keybinds, "cmd-{"), Some(Action::PreviousTab));
        assert_eq!(
            action_of(&keybinds, "cmd-shift-["),
            Some(Action::PreviousTab)
        );
        assert_eq!(
            action_of(&keybinds, "cmd-["),
            Some(Action::GoToSplit(Go::Previous))
        );
    }

    #[test]
    fn a_text_has_the_escapes_of_ghostty() {
        let mut keybinds = Keybinds::default();
        keybinds.add(r"opt+backspace=text:\x1b\x7f").unwrap();
        keybinds.add(r"ctrl+x=text:a\\b\n\q").unwrap();
        assert_eq!(
            action_of(&keybinds, "alt-backspace"),
            Some(text(b"\x1b\x7f"))
        );
        assert_eq!(action_of(&keybinds, "ctrl-x"), Some(text(b"a\\b\n\\q")));
        assert_eq!(action_of(&keybinds, "cmd-left"), Some(text(b"\x01")));
    }

    #[test]
    fn what_is_not_known_is_said() {
        let mut keybinds = Keybinds::default();
        for (bind, problem) in [
            (
                "ctrl+a>n=new_tab",
                "a sequence of keys is not known here: \"ctrl+a>n\"",
            ),
            (
                "opt+space=toggle_command_palette",
                "the action \"toggle_command_palette\" is not known here",
            ),
            ("hyper+a=new_tab", "the key \"hyper+a\" is not known here"),
            ("cmd+a", "the key \"cmd+a\" has no action"),
        ] {
            assert_eq!(keybinds.add(bind), Err(problem.to_string()));
        }
    }
}

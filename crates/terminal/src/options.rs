//! What the user can choose of a terminal. The library has its own type for a colour, which is plain RGB.

use libghostty_vt::color::{Palette, Rgb};

/// The look and the behaviour of a terminal, by the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The colour of a text.
    pub foreground: Rgb,
    /// What is behind it.
    pub background: Rgb,
    /// The colour of the cursor.
    pub cursor: Rgb,
    /// That of the character under a full cursor.
    pub cursor_text: Rgb,
    /// What is behind a selected text.
    pub selection_background: Rgb,
    /// The colour of a selected text.
    pub selection_foreground: Rgb,
    /// That of a bold text which has none of its own.
    pub bold: Rgb,
    /// The eight colours that programs choose from by a number, and their bright forms.
    pub palette: [Rgb; 16],
    /// Whether the cursor blinks. A program can say otherwise.
    pub does_cursor_blink: bool,
    /// How many lines the history has.
    pub scrollback_lines: usize,
    /// Whether a click into the command that is being written moves the cursor there.
    pub does_click_move: bool,
}

const fn grey(light: u8) -> Rgb {
    Rgb {
        r: light,
        g: light,
        b: light,
    }
}

impl Default for Options {
    /// Black and white, until the settings are known.
    fn default() -> Self {
        let (black, white) = (grey(0), grey(255));
        let mut palette = [white; 16];
        (palette[0], palette[8]) = (black, grey(128));
        Self {
            foreground: white,
            background: black,
            cursor: white,
            cursor_text: black,
            selection_background: white,
            selection_foreground: black,
            bold: white,
            palette,
            does_cursor_blink: false,
            scrollback_lines: 10_000,
            does_click_move: true,
        }
    }
}

impl Options {
    /// All the colours that a program chooses from by a number.
    pub(crate) fn whole_palette(&self) -> Palette {
        let mut palette = Palette::default();
        palette.0[..self.palette.len()].copy_from_slice(&self.palette);
        palette
    }
}

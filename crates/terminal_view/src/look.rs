//! What the settings say of a terminal, in the types that draw it and that the emulator takes.

use gpui_kit::Hsla;
use libghostty_vt::color::Rgb;
use settings::{Color, Settings};
use terminal::{Options, Program};

use crate::gamut::hsla;

fn rgb(color: Color) -> Rgb {
    Rgb {
        r: color.red,
        g: color.green,
        b: color.blue,
    }
}

/// What the emulator has to know.
pub(crate) fn options(settings: &Settings) -> Options {
    let terminal = &settings.terminal;
    Options {
        foreground: rgb(terminal.foreground),
        background: rgb(terminal.background),
        cursor: rgb(terminal.cursor_color),
        cursor_text: rgb(terminal.cursor_text),
        selection_background: rgb(terminal.selection_background),
        selection_foreground: rgb(terminal.selection_foreground),
        bold: rgb(terminal.bold_color),
        palette: terminal.palette.map(rgb),
        does_cursor_blink: terminal.cursor_blink,
        scrollback_lines: terminal.scrollback,
        does_click_move: terminal.click_moves_cursor,
    }
}

pub(crate) fn foreground(settings: &Settings) -> Hsla {
    hsla(rgb(settings.terminal.foreground))
}

pub(crate) fn background(settings: &Settings) -> Hsla {
    hsla(rgb(settings.terminal.background))
}

/// Of the line between two terminals.
pub(crate) fn split(settings: &Settings) -> Hsla {
    hsla(rgb(settings.terminal.split_color))
}

/// The shell from the settings, `None` is that of the login.
pub(crate) fn chosen_shell(settings: &Settings) -> Option<Program> {
    let terminal = &settings.terminal;
    (!terminal.shell.trim().is_empty()).then(|| Program {
        path: terminal.shell.clone(),
        arguments: terminal.shell_arguments.clone(),
    })
}

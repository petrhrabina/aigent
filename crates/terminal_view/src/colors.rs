//! The colours of a terminal by the theme of the window.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui_kit::component::{ActiveTheme, Colorize as _};
use gpui_kit::{App, Hsla, Rgba, rgb};
use terminal::AskedColors;

/// How much of a dim text is left.
const DIM: f32 = 0.65;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Palette {
    /// The eight colours and their bright forms.
    pub ansi: [Hsla; 16],
    pub foreground: Hsla,
    pub background: Hsla,
    pub cursor: Hsla,
    pub selection: Hsla,
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let theme = cx.theme();
        // Black and white are the ends of the scale, whichever of them is the background. A program
        // uses the first one for quiet areas and the bright form of it for quiet texts.
        let (black, white) = if theme.is_dark() {
            (theme.muted, theme.foreground)
        } else {
            (theme.foreground, theme.muted_foreground.lighten(0.3))
        };
        // The light forms would be pale on a white background.
        let bright =
            |light: Hsla, plain: Hsla| if theme.is_dark() { light } else { plain };
        Self {
            ansi: [
                black,
                theme.red,
                theme.green,
                theme.yellow,
                theme.blue,
                theme.magenta,
                theme.cyan,
                white,
                theme.muted_foreground,
                bright(theme.red_light, theme.red),
                bright(theme.green_light, theme.green),
                bright(theme.yellow_light, theme.yellow),
                bright(theme.blue_light, theme.blue),
                bright(theme.magenta_light, theme.magenta),
                bright(theme.cyan_light, theme.cyan),
                bright(theme.foreground.lighten(0.1), white),
            ],
            foreground: theme.foreground,
            background: theme.background,
            cursor: theme.caret,
            selection: theme.selection,
        }
    }

    /// `changed` are the colours that the program has set for itself.
    pub fn color(&self, color: Color, changed: &Colors) -> Hsla {
        let index = match color {
            Color::Spec(color) => return hsla(color),
            Color::Indexed(index) => usize::from(index),
            Color::Named(name) => name as usize,
        };
        if let Some(color) = changed[index] {
            return hsla(color);
        }
        match color {
            Color::Indexed(index) => self.indexed(index),
            Color::Named(name) => self.named(name),
            Color::Spec(color) => hsla(color),
        }
    }

    fn named(&self, name: NamedColor) -> Hsla {
        let dim = |index: usize| dimmed(self.ansi[index]);
        match name {
            NamedColor::Foreground | NamedColor::BrightForeground => self.foreground,
            NamedColor::Background => self.background,
            NamedColor::Cursor => self.cursor,
            NamedColor::DimForeground => dimmed(self.foreground),
            NamedColor::DimBlack => dim(0),
            NamedColor::DimRed => dim(1),
            NamedColor::DimGreen => dim(2),
            NamedColor::DimYellow => dim(3),
            NamedColor::DimBlue => dim(4),
            NamedColor::DimMagenta => dim(5),
            NamedColor::DimCyan => dim(6),
            NamedColor::DimWhite => dim(7),
            // The sixteen are the first ones.
            name => self
                .ansi
                .get(name as usize)
                .copied()
                .unwrap_or(self.foreground),
        }
    }

    /// The table of 256 colours: the sixteen, a cube of 6 × 6 × 6 and 24 greys.
    fn indexed(&self, index: u8) -> Hsla {
        match index {
            0..16 => self.ansi[usize::from(index)],
            16..232 => {
                let index = index - 16;
                let part = |part: u8| match part {
                    0 => 0,
                    part => 55 + 40 * part,
                };
                hsla(Rgb {
                    r: part(index / 36),
                    g: part(index / 6 % 6),
                    b: part(index % 6),
                })
            }
            232.. => {
                let grey = 8 + 10 * (index - 232);
                hsla(Rgb {
                    r: grey,
                    g: grey,
                    b: grey,
                })
            }
        }
    }

    pub fn asked(&self) -> AskedColors {
        AskedColors {
            foreground: plain(self.foreground),
            background: plain(self.background),
            cursor: plain(self.cursor),
        }
    }
}

pub(crate) fn dimmed(color: Hsla) -> Hsla {
    color.opacity(DIM)
}

fn hsla(color: Rgb) -> Hsla {
    let number =
        u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b);
    rgb(number).into()
}

fn plain(color: Hsla) -> Rgb {
    let color = Rgba::from(color);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a part of a colour is from zero to one"
    )]
    let byte = |part: f32| (part * 255.).round() as u8;
    Rgb {
        r: byte(color.r),
        g: byte(color.g),
        b: byte(color.b),
    }
}

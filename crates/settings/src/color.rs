//! A colour as it is written in the settings: `#292C33`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A colour of sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Color {
    /// How much red is in it.
    pub red: u8,
    /// How much green is in it.
    pub green: u8,
    /// How much blue is in it.
    pub blue: u8,
}

impl FromStr for Color {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let digits = text.strip_prefix('#').filter(|it| {
            it.len() == 6 && it.bytes().all(|it| it.is_ascii_hexdigit())
        });
        let digits = digits.ok_or("a colour is written as #292C33")?;
        let part = |at: usize| {
            u8::from_str_radix(&digits[at..at + 2], 16)
                .map_err(|error| error.to_string())
        };
        Ok(Self {
            red: part(0)?,
            green: part(2)?,
            blue: part(4)?,
        })
    }
}

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Color> for String {
    fn from(color: Color) -> Self {
        color.to_string()
    }
}

impl fmt::Display for Color {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { red, green, blue } = self;
        write!(formatter, "#{red:02X}{green:02X}{blue:02X}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_six_digits_after_a_hash() {
        let color: Color = "#0a2C33".parse().unwrap();
        assert_eq!((color.red, color.green, color.blue), (0x0a, 0x2c, 0x33));
        assert_eq!(color.to_string(), "#0A2C33");
        for wrong in ["0a2C33", "#0a2C3", "#0a2C3g", "#+a2C33", "red", "#ž2C3"] {
            assert!(wrong.parse::<Color>().is_err(), "{wrong}");
        }
    }
}

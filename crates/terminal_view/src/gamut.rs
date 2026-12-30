//! The colours of a terminal are of sRGB, but the displays of Macs show more. The window has the wider
//! space Display P3 and GPUI draws the numbers of a colour as they are. Each colour of a terminal is taken
//! over to it, so it is the same one that Ghostty shows and not a more vivid one.

use std::array;
use std::sync::LazyLock;

use gpui_kit::{Hsla, Rgba};
use libghostty_vt::color::Rgb;

/// Both spaces have the same curve between the numbers of a colour and its light.
fn light(part: f32) -> f32 {
    if part <= 0.040_45 {
        part / 12.92
    } else {
        ((part + 0.055) / 1.055).powf(2.4)
    }
}

fn part(light: f32) -> f32 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1. / 2.4) - 0.055
    }
}

/// The light of the same colour in Display P3.
fn wide([red, green, blue]: [f32; 3]) -> [f32; 3] {
    [
        0.822_462 * red + 0.177_538 * green,
        0.033_194 * red + 0.966_806 * green,
        0.017_083 * red + 0.072_397 * green + 0.910_52 * blue,
    ]
}

pub(crate) fn hsla(color: Rgb) -> Hsla {
    let lights = [color.r, color.g, color.b].map(|it| light(f32::from(it) / 255.));
    let [r, g, b] = wide(lights).map(|it| part(it).clamp(0., 1.));
    Rgba { r, g, b, a: 1. }.into()
}

/// Of each number that a part of a pixel can have.
static LIGHTS: LazyLock<[f32; 256]> = LazyLock::new(|| {
    array::from_fn(|at| light(f32::from(u8::try_from(at).unwrap_or(u8::MAX)) / 255.))
});

/// The other way, by so many steps that the nearest one is right.
const STEPS: u16 = 4096;

static PARTS: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let steps = (0..=STEPS).map(|at| byte(part(f32::from(at) / f32::from(STEPS))));
    steps.collect()
});

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a part of a colour is from zero to one"
)]
fn byte(part: f32) -> u8 {
    (part.clamp(0., 1.) * 255.).round() as u8
}

/// One pixel of a picture, which has too many of them to count each.
pub(crate) fn pixel(pixel: [u8; 3]) -> [u8; 3] {
    let [red, green, blue] = pixel;
    if red == green && green == blue {
        return pixel;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a light is from zero to one"
    )]
    let nearest = |light: f32| {
        let step = (light.clamp(0., 1.) * f32::from(STEPS)).round() as u16;
        PARTS[usize::from(step)]
    };
    wide(pixel.map(|it| LIGHTS[usize::from(it)])).map(nearest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(color: Hsla) -> [u8; 3] {
        let color = Rgba::from(color);
        [color.r, color.g, color.b].map(byte)
    }

    #[test]
    fn a_vivid_colour_is_not_more_vivid_and_a_grey_one_stays() {
        let shown = |r, g, b| bytes(hsla(Rgb { r, g, b }));
        // As the profile of the system converts them.
        assert_eq!(shown(255, 0, 0), [234, 51, 35]);
        assert_eq!(shown(0, 255, 0), [117, 251, 76]);
        assert_eq!(shown(0, 0, 255), [0, 0, 245]);
        assert_eq!(shown(255, 255, 255), [255, 255, 255]);
        assert_eq!(shown(41, 41, 41), [41, 41, 41]);
    }

    #[test]
    fn a_picture_has_the_same_colours_as_a_text() {
        for color in [[255, 0, 0], [41, 44, 51], [173, 149, 184], [1, 2, 200]] {
            let [r, g, b] = color;
            let text = bytes(hsla(Rgb { r, g, b }));
            let picture = pixel(color);
            for (one, other) in text.into_iter().zip(picture) {
                assert!(one.abs_diff(other) <= 1, "{color:?}: {text:?} {picture:?}");
            }
        }
    }
}

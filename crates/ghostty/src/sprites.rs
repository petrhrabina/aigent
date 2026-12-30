//! Characters that are drawn and not written: the lines and the blocks of which programs put frames
//! and pictures together. From a font they would not join, as a cell is not as high as its letters.

use std::ops::Range;

use gpui_kit::{
    Bounds, Hsla, PathBuilder, Pixels, Point, Window, fill, point, px, size,
};

/// How thick a line from the middle of the cell to its side is: none, light or heavy.
type Weight = u8;

/// The lines up, to the right, down and to the left.
type Lines = [Weight; 4];

/// From `─` on, the ones that are not made of plain lines are zeros.
const LINES: [Lines; 76] = [
    [0, 1, 0, 1],
    [0, 2, 0, 2],
    [1, 0, 1, 0],
    [2, 0, 2, 0],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [0, 1, 1, 0],
    [0, 2, 1, 0],
    [0, 1, 2, 0],
    [0, 2, 2, 0],
    [0, 0, 1, 1],
    [0, 0, 1, 2],
    [0, 0, 2, 1],
    [0, 0, 2, 2],
    [1, 1, 0, 0],
    [1, 2, 0, 0],
    [2, 1, 0, 0],
    [2, 2, 0, 0],
    [1, 0, 0, 1],
    [1, 0, 0, 2],
    [2, 0, 0, 1],
    [2, 0, 0, 2],
    [1, 1, 1, 0],
    [1, 2, 1, 0],
    [2, 1, 1, 0],
    [1, 1, 2, 0],
    [2, 1, 2, 0],
    [2, 2, 1, 0],
    [1, 2, 2, 0],
    [2, 2, 2, 0],
    [1, 0, 1, 1],
    [1, 0, 1, 2],
    [2, 0, 1, 1],
    [1, 0, 2, 1],
    [2, 0, 2, 1],
    [2, 0, 1, 2],
    [1, 0, 2, 2],
    [2, 0, 2, 2],
    [0, 1, 1, 1],
    [0, 1, 1, 2],
    [0, 2, 1, 1],
    [0, 2, 1, 2],
    [0, 1, 2, 1],
    [0, 1, 2, 2],
    [0, 2, 2, 1],
    [0, 2, 2, 2],
    [1, 1, 0, 1],
    [1, 1, 0, 2],
    [1, 2, 0, 1],
    [1, 2, 0, 2],
    [2, 1, 0, 1],
    [2, 1, 0, 2],
    [2, 2, 0, 1],
    [2, 2, 0, 2],
    [1, 1, 1, 1],
    [1, 1, 1, 2],
    [1, 2, 1, 1],
    [1, 2, 1, 2],
    [2, 1, 1, 1],
    [1, 1, 2, 1],
    [2, 1, 2, 1],
    [2, 1, 1, 2],
    [2, 2, 1, 1],
    [1, 1, 2, 2],
    [1, 2, 2, 1],
    [2, 2, 1, 2],
    [1, 2, 2, 2],
    [2, 1, 2, 2],
    [2, 2, 2, 1],
    [2, 2, 2, 2],
];

/// From `╴` on.
const HALVES: [Lines; 12] = [
    [0, 0, 0, 1],
    [1, 0, 0, 0],
    [0, 1, 0, 0],
    [0, 0, 1, 0],
    [0, 0, 0, 2],
    [2, 0, 0, 0],
    [0, 2, 0, 0],
    [0, 0, 2, 0],
    [0, 2, 0, 1],
    [1, 0, 2, 0],
    [0, 1, 0, 2],
    [2, 0, 1, 0],
];

/// The quarters of `▖` to `▟`: the left top, the right top, the left bottom and the right bottom one.
const QUARTERS: [[bool; 4]; 10] = [
    [false, false, true, false],
    [false, false, false, true],
    [true, false, false, false],
    [true, false, true, true],
    [true, false, false, true],
    [true, true, true, false],
    [true, true, false, true],
    [false, true, false, false],
    [false, true, true, false],
    [false, true, true, true],
];

#[derive(Debug, PartialEq)]
enum Sprite {
    Lines(Lines),
    /// A round corner between two sides: whether it goes to the right and down.
    Corner {
        is_right: bool,
        is_down: bool,
    },
    /// A part of the cell in eighths, with how much of the colour it has.
    Block {
        x: Range<u8>,
        y: Range<u8>,
        opacity: f32,
    },
    Quarters([bool; 4]),
}

fn sprite(character: char) -> Option<Sprite> {
    let code = u32::from(character);
    let nth = |first: u32| usize::try_from(code - first).ok();
    let eighths = |first: u32| u8::try_from(code - first).ok();
    let block = |x: Range<u8>, y: Range<u8>| Sprite::Block { x, y, opacity: 1. };
    Some(match code {
        0x2500..=0x254b => {
            let lines = *LINES.get(nth(0x2500)?)?;
            if lines == [0; 4] {
                return None;
            }
            Sprite::Lines(lines)
        }
        0x2574..=0x257f => Sprite::Lines(*HALVES.get(nth(0x2574)?)?),
        0x256d => Sprite::Corner {
            is_right: true,
            is_down: true,
        },
        0x256e => Sprite::Corner {
            is_right: false,
            is_down: true,
        },
        0x256f => Sprite::Corner {
            is_right: false,
            is_down: false,
        },
        0x2570 => Sprite::Corner {
            is_right: true,
            is_down: false,
        },
        0x2580 => block(0..8, 0..4),
        // From one eighth at the bottom to the full block.
        0x2581..=0x2588 => block(0..8, 7 - eighths(0x2581)?..8),
        // From seven eighths at the left to one.
        0x2589..=0x258f => block(0..7 - eighths(0x2589)?, 0..8),
        0x2590 => block(4..8, 0..8),
        0x2591..=0x2593 => Sprite::Block {
            x: 0..8,
            y: 0..8,
            opacity: f32::from(eighths(0x2591)? + 1) / 4.,
        },
        0x2594 => block(0..8, 0..1),
        0x2595 => block(7..8, 0..8),
        0x2596..=0x259f => Sprite::Quarters(*QUARTERS.get(nth(0x2596)?)?),
        _ => return None,
    })
}

/// Whether the character is drawn here.
pub(crate) fn has(character: char) -> bool {
    sprite(character).is_some()
}

/// Draws the character over its cell. `pixel` is one of the display, `line` is how thick a light line is.
pub(crate) fn paint(
    character: char,
    cell: Bounds<Pixels>,
    line: Pixels,
    pixel: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    let Some(sprite) = sprite(character) else {
        return;
    };
    let snap = |length: Pixels| pixel * (length / pixel).round();
    let part = |x: Range<f32>, y: Range<f32>| {
        let at = |x: f32, y: f32| {
            cell.origin
                + point(snap(cell.size.width * x), snap(cell.size.height * y))
        };
        Bounds::from_corners(at(x.start, y.start), at(x.end, y.end))
    };
    match sprite {
        Sprite::Lines(lines) => {
            for bounds in bars(lines, cell, line, pixel) {
                window.paint_quad(fill(bounds, color));
            }
        }
        Sprite::Corner { is_right, is_down } => {
            corner(cell, line, pixel, is_right, is_down, color, window);
        }
        Sprite::Block { x, y, opacity } => {
            let eighth = |it: u8| f32::from(it) / 8.;
            let bounds = part(
                eighth(x.start)..eighth(x.end),
                eighth(y.start)..eighth(y.end),
            );
            window.paint_quad(fill(bounds, color.opacity(opacity)));
        }
        Sprite::Quarters(quarters) => {
            let places = [(0., 0.), (0.5, 0.), (0., 0.5), (0.5, 0.5)];
            for ((x, y), _) in
                places.into_iter().zip(quarters).filter(|(_, is_on)| *is_on)
            {
                window.paint_quad(fill(part(x..x + 0.5, y..y + 0.5), color));
            }
        }
    }
}

/// The left top corner of a line of that thickness through the middle of the cell.
fn middle(cell: Bounds<Pixels>, thick: Pixels, pixel: Pixels) -> Point<Pixels> {
    let start = |length: Pixels| pixel * ((length - thick) / 2. / pixel).floor();
    cell.origin + point(start(cell.size.width), start(cell.size.height))
}

/// One rectangle for each side. They meet over the thickest line across, so no corner is left out.
fn bars(
    lines: Lines,
    cell: Bounds<Pixels>,
    line: Pixels,
    pixel: Pixels,
) -> Vec<Bounds<Pixels>> {
    let [up, right, down, left] = lines;
    let thick = |weight: Weight| line * f32::from(weight);
    let across = middle(cell, thick(up.max(down)), pixel);
    let across_end = across.x + thick(up.max(down));
    let along = middle(cell, thick(left.max(right)), pixel);
    let along_end = along.y + thick(left.max(right));
    let (start, end) = (cell.origin, cell.bottom_right());
    let mut bars = Vec::new();
    let mut add = |from: Point<Pixels>, to: Point<Pixels>| {
        bars.push(Bounds::from_corners(from, to));
    };
    // A line that has none across goes to the middle.
    let center = middle(cell, px(0.), pixel);
    let has_across = up.max(down) > 0;
    let has_along = left.max(right) > 0;
    if up > 0 {
        let x = middle(cell, thick(up), pixel).x;
        let y = if has_along { along_end } else { center.y };
        add(point(x, start.y), point(x + thick(up), y));
    }
    if down > 0 {
        let x = middle(cell, thick(down), pixel).x;
        let y = if has_along { along.y } else { center.y };
        add(point(x, y), point(x + thick(down), end.y));
    }
    if left > 0 {
        let y = middle(cell, thick(left), pixel).y;
        let x = if has_across { across_end } else { center.x };
        add(point(start.x, y), point(x, y + thick(left)));
    }
    if right > 0 {
        let y = middle(cell, thick(right), pixel).y;
        let x = if has_across { across.x } else { center.x };
        add(point(x, y), point(end.x, y + thick(right)));
    }
    bars
}

fn corner(
    cell: Bounds<Pixels>,
    line: Pixels,
    pixel: Pixels,
    is_right: bool,
    is_down: bool,
    color: Hsla,
    window: &mut Window,
) {
    let center = middle(cell, line, pixel) + point(line / 2., line / 2.);
    let (start, end) = (cell.origin, cell.bottom_right());
    let side = if is_right { end.x } else { start.x };
    let edge = if is_down { end.y } else { start.y };
    let radius = (cell.size.width / 2.).min(cell.size.height / 2.);
    let toward = |from: Pixels, to: Pixels| {
        if to > from {
            from + radius
        } else {
            from - radius
        }
    };
    let (turn_x, turn_y) = (toward(center.x, side), toward(center.y, edge));
    let mut path = PathBuilder::stroke(line);
    path.move_to(point(center.x, edge));
    path.line_to(point(center.x, turn_y));
    path.curve_to(point(turn_x, center.y), center);
    path.line_to(point(side, center.y));
    match path.build() {
        Ok(path) => window.paint_path(path, color),
        Err(error) => tracing::error!("a corner is not drawn: {error:#}"),
    }
}

/// How thick a light line is for a cell of that size.
pub(crate) fn thickness(cell: gpui_kit::Size<Pixels>, pixel: Pixels) -> Pixels {
    let whole = size(cell.width / pixel, cell.height / pixel);
    pixel * (whole.width / 8.).round().max(1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell() -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(0.)), size(px(9.), px(20.)))
    }

    fn drawn(character: char) -> Vec<[f32; 4]> {
        let Some(Sprite::Lines(lines)) = sprite(character) else {
            panic!("{character} is made of lines");
        };
        let bars = bars(lines, cell(), px(1.), px(1.)).into_iter();
        bars.map(|it| [it.left(), it.top(), it.right(), it.bottom()].map(f32::from))
            .collect()
    }

    #[test]
    fn the_characters_are_where_their_code_says() {
        for (character, lines) in [
            ('│', [1, 0, 1, 0]),
            ('┌', [0, 1, 1, 0]),
            ('┛', [2, 0, 0, 2]),
            ('├', [1, 1, 1, 0]),
            ('┤', [1, 0, 1, 1]),
            ('┬', [0, 1, 1, 1]),
            ('┴', [1, 1, 0, 1]),
            ('┼', [1, 1, 1, 1]),
            ('╋', [2, 2, 2, 2]),
            ('╴', [0, 0, 0, 1]),
            ('╿', [2, 0, 1, 0]),
        ] {
            assert_eq!(sprite(character), Some(Sprite::Lines(lines)), "{character}");
        }
        assert_eq!(
            sprite('▄'),
            Some(Sprite::Block {
                x: 0..8,
                y: 4..8,
                opacity: 1.
            })
        );
        assert_eq!(
            sprite('▌'),
            Some(Sprite::Block {
                x: 0..4,
                y: 0..8,
                opacity: 1.
            })
        );
        assert_eq!(
            sprite('▟'),
            Some(Sprite::Quarters([false, true, true, true]))
        );
        // Dashed and double lines are left to the font.
        assert!(!has('┄') && !has('═') && !has('a'));
    }

    #[test]
    fn a_line_goes_from_side_to_side_and_a_corner_has_no_hole() {
        assert_eq!(drawn('─'), [[0., 9., 4., 10.], [4., 9., 9., 10.]]);
        assert_eq!(drawn('│'), [[4., 0., 5., 10.], [4., 10., 5., 20.]]);
        // Down from the top of the line to the right, which starts at the left of the line down.
        assert_eq!(drawn('┌'), [[4., 9., 5., 20.], [4., 9., 9., 10.]]);
    }
}

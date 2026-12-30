//! Draws the screen of a terminal and listens to the mouse over it.
//!
//! `prepaint` walks the screen once ([`Grid`]) and shapes its texts, `paint` only repeats what is ready.

use std::rc::Rc;

use alacritty_terminal::index::Side;
use alacritty_terminal::vte::ansi::CursorShape;
use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, CursorStyle, DispatchPhase, Entity, Font,
    FontFeatures, FontStyle, FontWeight, Hitbox, HitboxBehavior, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, ShapedLine, SharedString, Size, StrikethroughStyle, Styled,
    TextAlign, TextRun, UnderlineStyle, Window, canvas, fill, font, outline, point,
    px,
};
use terminal::Size as TerminalSize;
use terminal::Spot;

use crate::TerminalView;
use crate::colors::Palette;
use crate::grid::{Grid, Look, Underline};

/// Smaller than this the emulator cannot be.
const SMALLEST: TerminalSize = TerminalSize {
    columns: 2,
    lines: 1,
};

/// Where the cells are in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub origin: Point<Pixels>,
    pub cell: Size<Pixels>,
}

impl Place {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a place out of the window is taken for the cell nearest to it"
    )]
    pub(crate) fn spot(&self, position: Point<Pixels>) -> Spot {
        let x = ((position.x - self.origin.x) / self.cell.width).max(0.);
        let y = (position.y - self.origin.y) / self.cell.height;
        Spot {
            line: y.floor() as i32,
            column: x as usize,
            side: if x.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            },
        }
    }

    fn rectangle(
        &self,
        lines: std::ops::Range<usize>,
        columns: std::ops::Range<usize>,
    ) -> Bounds<Pixels> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a screen has no more than thousands of cells"
        )]
        let at = |line: usize, column: usize| {
            point(
                self.origin.x + self.cell.width * column as f32,
                self.origin.y + self.cell.height * line as f32,
            )
        };
        Bounds::from_corners(
            at(lines.start, columns.start),
            at(lines.end, columns.end),
        )
    }
}

/// All that `paint` needs.
struct Ready {
    place: Place,
    hitbox: Hitbox,
    grid: Grid,
    /// The shaped texts in the order of the runs.
    texts: Vec<ShapedLine>,
    palette: Palette,
}

pub(crate) fn screen(
    view: Entity<TerminalView>,
    is_focused: bool,
) -> impl IntoElement {
    let painted = view.clone();
    canvas(
        move |bounds, window, cx| prepaint(&view, bounds, is_focused, window, cx),
        move |bounds, ready, window, cx| paint(&painted, bounds, ready, window, cx),
    )
    .size_full()
}

fn prepaint(
    view: &Entity<TerminalView>,
    bounds: Bounds<Pixels>,
    is_focused: bool,
    window: &mut Window,
    cx: &mut App,
) -> Ready {
    let settings = view.read(cx).settings(cx);
    let (family, size) = settings.terminal_font();
    let size = px(size);
    let plain = Font {
        // One character is one cell, also in a font that joins `->`.
        features: FontFeatures::disable_ligatures(),
        ..font(SharedString::from(family.to_string()))
    };
    let palette = Palette::of(cx);
    let text_system = window.text_system().clone();
    let font_id = text_system.resolve_font(&plain);
    // The height of the font and by default no more, or the lines of a frame would not join.
    let height =
        text_system.ascent(font_id, size) + text_system.descent(font_id, size).abs();
    let height = height * settings.terminal_line_height();
    let width = text_system.ch_advance(font_id, size);
    let place = Place {
        origin: bounds.origin,
        cell: gpui_kit::size(
            width.unwrap_or_else(|error| {
                tracing::warn!("the font has no digits: {error:#}");
                size * 0.6
            }),
            height.ceil(),
        ),
    };

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "it is meant: only whole cells fit, and of a size under zero none"
    )]
    let whole = |cells: f32| cells as usize;
    let fits = TerminalSize {
        columns: whole(bounds.size.width / place.cell.width).max(SMALLEST.columns),
        lines: whole(bounds.size.height / place.cell.height).max(SMALLEST.lines),
    };
    let terminal = view.update(cx, |view, cx| {
        view.placed(place, fits, cx);
        view.terminal().clone()
    });
    let grid = {
        let mut screen = terminal.read(cx).screen();
        screen.colors = palette.asked();
        Grid::of(&screen, &palette, is_focused)
    };

    let texts = grid.runs.iter().map(|run| {
        let runs = [text_run(run.text.len(), &plain, &run.look)];
        // Each character of a plain text is put on its column. The others have one of their own.
        let cell = run.is_plain.then_some(place.cell.width);
        text_system.shape_line(run.text.clone().into(), size, &runs, cell)
    });
    let texts = texts.collect();
    Ready {
        place,
        hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
        grid,
        texts,
        palette,
    }
}

fn text_run(len: usize, plain: &Font, look: &Look) -> TextRun {
    let mut font = plain.clone();
    if look.is_bold {
        font.weight = FontWeight::BOLD;
    }
    if look.is_italic {
        font.style = FontStyle::Italic;
    }
    TextRun {
        len,
        font,
        color: look.color,
        background_color: None,
        underline: look.underline.map(|(kind, color)| UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: kind == Underline::Wavy,
        }),
        strikethrough: look.is_struck.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: Some(look.color),
        }),
    }
}

fn paint(
    view: &Entity<TerminalView>,
    bounds: Bounds<Pixels>,
    ready: Ready,
    window: &mut Window,
    cx: &mut App,
) {
    let Ready {
        place,
        hitbox,
        grid,
        texts,
        palette,
    } = ready;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for it in grid.fills {
            let bounds = place.rectangle(it.lines, it.columns);
            window.paint_quad(fill(bounds, it.color));
        }
        for (run, text) in grid.runs.iter().zip(&texts) {
            let cell =
                place.rectangle(run.line..run.line + 1, run.column..run.column + 1);
            let painted = text.paint(
                cell.origin,
                place.cell.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if let Err(error) = painted {
                tracing::error!("a text of a terminal is not drawn: {error:#}");
            }
        }
        if let Some(cursor) = grid.cursor {
            let mut bounds =
                place.rectangle(cursor.line..cursor.line + 1, cursor.columns);
            let color = palette.cursor;
            let quad = match cursor.shape {
                CursorShape::Beam => {
                    bounds.size.width = px(2.);
                    fill(bounds, color)
                }
                CursorShape::Underline => {
                    bounds.origin.y += bounds.size.height - px(2.);
                    bounds.size.height = px(2.);
                    fill(bounds, color)
                }
                _ => outline(bounds, color, BorderStyle::Solid),
            };
            window.paint_quad(quad);
        }
    });

    window.set_cursor_style(CursorStyle::IBeam, &hitbox);
    listen(view, &Rc::new(hitbox), window);
}

/// The mouse is listened to by the window and not by an element, as a selection goes on outside of the
/// terminal too.
fn listen(view: &Entity<TerminalView>, hitbox: &Rc<Hitbox>, window: &mut Window) {
    let (pressed, over) = (view.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble
            && event.button == MouseButton::Left
            && over.is_hovered(window)
        {
            pressed.update(cx, |view, cx| view.press(event, window, cx));
        }
    });
    let moved = view.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && moved.read(cx).is_selecting() {
            moved.update(cx, |view, cx| view.drag(event, cx));
        }
    });
    let released = view.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
            released.update(cx, |view, _| view.release());
        }
    });
    let (scrolled, over) = (view.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && over.should_handle_scroll(window) {
            scrolled.update(cx, |view, cx| view.wheel(event, cx));
            cx.stop_propagation();
        }
    });
}

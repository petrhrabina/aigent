//! The screen of a terminal, as what the program has printed makes it.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::Size;
use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{NamedColor, Processor, Rgb};

/// Where a word ends for a selection by two clicks. A path is one word.
const WORD_ENDS: &str = ",│`|\"' ()[]{}<>\t";

/// The colours a program can ask for, such as an editor that chooses between a dark and a light theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AskedColors {
    /// Of the text.
    pub foreground: Rgb,
    /// Behind the text.
    pub background: Rgb,
    /// Of the cursor.
    pub cursor: Rgb,
}

/// Hands on what the emulator says besides the change of the screen.
pub struct Listener(Sender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        // The other end is in the same `RawTerminal`.
        if self.0.send(event).is_err() {
            tracing::debug!("an event of a dropped terminal is lost");
        }
    }
}

/// What the program wants besides the screen.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Wish {
    /// An answer to it.
    Write(String),
    /// `None` is the name from before.
    Title(Option<String>),
}

/// The screen with its history, as the emulator has them.
pub struct RawTerminal {
    parser: Processor,
    term: Term<Listener>,
    events: Receiver<Event>,
    /// What a program gets when it asks for the colours of the window.
    pub colors: AskedColors,
}

struct Fits(Size);

impl Dimensions for Fits {
    fn total_lines(&self) -> usize {
        self.0.lines
    }

    fn screen_lines(&self) -> usize {
        self.0.lines
    }

    fn columns(&self) -> usize {
        self.0.columns
    }
}

impl RawTerminal {
    /// An empty screen.
    #[must_use]
    pub fn new(size: Size) -> Self {
        let config = Config {
            semantic_escape_chars: WORD_ENDS.to_string(),
            ..Config::default()
        };
        let (sender, events) = channel();
        Self {
            parser: Processor::new(),
            term: Term::new(config, &Fits(size), Listener(sender)),
            events,
            colors: AskedColors::default(),
        }
    }

    /// Takes over what the program has printed.
    pub fn advance(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    /// Whether the program has asked not to be drawn until it says so. What it prints meanwhile waits.
    pub(crate) fn is_held(&self) -> bool {
        self.parser.sync_timeout().sync_timeout().is_some()
    }

    /// Shows what waits, the program has not said so for too long.
    pub(crate) fn release(&mut self) {
        self.parser.stop_sync(&mut self.term);
    }

    pub(crate) fn wishes(&mut self) -> Vec<Wish> {
        let colors = self.colors;
        let wishes = self.events.try_iter().filter_map(|event| match event {
            Event::PtyWrite(text) => Some(Wish::Write(text)),
            Event::Title(title) => {
                Some(Wish::Title(Some(title).filter(|it| !it.trim().is_empty())))
            }
            Event::ResetTitle => Some(Wish::Title(None)),
            Event::ColorRequest(index, answer) => {
                let color = match index {
                    it if it == NamedColor::Foreground as usize => colors.foreground,
                    it if it == NamedColor::Background as usize => colors.background,
                    it if it == NamedColor::Cursor as usize => colors.cursor,
                    // Who asks for the others has its own when no answer comes.
                    _ => return None,
                };
                Some(Wish::Write(answer(color)))
            }
            // A program may not read or change the clipboard, and there is no bell.
            _ => None,
        });
        wishes.collect()
    }

    /// The screen to be drawn.
    #[must_use]
    pub fn term(&self) -> &Term<Listener> {
        &self.term
    }

    /// What the program has asked for, such as other keys for the arrows.
    #[must_use]
    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub(crate) fn resize(&mut self, size: Size) {
        self.term.resize(Fits(size));
    }

    /// Moves in the history, up when `lines` is above zero.
    pub fn scroll(&mut self, scroll: Scroll) {
        self.term.scroll_display(scroll);
    }

    /// The place in the history for a cell on the screen. One out of it is on its edge.
    fn point(&self, line: i32, column: usize) -> Point {
        let last = self.term.screen_lines().saturating_sub(1);
        let last = i32::try_from(last).unwrap_or(i32::MAX);
        let offset = i32::try_from(self.term.grid().display_offset());
        let line = line.clamp(0, last) - offset.unwrap_or(0);
        Point::new(Line(line), Column(column.min(self.term.last_column().0)))
    }

    /// Begins a selection.
    pub fn select(&mut self, from: Spot, kind: SelectionType) {
        let point = self.point(from.line, from.column);
        self.term.selection = Some(Selection::new(kind, point, from.side));
    }

    /// Takes the end of the selection elsewhere.
    pub fn extend_selection(&mut self, to: Spot) {
        let point = self.point(to.line, to.column);
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, to.side);
        }
    }

    /// Returns whether there was one.
    pub(crate) fn deselect(&mut self) -> bool {
        self.term.selection.take().is_some()
    }

    /// The selected text.
    #[must_use]
    pub fn selected(&self) -> Option<String> {
        self.term.selection_to_string().filter(|it| !it.is_empty())
    }

    /// The text on the screen, without the spaces at the ends.
    #[must_use]
    pub fn text(&self) -> String {
        let first = self.point(0, 0);
        let last = self.point(i32::MAX, usize::MAX);
        self.term
            .bounds_to_string(first, last)
            .trim_end()
            .to_string()
    }
}

/// A place of the mouse: the line from the top of the screen, the column, and which half of the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    /// From the top of the screen, those of the history are below zero.
    pub line: i32,
    /// From the left.
    pub column: usize,
    /// The half of the cell.
    pub side: Side,
}

/// Shared by the task that reads the output and by the view that draws the screen.
pub(crate) type Shared = Arc<parking_lot::Mutex<RawTerminal>>;

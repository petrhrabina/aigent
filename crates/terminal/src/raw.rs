use std::sync::mpsc::{SendError, Sender};

use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Column, Line},
    term::{
        cell::{Flags, LineLength},
        test::TermSize,
    },
    vte::ansi,
};
use rpc::{proxy::ProxyRpcHandler, terminal::TermId};

use super::event::TermNotification;

pub struct EventProxy {
    term_id: TermId,
    proxy: ProxyRpcHandler,
    term_notification_tx: Sender<TermNotification>,
}

impl EventListener for EventProxy {
    fn send_event(&self, event: alacritty_terminal::event::Event) {
        match event {
            alacritty_terminal::event::Event::PtyWrite(s) => {
                self.proxy.terminal_write(self.term_id, s);
            }
            alacritty_terminal::event::Event::MouseCursorDirty => {
                if let Err(err) = self
                    .term_notification_tx
                    .send(TermNotification::RequestPaint(Default::default()))
                {
                    self.log_window_gone(err);
                }
            }
            alacritty_terminal::event::Event::Title(s) => {
                if let Err(err) =
                    self.term_notification_tx.send(TermNotification::SetTitle {
                        term_id: self.term_id,
                        title: s,
                    })
                {
                    self.log_window_gone(err);
                }
            }
            _ => (),
        }
    }
}

impl EventProxy {
    fn log_window_gone(&self, err: SendError<TermNotification>) {
        tracing::debug!(
            "an event of the terminal {:?} is dropped, its window tab is gone: {err}",
            self.term_id
        );
    }
}

pub struct RawTerminal {
    pub parser: ansi::Processor,
    pub term: Term<EventProxy>,
    pub scroll_delta: f64,
}

impl RawTerminal {
    pub fn new(
        term_id: TermId,
        proxy: ProxyRpcHandler,
        term_notification_tx: Sender<TermNotification>,
    ) -> Self {
        let config = alacritty_terminal::term::Config {
            semantic_escape_chars: ",│`|\"' ()[]{}<>\t".to_string(),
            ..Default::default()
        };
        let event_proxy = EventProxy {
            term_id,
            proxy,
            term_notification_tx,
        };

        let size = TermSize::new(50, 30);
        let term = Term::new(config, &size, event_proxy);
        let parser = ansi::Processor::new();

        Self {
            parser,
            term,
            scroll_delta: 0.0,
        }
    }

    pub(crate) fn update_content(&mut self, content: Vec<u8>) {
        for byte in content {
            self.parser.advance(&mut self.term, byte);
        }
    }

    pub fn output(&self, line_num: usize) -> Vec<String> {
        let grid = self.term.grid();
        let mut lines = Vec::with_capacity(5);
        let mut rows = Vec::new();
        for line in (grid.topmost_line().0..=grid.bottommost_line().0)
            .map(Line)
            .rev()
        {
            let row_cell = &grid[line];
            if row_cell[Column(row_cell.len() - 1)]
                .flags
                .contains(Flags::WRAPLINE)
            {
                rows.push(row_cell);
            } else {
                if !rows.is_empty() {
                    let mut new_line = Vec::new();
                    std::mem::swap(&mut rows, &mut new_line);
                    let line_str: String = new_line
                        .into_iter()
                        .rev()
                        .flat_map(|x| {
                            x.into_iter().take(x.line_length().0).map(|x| x.c)
                        })
                        .collect();
                    lines.push(line_str);
                    if lines.len() >= line_num {
                        break;
                    }
                }
                rows.push(row_cell);
            }
        }
        lines
    }
}

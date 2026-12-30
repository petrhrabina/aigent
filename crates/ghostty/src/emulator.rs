//! The terminal itself, by the library of Ghostty. It lives on a thread of its own: it reads what the
//! program prints, turns keys and the mouse to what the program understands, and gives the window a
//! [`Frame`] each time the window is ready for another one.

use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, never, select, unbounded};
use futures::channel::mpsc::UnboundedSender;
use libghostty_vt::color::PaletteIndex;
use libghostty_vt::effect::{
    ClipboardMime, ClipboardWrite, ConformanceLevel, DeviceAttributeFeature,
    DeviceAttributes, DeviceType, OnBell, OnClipboardWrite, OnColorScheme,
    OnDeviceAttributes, OnPtyWrite, OnRenderHold, OnSize, OnTitleChanged,
    OnXtversion, PrimaryDeviceAttributes, Replied, SecondaryDeviceAttributes,
    TertiaryDeviceAttributes,
};
use libghostty_vt::mode::Mode;
use libghostty_vt::paste;
use libghostty_vt::point::{Coordinate, Point, Space};
use libghostty_vt::report::{ColorScheme, SizeReportSize};
use libghostty_vt::screen::{CellSemanticContent, CellWide, Screen as Which};
use libghostty_vt::search::{MatchBuffer, Search, Status};
use libghostty_vt::selection::Adjustment;
use libghostty_vt::selection::gesture::{
    Autoscroll, AutoscrollTickEvent, DragEvent, Geometry, Gesture, PressEvent,
    ReleaseEvent,
};
use libghostty_vt::style::StyleColor;
use libghostty_vt::terminal::ScrollViewport;
use libghostty_vt::{Terminal, fmt, focus, key, mouse};
use rpc::core::CoreRpc;

use crate::config::{Config, OptionAsAlt};
use crate::error::Error;
use crate::frame::{Frame, Link, Marks, Screen, Span};
use crate::keybinds::Scroll;
use crate::links;
use crate::shell::{Output, Shell, Size};

/// A program that has stopped the drawing and does not go on is not waited for any longer.
const HOLD: Duration = Duration::from_secs(1);

/// How often the history moves under a selection that is pulled over the edge.
const AUTOSCROLL: Duration = Duration::from_millis(15);

/// How much output is read before the window has its turn.
const BATCH: usize = 1 << 20;

/// Two presses within this time are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// How many bytes the pictures of a terminal can have.
const PICTURES: u64 = 320_000_000;

/// How many lines a wrapped address can have.
const LINK_LINES: u16 = 20;

/// What a key press is for the terminal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeyInput {
    pub action: key::Action,
    pub key: key::Key,
    pub modifiers: key::Mods,
    /// Those that the keyboard has used to make the text.
    pub consumed: key::Mods,
    pub text: Option<String>,
    /// What the key writes alone.
    pub unshifted: char,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MouseAction {
    Press(mouse::Button),
    Release(mouse::Button),
    Move,
    /// By that many lines, up is positive.
    Wheel(i32),
}

/// The place is from the first cell, in the pixels of the display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MouseInput {
    pub action: MouseAction,
    pub x: f32,
    pub y: f32,
    pub modifiers: key::Mods,
    /// The press has only brought the user to this terminal.
    pub is_coming: bool,
}

/// What the window tells the terminal.
#[derive(Debug)]
pub(crate) enum Command {
    /// The last frame is drawn, so there can be another one.
    Drawn,
    Resize(Size),
    Configure(Arc<Config>),
    Key(KeyInput),
    /// A text for the program as it is.
    Write(Vec<u8>),
    Paste {
        text: String,
        /// The user knows that a line of it is run at once.
        is_allowed: bool,
    },
    Mouse(MouseInput),
    Focus(bool),
    Scroll(Scroll),
    SelectAll,
    AdjustSelection(Adjustment),
    Copy,
    /// The text to look for, an empty one ends the search.
    Search(String),
    /// Takes the selected text for the one to look for.
    SearchSelection,
    /// Whether to the next one, which is the older one.
    NavigateSearch(bool),
    ClearScreen,
    Reset,
}

/// What the terminal tells the window.
#[derive(Debug)]
pub(crate) enum Event {
    /// The shell runs, that is the number of its process.
    Started(u32),
    Frame(Box<Frame>),
    Title(String),
    Bell,
    Copy(String),
    /// The text can run a command by itself, so the user is asked first.
    UnsafePaste(String),
    Open(String),
    /// The selected text that is now looked for.
    Searched(String),
    /// With the exit code, `None` after a signal.
    Ended(Option<i32>),
    Failed(String),
}

/// The way to a terminal. It ends when this is dropped, with all that runs in it.
pub(crate) struct Emulator {
    commands: Sender<Command>,
}

impl Emulator {
    /// Starts the shell in the folder. Whether it runs is said by the events.
    pub fn start(
        config: Arc<Config>,
        folder: PathBuf,
        size: Size,
        events: UnboundedSender<Event>,
    ) -> Result<Self, Error> {
        let (commands, received) = unbounded();
        let run = move || {
            let heard = events.clone();
            let ran = Shell::start(&config, &folder, size).and_then(|shell| {
                let shown = heard.unbounded_send(Event::Started(shell.pid()));
                if shown.is_err() {
                    tracing::debug!("the window has gone before its shell");
                }
                let core = Core::new(&config, size, Some(shell), events)?;
                core.run(&received);
                Ok(())
            });
            if let Err(error) = ran {
                tracing::error!("a terminal does not run: {error}");
                if heard
                    .unbounded_send(Event::Failed(error.to_string()))
                    .is_err()
                {
                    tracing::debug!("nobody is there to be told of it");
                }
            }
        };
        thread::Builder::new()
            .name("ghostty".into())
            .spawn(run)
            .map_err(Error::Thread)?;
        Ok(Self { commands })
    }

    pub fn tell(&self, command: Command) {
        if self.commands.send(command).is_err() {
            // It has said why before.
            tracing::debug!("a terminal that does not run is told something");
        }
    }
}

/// What the library calls while it reads the output has only this, not the whole [`Core`].
struct Answers {
    /// For the program.
    replies: Rc<RefCell<Vec<u8>>>,
    events: UnboundedSender<Event>,
    size: Rc<Cell<Size>>,
    screen: Rc<RefCell<Screen>>,
    hold: Rc<RefCell<Hold>>,
}

/// The time when the program does not want to be seen drawing.
#[derive(Default)]
struct Hold {
    since: Option<Instant>,
    /// What is to be seen in the meantime, until it is shown.
    frame: Option<Frame>,
    /// What the last frame had, so that this one has it too.
    marks: Marks,
}

impl Answers {
    fn tell(&self, event: Event) {
        if self.events.unbounded_send(event).is_err() {
            tracing::debug!("the window of a terminal is gone");
        }
    }
}

impl OnPtyWrite for Answers {
    fn on_pty_write<'t>(&mut self, _: &'t Terminal<'_>, data: &'t [u8]) {
        self.replies.borrow_mut().extend_from_slice(data);
    }
}

impl OnBell for Answers {
    fn on_bell(&mut self, _: &Terminal<'_>) {
        self.tell(Event::Bell);
    }
}

impl OnTitleChanged for Answers {
    fn on_title_changed(&mut self, terminal: &Terminal<'_>) {
        match terminal.title() {
            Ok(title) => self.tell(Event::Title(text(title))),
            Err(error) => tracing::error!("the title cannot be read: {error}"),
        }
    }
}

impl OnSize for Answers {
    fn on_size(&mut self, _: &Terminal<'_>) -> Option<SizeReportSize> {
        let size = self.size.get();
        Some(SizeReportSize {
            rows: size.rows,
            columns: size.columns,
            cell_width: size.cell_width.into(),
            cell_height: size.cell_height.into(),
        })
    }
}

impl OnXtversion for Answers {
    fn on_xtversion<'t>(&mut self, _: &'t Terminal<'_>) -> Option<&'t [u8]> {
        Some(concat!("ghostty ", env!("CARGO_PKG_VERSION")).as_bytes())
    }
}

impl OnDeviceAttributes for Answers {
    /// As Ghostty answers: colours, and that a program can write to the clipboard.
    fn on_device_attributes(
        &mut self,
        _: &Terminal<'_>,
    ) -> Option<DeviceAttributes> {
        Some(DeviceAttributes {
            primary: PrimaryDeviceAttributes::new(
                ConformanceLevel::VT220,
                &[
                    DeviceAttributeFeature::ANSI_COLOR,
                    DeviceAttributeFeature(52),
                ],
            ),
            secondary: SecondaryDeviceAttributes {
                device_type: DeviceType::VT220,
                firmware_version: 10,
                rom_cartridge: 0,
            },
            tertiary: TertiaryDeviceAttributes::default(),
        })
    }
}

impl OnColorScheme for Answers {
    fn on_color_scheme(&mut self, terminal: &Terminal<'_>) -> Option<ColorScheme> {
        let background = match terminal.bg_color() {
            Ok(background) => background?,
            Err(error) => {
                tracing::error!("the background is not known: {error}");
                return None;
            }
        };
        Some(if background.perceived_luminance() > 0.5 {
            ColorScheme::Light
        } else {
            ColorScheme::Dark
        })
    }
}

impl OnClipboardWrite for Answers {
    fn on_clipboard_write<'t>(
        &mut self,
        _: &'t Terminal<'_>,
        write: ClipboardWrite<'t>,
    ) -> Replied {
        let copied = write
            .contents()
            .find(|it| it.mime.starts_with(b"text/plain"));
        if let Some(copied) = copied {
            self.tell(Event::Copy(text(copied.data)));
        }
        write.reply(Ok(())).finish()
    }
}

impl OnRenderHold for Answers {
    fn on_render_hold(&mut self, terminal: &Terminal<'_>, is_held: bool) {
        let mut hold = self.hold.borrow_mut();
        if !is_held {
            hold.since = None;
            hold.frame = None;
            return;
        }
        hold.since = Some(Instant::now());
        // What is on the screen now is what the program wants to be seen until it has drawn the next one.
        match self.screen.borrow_mut().capture(terminal, &hold.marks) {
            Ok(frame) => hold.frame = Some(frame),
            Err(error) => tracing::error!("a frame is not made: {error}"),
        }
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The selection as the mouse makes it.
struct Selecting {
    gesture: Gesture<'static>,
    press: PressEvent<'static>,
    drag: DragEvent<'static>,
    release: ReleaseEvent<'static>,
    tick: AutoscrollTickEvent<'static>,
    /// The mouse button is held and makes a selection.
    is_on: bool,
    /// When the history moves by itself, as the mouse is over the edge.
    next_tick: Option<Instant>,
}

struct Core {
    terminal: Terminal<'static>,
    shell: Option<Shell>,
    events: UnboundedSender<Event>,
    config: Arc<Config>,
    size: Rc<Cell<Size>>,
    replies: Rc<RefCell<Vec<u8>>>,
    screen: Rc<RefCell<Screen>>,
    hold: Rc<RefCell<Hold>>,

    keys: key::Encoder<'static>,
    key: key::Event<'static>,
    mice: mouse::Encoder<'static>,
    mouse: mouse::Event<'static>,
    /// The buttons that the program knows to be held.
    held: Vec<mouse::Button>,
    /// Where the mouse was the last time.
    last_mouse: Option<MouseInput>,
    /// The address that was pressed, it is opened when it is let go over it.
    pressed_link: Option<String>,
    selecting: Selecting,

    search: Option<Search<'static>>,
    matches: MatchBuffer,
    marks: Marks,

    /// The clock for selections and for moving pictures.
    start: Instant,
    next_picture: Option<Instant>,
    /// The window waits for a frame.
    is_wanted: bool,
    /// Something has happened since the last frame.
    is_changed: bool,
}

impl Core {
    fn new(
        config: &Arc<Config>,
        size: Size,
        shell: Option<Shell>,
        events: UnboundedSender<Event>,
    ) -> Result<Self, Error> {
        let mut terminal = Terminal::new(size.columns, size.rows)?;
        let replies = Rc::default();
        let hold = Rc::default();
        let screen = Rc::new(RefCell::new(Screen::new(config)?));
        let size = Rc::new(Cell::new(size));
        terminal
            .register_effects(Answers {
                replies: Rc::clone(&replies),
                events: events.clone(),
                size: size.clone(),
                screen: screen.clone(),
                hold: Rc::clone(&hold),
            })?
            .with_on_pty_write()?
            .with_on_bell()?
            .with_on_title_changed()?
            .with_on_size()?
            .with_on_xtversion()?
            .with_on_device_attributes()?
            .with_on_color_scheme()?
            .with_on_clipboard_write()?
            .with_on_render_hold()?;
        // A family of emoji is one character of two cells.
        terminal
            .set_default_mode(Mode::GRAPHEME_CLUSTER, true)?
            .set_terminfo_name(&b"xterm-ghostty"[..])?
            .set_kitty_image_storage_limit(PICTURES)?
            .allow_kitty_image_from_file(true)?
            .set_kitty_image_temp_file_dir(&*std::env::temp_dir())?
            .allow_kitty_image_from_shared_mem(true)?;
        let mut press = PressEvent::new()?;
        press.set_repeat_interval(DOUBLE_CLICK)?;
        let mut core = Self {
            terminal,
            shell,
            events,
            config: config.clone(),
            size,
            replies,
            screen,
            hold,
            keys: key::Encoder::new()?,
            key: key::Event::new()?,
            mice: mouse::Encoder::new()?,
            mouse: mouse::Event::new()?,
            held: Vec::new(),
            last_mouse: None,
            pressed_link: None,
            selecting: Selecting {
                gesture: Gesture::new()?,
                press,
                drag: DragEvent::new()?,
                release: ReleaseEvent::new()?,
                tick: AutoscrollTickEvent::new()?,
                is_on: false,
                next_tick: None,
            },
            search: None,
            matches: MatchBuffer::new(),
            marks: Marks::default(),
            start: Instant::now(),
            next_picture: None,
            is_wanted: true,
            is_changed: true,
        };
        core.configure()?;
        core.fit()?;
        Ok(core)
    }

    fn configure(&mut self) -> Result<(), Error> {
        let config = &self.config;
        self.terminal
            .set_default_fg_color(config.foreground)?
            .set_default_bg_color(config.background)?
            .set_default_cursor_color(config.cursor_color)?
            .set_default_color_palette(config.whole_palette())?
            .set_default_cursor_style(config.cursor_style)?
            .enable_default_cursor_blink(config.cursor_blink.unwrap_or(true))?
            .set_scrollback_max_bytes(Some(config.scrollback_bytes))?
            .set_scrollback_max_lines(config.scrollback_lines)?;
        self.screen.borrow_mut().configure(config);
        Ok(())
    }

    /// Tells the terminal of its size.
    fn fit(&mut self) -> Result<(), Error> {
        let size = self.size.get();
        self.terminal.resize(
            size.columns,
            size.rows,
            size.cell_width.into(),
            size.cell_height.into(),
        )?;
        self.mice.set_size(mouse::EncoderSize {
            screen_width: u32::from(size.columns) * u32::from(size.cell_width),
            screen_height: u32::from(size.rows) * u32::from(size.cell_height),
            // They cannot be zeros.
            cell_width: size.cell_width.max(1).into(),
            cell_height: size.cell_height.max(1).into(),
            ..mouse::EncoderSize::default()
        })?;
        Ok(())
    }

    /// Until the window lets it go.
    fn run(mut self, commands: &Receiver<Command>) {
        let nothing = never();
        loop {
            let shell = self.shell.as_ref();
            let output = shell.map_or(&nothing, Shell::messages).clone();
            select! {
                recv(commands) -> command => match command {
                    Ok(command) => self.obey(command),
                    Err(_) => return,
                },
                recv(output) -> message => match message {
                    Ok(message) => { self.hear(message); }
                    Err(_) => self.shell = None,
                },
                default(self.pause()) => {}
            }
            // All that is there already, and then the window has its turn.
            let mut read = 0;
            loop {
                match commands.try_recv() {
                    Ok(command) => {
                        self.obey(command);
                        continue;
                    }
                    Err(error) if error.is_disconnected() => return,
                    Err(_) => {}
                }
                match output.try_recv() {
                    Ok(message) if read < BATCH => read += self.hear(message),
                    Ok(message) => {
                        self.hear(message);
                        break;
                    }
                    Err(_) => break,
                }
            }
            if let Err(error) = self.go_on() {
                tracing::error!("a terminal cannot go on as it should: {error}");
            }
        }
    }

    /// How long nothing has to be done by itself.
    fn pause(&self) -> Duration {
        let held = self.hold.borrow().since.map(|it| it + HOLD);
        let next = [held, self.selecting.next_tick, self.next_picture];
        let next = next.into_iter().flatten().min();
        next.map_or(Duration::from_secs(3600), |it| {
            it.saturating_duration_since(Instant::now())
        })
    }

    fn tell(&self, event: Event) {
        if self.events.unbounded_send(event).is_err() {
            tracing::debug!("the window of a terminal is gone");
        }
    }

    /// Returns how many bytes it was.
    fn hear(&mut self, message: CoreRpc) -> usize {
        self.is_changed = true;
        match Shell::output(message) {
            Some(Output::Bytes(bytes)) => {
                self.terminal.vt_write(&bytes);
                self.reply();
                if let Some(shell) = &self.shell {
                    shell.took(bytes.len());
                }
                bytes.len()
            }
            Some(Output::Ended(code)) => {
                self.shell = None;
                self.tell(Event::Ended(code));
                0
            }
            None => 0,
        }
    }

    /// What the library has answered to the program.
    fn reply(&mut self) {
        let replies = std::mem::take(&mut *self.replies.borrow_mut());
        self.write(replies);
    }

    fn write(&mut self, bytes: Vec<u8>) {
        if let Some(shell) = self.shell.as_ref().filter(|_| !bytes.is_empty()) {
            shell.write(bytes);
        }
    }

    fn obey(&mut self, command: Command) {
        if matches!(command, Command::Drawn) {
            self.is_wanted = true;
            return;
        }
        self.is_changed = true;
        if let Err(error) = self.try_to_obey(command) {
            tracing::error!("a terminal cannot do what it is told: {error}");
        }
        self.reply();
    }

    fn try_to_obey(&mut self, command: Command) -> Result<(), Error> {
        match command {
            Command::Drawn => {}
            Command::Resize(size) => {
                self.size.set(size);
                self.fit()?;
                if let Some(shell) = &self.shell {
                    shell.resize(size);
                }
            }
            Command::Configure(config) => {
                self.config = config;
                self.configure()?;
            }
            Command::Key(input) => self.press_key(&input)?,
            Command::Write(bytes) => {
                self.typed()?;
                self.write(bytes);
            }
            Command::Paste { text, is_allowed } => self.paste(text, is_allowed)?,
            Command::Mouse(input) => self.use_mouse(input)?,
            Command::Focus(is_focused) => {
                if self.terminal.mode(Mode::FOCUS_EVENT)? {
                    let event = if is_focused {
                        focus::Event::Gained
                    } else {
                        focus::Event::Lost
                    };
                    let mut bytes = [0; 8];
                    let length = event.encode(&mut bytes)?;
                    self.write(bytes[..length].to_vec());
                }
            }
            Command::Scroll(scroll) => self.scroll(scroll)?,
            Command::SelectAll => {
                self.marks.is_selection_found = false;
                let all = self.terminal.select_all()?;
                self.terminal.set_selection(all)?;
            }
            Command::AdjustSelection(by) => {
                if let Some(mut selection) = self.terminal.selection()? {
                    selection.adjust(by)?;
                    self.terminal.set_selection(Some(selection))?;
                }
            }
            Command::Copy => {
                if let Some(text) = self.selected()? {
                    self.tell(Event::Copy(text));
                }
            }
            Command::Search(needle) => self.search(&needle)?,
            Command::SearchSelection => {
                if let Some(text) = self.selected()? {
                    self.search(&text)?;
                    self.tell(Event::Searched(text));
                }
            }
            Command::NavigateSearch(is_next) => self.go_to_found(is_next)?,
            Command::ClearScreen => self.clear()?,
            Command::Reset => self.terminal.reset(),
        }
        Ok(())
    }

    /// The history comes back to its end and the selection goes away when the user types.
    fn typed(&mut self) -> Result<(), Error> {
        self.terminal.scroll_viewport(ScrollViewport::Bottom)?;
        self.terminal.set_selection(None)?;
        self.marks.is_selection_found = false;
        Ok(())
    }

    fn press_key(&mut self, input: &KeyInput) -> Result<(), Error> {
        let bytes = self.encoded(input)?;
        if !bytes.is_empty() {
            if input.action != key::Action::Release {
                self.typed()?;
            }
            self.write(bytes);
        }
        Ok(())
    }

    fn encoded(&mut self, input: &KeyInput) -> Result<Vec<u8>, Error> {
        let option_as_alt = match self.config.option_as_alt {
            OptionAsAlt::No => key::OptionAsAlt::False,
            OptionAsAlt::Yes => key::OptionAsAlt::True,
            OptionAsAlt::Left => key::OptionAsAlt::Left,
            OptionAsAlt::Right => key::OptionAsAlt::Right,
        };
        self.key
            .set_action(input.action)
            .set_key(input.key)
            .set_mods(input.modifiers)
            .set_consumed_mods(input.consumed)
            .set_unshifted_codepoint(input.unshifted)
            .set_utf8(input.text.as_deref());
        let mut bytes = Vec::new();
        self.keys
            .set_options_from_terminal(&self.terminal)
            .set_macos_option_as_alt(option_as_alt)
            .encode_to_vec(&self.key, &mut bytes)?;
        Ok(bytes)
    }

    fn paste(&mut self, text: String, is_allowed: bool) -> Result<(), Error> {
        let options = paste::Options::new().with_allow_unsafe(is_allowed);
        let kinds = [ClipboardMime::new(b"text/plain")];
        let pasted = self
            .terminal
            .paste(options, &kinds, |_, to| to.write_all(text.as_bytes()));
        match pasted {
            Ok(_) => self.typed(),
            Err(libghostty_vt::Error::Rejected) => {
                self.tell(Event::UnsafePaste(text));
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn scroll(&mut self, scroll: Scroll) -> Result<(), Error> {
        let rows = isize::try_from(self.size.get().rows).unwrap_or(isize::MAX);
        self.terminal.scroll_viewport(match scroll {
            Scroll::Top => ScrollViewport::Top,
            Scroll::Bottom => ScrollViewport::Bottom,
            Scroll::Pages(pages) => ScrollViewport::Delta(pages * rows),
            Scroll::Lines(lines) => ScrollViewport::Delta(lines),
            Scroll::Prompts(prompts) => ScrollViewport::DeltaPrompt(prompts),
        })?;
        Ok(())
    }

    /// As in Ghostty: a program with the whole screen keeps it, and a shell draws its prompt again.
    fn clear(&mut self) -> Result<(), Error> {
        if self.terminal.active_screen()? == Which::Alternate {
            return Ok(());
        }
        if self.terminal.is_cursor_at_prompt()? {
            self.terminal.vt_write(b"\x1b[3J");
            self.write(vec![0x0c]);
        } else {
            self.terminal.vt_write(b"\x1b[H\x1b[2J\x1b[3J");
        }
        Ok(())
    }

    fn selected(&self) -> Result<Option<String>, Error> {
        let Some(selection) = self.terminal.selection()? else {
            return Ok(None);
        };
        let mut formatter = fmt::Formatter::new(&self.terminal)?;
        formatter
            .set_selection(Some(selection))?
            .set_unwrap(true)?
            .set_trim(true)?;
        let bytes = formatter.format_alloc(None)?;
        Ok(Some(text(&bytes)).filter(|it| !it.is_empty()))
    }

    // The mouse

    /// The nearest cell of the screen.
    fn cell_at(&self, x: f32, y: f32) -> Coordinate {
        let size = self.size.get();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a place out of the screen is taken for the cell nearest to it"
        )]
        let nth = |at: f32, cell: u16, count: u16| {
            let nth = (at / f32::from(cell.max(1))).max(0.) as u16;
            nth.min(count.saturating_sub(1))
        };
        Coordinate {
            x: nth(x, size.cell_width, size.columns),
            y: nth(y, size.cell_height, size.rows).into(),
        }
    }

    fn use_mouse(&mut self, input: MouseInput) -> Result<(), Error> {
        self.last_mouse = Some(input);
        // Shift takes the mouse from the program.
        let is_shift = input.modifiers.contains(key::Mods::SHIFT);
        let is_tracked = self.terminal.is_mouse_tracking()? && !is_shift;
        let link = self.link_at(input)?;
        match input.action {
            MouseAction::Press(mouse::Button::Left) if link.is_some() => {
                self.pressed_link = link.as_ref().map(|it| it.address.clone());
            }
            MouseAction::Press(button) if is_tracked => {
                self.held.push(button);
                self.report(input, mouse::Action::Press, Some(button))?;
            }
            MouseAction::Press(mouse::Button::Left) => {
                self.start_selection(input)?;
            }
            MouseAction::Release(button) => {
                let pressed = self.pressed_link.take();
                if let (Some(pressed), Some(link)) = (pressed, &link)
                    && pressed == link.address
                {
                    self.tell(Event::Open(pressed));
                }
                if let Some(at) = self.held.iter().position(|it| *it == button) {
                    self.held.remove(at);
                    self.report(input, mouse::Action::Release, Some(button))?;
                } else if button == mouse::Button::Left {
                    self.end_selection(input)?;
                }
            }
            MouseAction::Move if self.selecting.is_on => {
                self.extend_selection(input)?;
            }
            MouseAction::Move if is_tracked => {
                let button = self.held.last().copied();
                self.report(input, mouse::Action::Motion, button)?;
            }
            MouseAction::Press(_) | MouseAction::Move => {}
            MouseAction::Wheel(lines) => self.wheel(input, lines, is_tracked)?,
        }
        self.marks.link = link;
        Ok(())
    }

    /// Tells the program of the mouse. Whether and how it wants to know is in the terminal.
    fn report(
        &mut self,
        input: MouseInput,
        action: mouse::Action,
        button: Option<mouse::Button>,
    ) -> Result<(), Error> {
        self.mouse
            .set_action(action)
            .set_button(button)
            .set_mods(input.modifiers)
            .set_position(mouse::Position {
                x: input.x.max(0.),
                y: input.y.max(0.),
            });
        let mut bytes = Vec::new();
        self.mice
            .set_options_from_terminal(&self.terminal)
            .set_any_button_pressed(!self.held.is_empty())
            .set_track_last_cell(true)
            .encode_to_vec(&self.mouse, &mut bytes)?;
        self.write(bytes);
        Ok(())
    }

    /// The program gets it, or it moves the history. A program with the whole screen that knows no mouse
    /// gets the arrows.
    fn wheel(
        &mut self,
        input: MouseInput,
        lines: i32,
        is_tracked: bool,
    ) -> Result<(), Error> {
        let is_up = lines > 0;
        if is_tracked {
            let button = if is_up {
                mouse::Button::Four
            } else {
                mouse::Button::Five
            };
            for _ in 0..lines.unsigned_abs() {
                self.report(input, mouse::Action::Press, Some(button))?;
            }
            return Ok(());
        }
        let is_whole = self.terminal.active_screen()? == Which::Alternate;
        if is_whole && self.terminal.mode(Mode::ALT_SCROLL)? {
            let arrow = KeyInput {
                action: key::Action::Press,
                key: if is_up {
                    key::Key::ArrowUp
                } else {
                    key::Key::ArrowDown
                },
                modifiers: key::Mods::empty(),
                consumed: key::Mods::empty(),
                text: None,
                unshifted: '\0',
            };
            let count = usize::try_from(lines.unsigned_abs()).unwrap_or(0);
            let bytes = self.encoded(&arrow)?.repeat(count);
            self.write(bytes);
            return Ok(());
        }
        let delta = isize::try_from(-lines).unwrap_or(0);
        self.terminal
            .scroll_viewport(ScrollViewport::Delta(delta))?;
        Ok(())
    }

    fn start_selection(&mut self, input: MouseInput) -> Result<(), Error> {
        self.marks.is_selection_found = false;
        self.selecting.is_on = true;
        // With shift the last selection goes on to here.
        if input.modifiers.contains(key::Mods::SHIFT)
            && self.terminal.selection()?.is_some()
        {
            return self.extend_selection(input);
        }
        let at = Point::Viewport(self.cell_at(input.x, input.y));
        let cell = self.terminal.grid_ref(at)?;
        let selection = self
            .selecting
            .press
            .set_repeat_distance(f64::from(self.size.get().cell_width))?
            .set_time(self.start.elapsed())?
            .set_position(input.x.into(), input.y.into())?
            .apply(&mut self.selecting.gesture, &self.terminal, cell)?;
        self.terminal.set_selection(selection)?;
        Ok(())
    }

    fn geometry(&self) -> Geometry {
        let size = self.size.get();
        Geometry {
            columns: size.columns.into(),
            cell_width: size.cell_width.max(1).into(),
            padding_left: 0,
            screen_height: u32::from(size.rows) * u32::from(size.cell_height),
        }
    }

    fn extend_selection(&mut self, input: MouseInput) -> Result<(), Error> {
        let at = Point::Viewport(self.cell_at(input.x, input.y));
        let cell = self.terminal.grid_ref(at)?;
        let geometry = self.geometry();
        let selection = self
            .selecting
            .drag
            .set_rectangle(input.modifiers.contains(key::Mods::ALT))?
            .set_position(input.x.into(), input.y.into())?
            .apply(&mut self.selecting.gesture, &self.terminal, cell, geometry)?;
        self.terminal.set_selection(selection)?;
        self.plan_autoscroll()
    }

    fn plan_autoscroll(&mut self) -> Result<(), Error> {
        let query = self.selecting.gesture.query(&self.terminal);
        let is_over = query.autoscroll()? != Autoscroll::None;
        self.selecting.next_tick = is_over.then(|| Instant::now() + AUTOSCROLL);
        Ok(())
    }

    fn autoscroll(&mut self) -> Result<(), Error> {
        let Some(input) = self.last_mouse else {
            return Ok(());
        };
        let cell = self.cell_at(input.x, input.y);
        let geometry = self.geometry();
        let selection = self
            .selecting
            .tick
            .set_rectangle(input.modifiers.contains(key::Mods::ALT))?
            .set_position(input.x.into(), input.y.into())?
            .apply(&mut self.selecting.gesture, &self.terminal, cell, geometry)?;
        self.terminal.set_selection(selection)?;
        self.is_changed = true;
        self.plan_autoscroll()
    }

    fn end_selection(&mut self, input: MouseInput) -> Result<(), Error> {
        if !std::mem::take(&mut self.selecting.is_on) {
            return Ok(());
        }
        self.selecting.next_tick = None;
        let query = self.selecting.gesture.query(&self.terminal);
        let is_click = query.click_count()? == 1 && !query.dragged()?;
        let at = Point::Viewport(self.cell_at(input.x, input.y));
        // The mouse can be let go out of the screen.
        let cell = self.terminal.grid_ref(at).ok();
        self.selecting.release.apply(
            &mut self.selecting.gesture,
            &self.terminal,
            cell,
        )?;
        if self.config.does_copy_on_select
            && let Some(text) = self.selected()?
        {
            self.tell(Event::Copy(text));
        }
        let is_plain = input.modifiers.is_empty() && !input.is_coming;
        if is_click && is_plain && self.config.does_click_move {
            let arrows = self.arrows_to(self.cell_at(input.x, input.y))?;
            self.write(arrows);
        }
        Ok(())
    }

    // The cursor in a command

    /// The arrows that move the cursor in the command that the user writes to a cell. The shell has to mark its prompt, as the integration does. A place in its lines but
    /// out of it is taken for its nearer end.
    fn arrows_to(&mut self, to: Coordinate) -> Result<Vec<u8>, Error> {
        let is_possible = self.terminal.is_cursor_at_prompt()?
            && self.terminal.viewport_active()?
            && self.terminal.active_screen()? == Which::Primary;
        if !is_possible {
            return Ok(Vec::new());
        }
        let from = Coordinate {
            x: self.terminal.cursor_x()?,
            y: self.terminal.cursor_y()?.into(),
        };
        let rows = self.rows_of_command(from.y)?;
        // A click elsewhere, such as into an output, says nothing of the command.
        if !rows.contains(&to.y) {
            return Ok(Vec::new());
        }
        let is_back = (to.y, to.x) < (from.y, from.x);
        let (start, end) = if is_back { (to, from) } else { (from, to) };
        let count = self.letters_between(start, end)?;
        let arrow = KeyInput {
            action: key::Action::Press,
            key: if is_back {
                key::Key::ArrowLeft
            } else {
                key::Key::ArrowRight
            },
            modifiers: key::Mods::empty(),
            consumed: key::Mods::empty(),
            text: None,
            unshifted: '\0',
        };
        Ok(self.encoded(&arrow)?.repeat(count))
    }

    fn cell(&self, x: u16, y: u32) -> Result<libghostty_vt::screen::Cell, Error> {
        let at = Point::Viewport(Coordinate { x, y });
        Ok(self.terminal.grid_ref(at)?.cell()?)
    }

    /// Whether the line has a part of the command in it, and whether it has a prompt.
    fn holds(&self, y: u32) -> Result<(bool, bool), Error> {
        let (mut has_input, mut has_prompt) = (false, false);
        for x in 0..self.size.get().columns {
            match self.cell(x, y)?.semantic_content()? {
                CellSemanticContent::Input => has_input = true,
                CellSemanticContent::Prompt => has_prompt = true,
                CellSemanticContent::Output => {}
            }
        }
        Ok((has_input, has_prompt))
    }

    /// The lines of the command around that of the cursor. It begins at a prompt.
    fn rows_of_command(&self, cursor: u32) -> Result<RangeInclusive<u32>, Error> {
        let (mut first, mut last) = (cursor, cursor);
        while first > 0 && !self.holds(first)?.1 {
            first -= 1;
        }
        while last + 1 < self.size.get().rows.into()
            && self.holds(last + 1)? == (true, false)
        {
            last += 1;
        }
        Ok(first..=last)
    }

    /// Whether it is only offered by the shell: `zsh-autosuggestions` writes the rest of an older command
    /// in the grey of the palette, and an arrow to the right would take it all.
    fn is_suggested(&self, x: u16, y: u32) -> Result<bool, Error> {
        let at = Point::Viewport(Coordinate { x, y });
        let style = self.terminal.grid_ref(at)?.style()?;
        Ok(style.fg_color == StyleColor::Palette(PaletteIndex(8)))
    }

    /// How many letters of the command are from one cell before the other one, with the ends of lines
    /// that the user has made.
    fn letters_between(
        &self,
        start: Coordinate,
        end: Coordinate,
    ) -> Result<usize, Error> {
        let columns = self.size.get().columns;
        let mut count = 0;
        for y in start.y..=end.y {
            let from = if y == start.y { start.x } else { 0 };
            let to = if y == end.y {
                end.x.min(columns)
            } else {
                columns
            };
            for x in from..to {
                let cell = self.cell(x, y)?;
                if cell.has_text()? && self.is_suggested(x, y)? {
                    return Ok(count);
                }
                let is_letter = cell.semantic_content()?
                    == CellSemanticContent::Input
                    && cell.has_text()?
                    && matches!(cell.wide()?, CellWide::Narrow | CellWide::Wide);
                count += usize::from(is_letter);
            }
            if y < end.y {
                let at = Point::Viewport(Coordinate { x: 0, y });
                let row = self.terminal.grid_ref(at)?.row()?;
                count += usize::from(!row.is_wrapped()?);
            }
        }
        Ok(count)
    }

    // Links

    /// The link under the mouse, while the command key is held.
    fn link_at(&self, input: MouseInput) -> Result<Option<Link>, Error> {
        let size = self.size.get();
        let is_in = input.x >= 0.
            && input.y >= 0.
            && input.x < f32::from(size.columns) * f32::from(size.cell_width)
            && input.y < f32::from(size.rows) * f32::from(size.cell_height);
        if !is_in || !input.modifiers.contains(key::Mods::SUPER) {
            return Ok(None);
        }
        let at = self.cell_at(input.x, input.y);
        let row = u16::try_from(at.y).unwrap_or(u16::MAX);
        match self.address_in(at.x, row)? {
            Some(address) => self.marked_link(at.x, row, address).map(Some),
            None => self.written_link(at.x, row),
        }
    }

    /// The address that the program has given to a cell.
    fn address_in(&self, x: u16, row: u16) -> Result<Option<String>, Error> {
        let at = Point::Viewport(Coordinate { x, y: row.into() });
        let cell = self.terminal.grid_ref(at)?;
        let mut address = vec![0; 256];
        let length = match cell.hyperlink_uri(&mut address) {
            Err(libghostty_vt::Error::OutOfSpace { required }) => {
                address.resize(required, 0);
                cell.hyperlink_uri(&mut address)?
            }
            length => length?,
        };
        Ok((length > 0).then(|| text(&address[..length])))
    }

    /// The neighbours in the line with the same address belong to it.
    fn marked_link(&self, x: u16, row: u16, address: String) -> Result<Link, Error> {
        let is_same = |x| -> Result<bool, Error> {
            Ok(self.address_in(x, row)?.as_deref() == Some(&address))
        };
        let (mut start, mut end) = (x, x + 1);
        while start > 0 && is_same(start - 1)? {
            start -= 1;
        }
        while end < self.size.get().columns && is_same(end)? {
            end += 1;
        }
        Ok(Link {
            address,
            spans: vec![Span {
                row,
                columns: start..end,
            }],
        })
    }

    /// An address that is only a text. It can go on in the next lines.
    fn written_link(&self, x: u16, row: u16) -> Result<Option<Link>, Error> {
        let size = self.size.get();
        let line = |row: u16| {
            let at = Coordinate {
                x: 0,
                y: row.into(),
            };
            self.terminal.grid_ref(Point::Viewport(at))?.row()
        };
        let mut first = row;
        while first > row.saturating_sub(LINK_LINES)
            && line(first)?.is_wrap_continuation()?
        {
            first -= 1;
        }
        let mut last = row;
        while last + 1 < size.rows.min(row + LINK_LINES)
            && line(last)?.is_wrapped()?
        {
            last += 1;
        }
        let mut written = String::new();
        // The place of each character: where it is in the text, its line and column.
        let mut places = Vec::new();
        let mut under = 0;
        for y in first..=last {
            for column in 0..size.columns {
                let at = Coordinate {
                    x: column,
                    y: y.into(),
                };
                let cell = self.terminal.grid_ref(Point::Viewport(at))?.cell()?;
                if (y, column) == (row, x) {
                    under = written.len();
                }
                if matches!(
                    cell.wide()?,
                    CellWide::SpacerTail | CellWide::SpacerHead
                ) {
                    continue;
                }
                places.push((written.len(), y, column));
                let character = cell.codepoint()?;
                written.push(if character == '\0' { ' ' } else { character });
            }
        }
        let Some(range) = links::address_at(&written, under) else {
            return Ok(None);
        };
        let mut spans: Vec<Span> = Vec::new();
        for (_, row, column) in
            places.into_iter().filter(|(at, ..)| range.contains(at))
        {
            match spans.last_mut() {
                Some(last) if last.row == row => last.columns.end = column + 1,
                _ => spans.push(Span {
                    row,
                    columns: column..column + 1,
                }),
            }
        }
        Ok(Some(Link {
            address: written[range].to_string(),
            spans,
        }))
    }

    // The search

    fn search(&mut self, needle: &str) -> Result<(), Error> {
        if self.marks.is_selection_found {
            self.marks.is_selection_found = false;
            self.terminal.set_selection(None)?;
        }
        if needle.is_empty() {
            self.search = None;
            return Ok(());
        }
        let search = match self.search.take() {
            Some(search) => search,
            None => Search::new(&self.terminal)?,
        };
        let search = self.search.insert(search);
        search.set_needle(&mut self.terminal, needle)?;
        Ok(())
    }

    fn go_to_found(&mut self, is_next: bool) -> Result<(), Error> {
        let Some(search) = &mut self.search else {
            return Ok(());
        };
        let found = if is_next {
            search.select_next(&self.terminal)?
        } else {
            search.select_prev(&self.terminal)?
        };
        if let Some(found) = found {
            self.terminal.set_selection(Some(found.selection()?))?;
            self.marks.is_selection_found = true;
        }
        Ok(())
    }

    /// Looks into what is new and finds what of it is on the screen.
    fn look_for_marks(&mut self) -> Result<(), Error> {
        self.marks.found.clear();
        self.marks.search = None;
        let Some(search) = &mut self.search else {
            return Ok(());
        };
        search.feed(&self.terminal)?;
        // A long history is searched by parts, so that the terminal is not still.
        let until = Instant::now() + Duration::from_millis(8);
        while Instant::now() < until {
            match search.tick()? {
                Status::FeedRequired => search.feed(&self.terminal)?,
                Status::Running => {}
                _ => break,
            }
        }
        if search.status()? != Status::Complete {
            self.is_changed = true;
        }
        let selected = search.selected_index()?.map_or(0, |it| it + 1);
        self.marks.search = Some((selected, search.total_matches()?));
        let size = self.size.get();
        for found in search.viewport_matches(&self.terminal, &mut self.matches)? {
            let place =
                |cell| self.terminal.point_from_grid_ref(cell, Space::Viewport);
            // One that is over the edge of the screen has no place on it.
            let (Ok(Some(start)), Ok(Some(end))) =
                (place(found.start()), place(found.end()))
            else {
                continue;
            };
            for y in start.y..=end.y.min(u32::from(size.rows)) {
                let from = if y == start.y { start.x } else { 0 };
                let to = if y == end.y { end.x + 1 } else { size.columns };
                self.marks.found.push(Span {
                    row: u16::try_from(y).unwrap_or(u16::MAX),
                    columns: from..to,
                });
            }
        }
        Ok(())
    }

    // The frames

    /// What is to be done by itself, and a frame for the window when it waits for one.
    fn go_on(&mut self) -> Result<(), Error> {
        let now = Instant::now();
        let is_due = |at: Option<Instant>| at.is_some_and(|at| at <= now);
        let is_stuck = is_due(self.hold.borrow().since.map(|it| it + HOLD));
        if is_stuck {
            tracing::debug!("a program has stopped the drawing for too long");
            self.terminal.set_mode(Mode::SYNC_OUTPUT, false)?;
            *self.hold.borrow_mut() = Hold::default();
            self.is_changed = true;
        }
        if is_due(self.selecting.next_tick) {
            self.autoscroll()?;
        }
        if is_due(self.next_picture) {
            self.is_changed = true;
        }
        if self.is_wanted && self.is_changed {
            self.show()?;
        }
        Ok(())
    }

    fn show(&mut self) -> Result<(), Error> {
        let is_held = self.hold.borrow().since.is_some();
        let frame = if is_held {
            // Nothing new is to be seen when it is shown already.
            self.hold.borrow_mut().frame.take()
        } else {
            self.is_changed = false;
            let time = self.start.elapsed().as_millis();
            let time = u64::try_from(time).unwrap_or(u64::MAX);
            let next = self.terminal.kitty_graphics()?.tick_animation(time)?;
            self.next_picture =
                next.map(|next| self.start + Duration::from_millis(next));
            self.look_for_marks()?;
            self.hold.borrow_mut().marks.clone_from(&self.marks);
            let mut screen = self.screen.borrow_mut();
            Some(screen.capture(&self.terminal, &self.marks)?)
        };
        if let Some(frame) = frame {
            self.is_wanted = false;
            self.tell(Event::Frame(Box::new(frame)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::UnboundedReceiver;

    use super::*;

    /// A terminal without a shell, whose cell has ten by twenty pixels.
    fn core(text: &str) -> (Core, UnboundedReceiver<Event>) {
        let size = Size {
            columns: 20,
            rows: 4,
            cell_width: 10,
            cell_height: 20,
        };
        let (events, heard) = futures::channel::mpsc::unbounded();
        let config = Arc::new(Config::default());
        let mut core = Core::new(&config, size, None, events).unwrap();
        core.terminal.vt_write(text.as_bytes());
        (core, heard)
    }

    fn mouse(
        core: &mut Core,
        action: MouseAction,
        (column, row): (f32, f32),
        modifiers: key::Mods,
    ) {
        core.obey(Command::Mouse(MouseInput {
            action,
            x: column * 10.,
            y: row * 20.,
            modifiers,
            is_coming: false,
        }));
    }

    const LEFT: mouse::Button = mouse::Button::Left;

    fn events(heard: &mut UnboundedReceiver<Event>) -> Vec<Event> {
        std::iter::from_fn(|| heard.try_recv().ok()).collect()
    }

    #[test]
    fn the_mouse_selects_by_cells_and_two_clicks_by_words() {
        let (mut core, _heard) = core("one two three");
        let none = key::Mods::empty();
        mouse(&mut core, MouseAction::Press(LEFT), (1.1, 0.5), none);
        mouse(&mut core, MouseAction::Move, (5.9, 0.5), none);
        mouse(&mut core, MouseAction::Release(LEFT), (5.9, 0.5), none);
        assert_eq!(core.selected().unwrap().as_deref(), Some("ne tw"));
        for _ in 0..2 {
            mouse(&mut core, MouseAction::Press(LEFT), (9.5, 0.5), none);
            mouse(&mut core, MouseAction::Release(LEFT), (9.5, 0.5), none);
        }
        assert_eq!(core.selected().unwrap().as_deref(), Some("three"));
    }

    #[test]
    fn an_address_over_two_lines_is_one_link_and_a_click_opens_it() {
        let (mut core, mut heard) = core("see https://example.com/a/b, it is");
        let command = key::Mods::SUPER;
        mouse(&mut core, MouseAction::Move, (2.5, 1.5), key::Mods::empty());
        assert_eq!(core.marks.link, None);
        mouse(&mut core, MouseAction::Move, (2.5, 1.5), command);
        let link = core.marks.link.clone().unwrap();
        assert_eq!(link.address, "https://example.com/a/b");
        let spans =
            [(0, 4..20), (1, 0..7)].map(|(row, columns)| Span { row, columns });
        assert_eq!(link.spans, spans);

        mouse(&mut core, MouseAction::Press(LEFT), (2.5, 1.5), command);
        mouse(&mut core, MouseAction::Release(LEFT), (5.5, 0.5), command);
        let opened = events(&mut heard);
        assert!(
            matches!(&opened[..], [Event::Open(it)] if *it == link.address),
            "{opened:?}"
        );
    }

    #[test]
    fn a_link_that_a_program_has_made_shows_its_address() {
        let (mut core, _heard) =
            core("a \x1b]8;;https://x.cz\x1b\\here\x1b]8;;\x1b\\ b");
        mouse(&mut core, MouseAction::Move, (3.5, 0.5), key::Mods::SUPER);
        let link = core.marks.link.clone().unwrap();
        assert_eq!(link.address, "https://x.cz");
        assert_eq!(
            link.spans,
            [Span {
                row: 0,
                columns: 2..6
            }]
        );
    }

    /// What a program would get for the key.
    fn keys(core: &mut Core, key: key::Key) -> String {
        let input = KeyInput {
            action: key::Action::Press,
            key,
            modifiers: key::Mods::empty(),
            consumed: key::Mods::empty(),
            text: None,
            unshifted: '\0',
        };
        String::from_utf8(core.encoded(&input).unwrap()).unwrap()
    }

    #[test]
    fn keys_follow_what_the_program_has_asked_for() {
        let (mut core, _heard) = core("");
        assert_eq!(keys(&mut core, key::Key::ArrowUp), "\x1b[A");
        core.terminal.vt_write(b"\x1b[?1h");
        assert_eq!(keys(&mut core, key::Key::ArrowUp), "\x1bOA");
        // The keyboard protocol of Kitty.
        assert_eq!(keys(&mut core, key::Key::Escape), "\x1b");
        core.terminal.vt_write(b"\x1b[>1u");
        assert_eq!(keys(&mut core, key::Key::Escape), "\x1b[27u");
    }

    #[test]
    fn a_half_drawn_screen_is_not_shown() {
        let (mut core, mut heard) = core("before");
        let first_line = |heard: &mut UnboundedReceiver<Event>| {
            events(heard).into_iter().find_map(|event| match event {
                Event::Frame(frame) => Some(frame.lines[0].runs[0].text.clone()),
                _ => None,
            })
        };
        let mut show = |core: &mut Core, output: &str| {
            core.terminal.vt_write(output.as_bytes());
            (core.is_wanted, core.is_changed) = (true, true);
            core.go_on().unwrap();
            first_line(&mut heard)
        };
        assert_eq!(show(&mut core, "").as_deref(), Some("before"));
        // What was there when the program began is shown, and then nothing until it is done.
        let hold = "\x1b[H\x1b[2Jready\x1b[?2026h\x1b[H\x1b[2Jhalf";
        assert_eq!(show(&mut core, hold).as_deref(), Some("ready"));
        assert_eq!(show(&mut core, " more"), None);
        assert_eq!(show(&mut core, "\x1b[?2026l").as_deref(), Some("half more"));
    }

    #[test]
    fn a_program_that_never_ends_its_drawing_is_shown_after_a_while() {
        let (mut core, _heard) = core("\x1b[?2026hhalf");
        core.hold.borrow_mut().since = Instant::now().checked_sub(HOLD);
        core.go_on().unwrap();
        assert!(core.hold.borrow().since.is_none());
        assert!(!core.terminal.mode(Mode::SYNC_OUTPUT).unwrap());
    }

    #[test]
    fn a_program_can_copy_and_learns_who_the_terminal_is() {
        let (core, mut heard) = core("\x1b]52;c;YWhvag==\x07\x1b[>q");
        let copied = events(&mut heard);
        assert!(
            matches!(&copied[..], [Event::Copy(text)] if text == "ahoj"),
            "{copied:?}"
        );
        let replies = core.replies.borrow();
        assert!(text(&replies).contains("ghostty "));
    }

    /// As the integration of a shell marks the prompt and what is written after it.
    const PROMPT: &str = "\x1b]133;A;cl=line\x07$ \x1b]133;B\x07";

    /// How many arrows go from the cursor to the cell, those to the left are negative.
    fn moves(core: &mut Core, x: u16, y: u32) -> isize {
        let arrows = core.arrows_to(Coordinate { x, y }).unwrap();
        let arrows = String::from_utf8(arrows).unwrap();
        let count = |arrow| arrows.matches(arrow).count().cast_signed();
        count("\x1b[C") - count("\x1b[D")
    }

    #[test]
    fn a_click_into_the_command_moves_the_cursor_there() {
        let (mut core, _heard) = core(&format!("out\r\n{PROMPT}echo 漢 abc"));
        assert_eq!(moves(&mut core, 2, 1), -10);
        // The wide letter is one, whichever half of it is clicked.
        assert_eq!(moves(&mut core, 10, 1), -3);
        assert_eq!(moves(&mut core, 7, 1), -5);
        // The prompt and the empty place after it are its ends, the other lines are not of it.
        assert_eq!(moves(&mut core, 0, 1), -10);
        assert_eq!(moves(&mut core, 18, 1), 0);
        assert_eq!(moves(&mut core, 1, 0), 0);
        assert_eq!(moves(&mut core, 3, 3), 0);
        core.terminal.vt_write(b"\x1b[2;3H");
        assert_eq!(moves(&mut core, 11, 1), 8);
        assert_eq!(moves(&mut core, 19, 1), 10);
    }

    #[test]
    fn a_click_does_not_take_what_the_shell_only_offers() {
        let offered = format!("{PROMPT}git\x1b[90m status\x1b[0m\x1b[7D");
        let (mut core, _heard) = core(&offered);
        assert_eq!(moves(&mut core, 8, 0), 0);
        assert_eq!(moves(&mut core, 3, 0), -2);
    }

    #[test]
    fn a_click_crosses_the_lines_of_a_command() {
        // The first line is wrapped by the terminal, the second one is ended by the user.
        let written = format!("{PROMPT}{}\r\nend", "a".repeat(22));
        let (mut core, _heard) = core(&written);
        assert_eq!(moves(&mut core, 0, 2), -3);
        assert_eq!(moves(&mut core, 1, 1), -(3 + 1 + 3));
        assert_eq!(moves(&mut core, 2, 0), -(3 + 1 + 22));
    }

    #[test]
    fn a_click_moves_nothing_while_a_program_runs() {
        let running = format!("{PROMPT}cat\r\n\x1b]133;C\x07text");
        let (mut core, _heard) = core(&running);
        assert_eq!(moves(&mut core, 1, 1), 0);
        let (mut plain, _heard) = super::tests::core("$ echo");
        assert_eq!(moves(&mut plain, 3, 0), 0);
    }
}

//! The terminal itself, by the library of Ghostty. It lives on a thread of its own: it reads what the
//! program prints, turns keys and the mouse to what the program understands, and gives the window a
//! [`Frame`] each time the window has drawn the last one.

use std::cell::{Cell, RefCell};
use std::ops::{Range, RangeInclusive};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Once, Weak};
use std::time::{Duration, Instant};
use std::{io, thread};

#[cfg(feature = "test-support")]
use crossbeam_channel::Sender;
use crossbeam_channel::{Receiver, never, select};
use futures::channel::mpsc::UnboundedSender;
use futures::channel::oneshot;
use libghostty_vt::color::PaletteIndex;
use libghostty_vt::effect::{
    ClipboardMime, ClipboardWrite, ConformanceLevel, DesktopNotification,
    DeviceAttributeFeature, DeviceAttributes, DeviceType, OnBell, OnClipboardWrite,
    OnColorScheme, OnDesktopNotification, OnDeviceAttributes, OnPtyWrite,
    OnRenderHold, OnSemanticPrompt, OnSize, OnTitleChanged, OnXtversion,
    PrimaryDeviceAttributes, PromptKind, Replied, SecondaryDeviceAttributes,
    SemanticPrompt, SemanticPromptKind, TertiaryDeviceAttributes,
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
use libghostty_vt::terminal::{CursorStyle, ScrollViewport};
use libghostty_vt::{Error, Terminal, fmt, focus, key, mouse, sys};

use crate::frame::{Frame, Link, Marks, Screen, Span};
use crate::links::{self, WrittenPath};
use crate::options::Options;
use crate::shells::{Output, Process, Size};

/// A program that has stopped the drawing and does not go on is not waited for any longer.
const HOLD: Duration = Duration::from_secs(1);

/// How often the history moves under a selection that is pulled over the edge.
const AUTOSCROLL: Duration = Duration::from_millis(15);

/// How much output is read before the window has its turn.
const BATCH: usize = 1 << 20;

/// The library knows a double click by the time between two presses. How long it can be is up to the
/// system, which counts the clicks: those that follow each other have the same time, others this one.
const APART: Duration = Duration::from_secs(1);

/// How many bytes the history of a terminal can have, however long its lines are.
const HISTORY: usize = 50_000_000;

/// How many bytes the pictures of a terminal can have.
const PICTURES: u64 = 320_000_000;

/// How many lines a wrapped address can have.
const LINK_LINES: u16 = 20;

/// What a key press is for the terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyInput {
    /// Whether it was pressed, held or let go.
    pub action: key::Action,
    /// Which key it is, by its place on an American keyboard.
    pub key: key::Key,
    /// Those that were held with it.
    pub modifiers: key::Mods,
    /// Those that the keyboard has used to make the text.
    pub consumed: key::Mods,
    /// What it writes.
    pub text: Option<String>,
    /// What the key writes alone.
    pub unshifted: char,
}

/// What the mouse has done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouseAction {
    /// A button was pressed.
    Press(mouse::Button),
    /// A button was let go.
    Release(mouse::Button),
    /// It is elsewhere.
    Move,
    /// The wheel was turned by that many lines, up is positive.
    Wheel(i32),
}

/// What the mouse has done and where. The place is from the first cell, in the pixels of the display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseInput {
    /// What it was.
    pub action: MouseAction,
    /// From the left.
    pub x: f32,
    /// From the top.
    pub y: f32,
    /// The keys that were held.
    pub modifiers: key::Mods,
    /// Which of the presses that follow each other at one place it is, from one.
    pub clicks: usize,
    /// The press has only brought the user to this terminal.
    pub is_coming: bool,
}

/// Where the history is to be moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    /// To its beginning.
    Top,
    /// To its end, where the program writes.
    Bottom,
    /// By pages, up is negative.
    Pages(isize),
    /// By commands, up is negative. The shell has to mark where they begin.
    Prompts(isize),
}

/// What a terminal is told.
#[derive(Debug)]
pub enum Command {
    /// The last frame is drawn, so there can be another one.
    Drawn,
    /// Its place on the screen is another.
    Resize(Size),
    /// The user has other settings.
    Configure(Arc<Options>),
    /// A key.
    Key(KeyInput),
    /// A text for the program as it is.
    Write(Vec<u8>),
    /// A text from the clipboard.
    Paste {
        /// What is to be written.
        text: String,
        /// The user knows that a line of it is run at once.
        is_allowed: bool,
    },
    /// The mouse.
    Mouse(MouseInput),
    /// The user has come to it, or has left it.
    Focus(bool),
    /// Shows another part of the history.
    Scroll(Scroll),
    /// Selects all with the history.
    SelectAll,
    /// Moves the end of the selection.
    AdjustSelection(Adjustment),
    /// Asks for the selected text.
    Copy,
    /// The text to look for, an empty one ends the search.
    Search(String),
    /// Takes the selected text for the one to look for.
    SearchSelection,
    /// Whether to the next one, which is the older one.
    NavigateSearch(bool),
    /// Forgets what is on the screen and in the history.
    ClearScreen,
    /// Drops the sender once all before it is done and the output is read, so that a test can wait.
    #[cfg(feature = "test-support")]
    Settle(Sender<()>),
}

/// What has happened in the terminal. What is done about it is up to who listens.
#[derive(Debug)]
pub(crate) enum Event {
    ScreenChanged(Box<Frame>),
    TitleChanged(String),
    BellRang,
    /// The shell has started a command. Only one that marks its commands says so.
    CommandStarted,
    /// It has ended, with the exit code when the shell has told it. Each has started before.
    CommandEnded(Option<i32>),
    /// The program wants the user to be told this, wherever they are.
    NotificationAsked {
        title: String,
        body: String,
    },
    /// By the user, or by the program for the clipboard.
    TextCopied(String),
    /// A pasted text was not given to the program, as it can run a command by itself.
    PasteHeld(String),
    /// With the address of the link.
    LinkClicked(String),
    PathClicked(FilePlace),
    /// The selected text was made the one that is looked for.
    SelectionSearched(String),
    /// With the exit code, `None` after a signal.
    Ended(Option<i32>),
    Failed(String),
}

/// A file that is on the disk, and the place in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FilePlace {
    /// The whole one.
    pub path: PathBuf,
    /// From one.
    pub line: Option<usize>,
    /// From one.
    pub column: Option<usize>,
}

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Address(String),
    File(FilePlace),
}

/// What the disk has said of the paths under the mouse. It is asked again only over another text, or when
/// something can have changed.
struct Checked {
    written: Vec<WrittenPath>,
    found: Option<(Range<usize>, FilePlace)>,
}

/// What a terminal stands on.
pub(crate) struct Setup {
    pub options: Arc<Options>,
    pub size: Size,
    /// Not the one that holds it: the end of the program is up to who has the terminal.
    pub process: Weak<dyn Process>,
    /// Where the program was started, for the time when nobody knows where it is.
    pub folder: PathBuf,
    pub output: Receiver<Output>,
    /// It ends when nobody can send them any more.
    pub commands: Receiver<Command>,
    pub events: UnboundedSender<Event>,
    /// Is dropped once the program has ended.
    pub ended: oneshot::Sender<()>,
}

/// Starts the thread of a terminal.
pub(crate) fn start(setup: Setup) -> io::Result<()> {
    install_decoder();
    let run = move || {
        let heard = setup.events.clone();
        if let Err(error) = Core::new(setup).map(Core::run) {
            tracing::error!("a terminal does not run: {error}");
            let failed = Event::Failed(error.to_string());
            if heard.unbounded_send(failed).is_err() {
                tracing::debug!("nobody is there to be told of it");
            }
        }
    };
    thread::Builder::new().name("terminal".into()).spawn(run)?;
    Ok(())
}

/// The library takes it only before it is used for the first time.
fn install_decoder() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let decoder = sys::PNG_DECODER
            .install_with(|| Box::leak(Box::new(sys::RustPngDecoder::new())));
        if let Err(error) = decoder {
            tracing::error!("pictures in PNG cannot be shown: {error}");
        }
    });
}

/// What the library calls while it reads the output has only this, not the whole [`Core`].
struct Answers {
    /// For the program.
    replies: Rc<RefCell<Vec<u8>>>,
    events: UnboundedSender<Event>,
    size: Rc<Cell<Size>>,
    screen: Rc<RefCell<Screen>>,
    hold: Rc<RefCell<Hold>>,
    /// The shell has started a command and has not told of its end.
    is_command_running: bool,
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
        self.tell(Event::BellRang);
    }
}

impl OnSemanticPrompt for Answers {
    /// Shells skip some of the marks and repeat others: zsh tells of an end also when nothing was run.
    fn on_semantic_prompt<'t>(
        &mut self,
        _: &'t Terminal<'_>,
        prompt: SemanticPrompt<'t>,
    ) {
        match prompt.kind() {
            Ok(SemanticPromptKind::OutputStart) => {
                self.is_command_running = true;
                self.tell(Event::CommandStarted);
            }
            Ok(SemanticPromptKind::CommandEnd) => {
                if std::mem::take(&mut self.is_command_running) {
                    self.tell(Event::CommandEnded(prompt.exit_code()));
                }
            }
            // Nobody has told of the end, and when it was is not known.
            Ok(SemanticPromptKind::PromptStart)
                if matches!(prompt.prompt_kind(), Ok(PromptKind::Primary)) =>
            {
                self.is_command_running = false;
            }
            Ok(_) => {}
            Err(error) => tracing::debug!("a mark of the shell is new: {error}"),
        }
    }
}

impl OnDesktopNotification for Answers {
    fn on_desktop_notification<'t>(
        &mut self,
        _: &'t Terminal<'_>,
        asked: DesktopNotification<'t>,
    ) {
        self.tell(Event::NotificationAsked {
            title: text(asked.title()),
            body: text(asked.body()),
        });
    }
}

impl OnTitleChanged for Answers {
    fn on_title_changed(&mut self, terminal: &Terminal<'_>) {
        match terminal.title() {
            Ok(title) => self.tell(Event::TitleChanged(text(title))),
            Err(error) => tracing::error!("the title cannot be read: {error}"),
        }
    }
}

impl OnSize for Answers {
    fn on_size(&mut self, _: &Terminal<'_>) -> Option<SizeReportSize> {
        let size = self.size.get();
        Some(SizeReportSize {
            rows: size.lines,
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
            self.tell(Event::TextCopied(text(copied.data)));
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
    /// The time of the last press, see [`APART`].
    pressed: Duration,
    /// When the history moves by itself, as the mouse is over the edge.
    next_tick: Option<Instant>,
}

struct Core {
    terminal: Terminal<'static>,
    process: Weak<dyn Process>,
    folder: PathBuf,
    /// Nothing comes from it after the end of the program.
    output: Receiver<Output>,
    commands: Receiver<Command>,
    events: UnboundedSender<Event>,
    ended: Option<oneshot::Sender<()>>,
    options: Arc<Options>,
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
    /// The link that was pressed, it is opened when it is let go over it.
    pressed_link: Option<Target>,
    checked: Option<Checked>,
    selecting: Selecting,

    search: Option<Search<'static>>,
    matches: MatchBuffer,
    marks: Marks,

    /// The clock for moving pictures.
    start: Instant,
    next_picture: Option<Instant>,
    /// The window waits for a frame.
    is_wanted: bool,
    /// Something has happened since the last frame.
    is_changed: bool,
    /// The tests that wait until there is nothing to do.
    #[cfg(feature = "test-support")]
    settling: Vec<Sender<()>>,
}

impl Core {
    fn new(setup: Setup) -> Result<Self, Error> {
        let Setup {
            options,
            size,
            process,
            folder,
            output,
            commands,
            events,
            ended,
        } = setup;
        let mut terminal = Terminal::new(size.columns, size.lines)?;
        let replies = Rc::default();
        let hold = Rc::default();
        let screen = Rc::new(RefCell::new(Screen::new(&options)?));
        let size = Rc::new(Cell::new(size));
        terminal
            .register_effects(Answers {
                replies: Rc::clone(&replies),
                events: events.clone(),
                size: size.clone(),
                screen: screen.clone(),
                hold: Rc::clone(&hold),
                is_command_running: false,
            })?
            .with_on_pty_write()?
            .with_on_bell()?
            .with_on_title_changed()?
            .with_on_semantic_prompt()?
            .with_on_desktop_notification()?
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
        press.set_repeat_interval(APART / 2)?;
        let mut core = Self {
            terminal,
            process,
            folder,
            output,
            commands,
            events,
            ended: Some(ended),
            options,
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
            checked: None,
            selecting: Selecting {
                gesture: Gesture::new()?,
                press,
                drag: DragEvent::new()?,
                release: ReleaseEvent::new()?,
                tick: AutoscrollTickEvent::new()?,
                is_on: false,
                pressed: Duration::ZERO,
                next_tick: None,
            },
            search: None,
            matches: MatchBuffer::new(),
            marks: Marks::default(),
            start: Instant::now(),
            next_picture: None,
            is_wanted: true,
            is_changed: true,
            #[cfg(feature = "test-support")]
            settling: Vec::new(),
        };
        core.configure()?;
        core.fit()?;
        Ok(core)
    }

    fn configure(&mut self) -> Result<(), Error> {
        let options = &self.options;
        self.terminal
            .set_default_fg_color(options.foreground)?
            .set_default_bg_color(options.background)?
            .set_default_cursor_color(options.cursor)?
            .set_default_color_palette(options.whole_palette())?
            .set_default_cursor_style(CursorStyle::Block)?
            .enable_default_cursor_blink(options.does_cursor_blink)?
            .set_scrollback_max_bytes(Some(HISTORY))?
            .set_scrollback_max_lines(Some(options.scrollback_lines))?;
        self.screen.borrow_mut().configure(options);
        Ok(())
    }

    /// Tells the terminal of its size.
    fn fit(&mut self) -> Result<(), Error> {
        let size = self.size.get();
        self.terminal.resize(
            size.columns,
            size.lines,
            size.cell_width.into(),
            size.cell_height.into(),
        )?;
        self.mice.set_size(mouse::EncoderSize {
            screen_width: u32::from(size.columns) * u32::from(size.cell_width),
            screen_height: u32::from(size.lines) * u32::from(size.cell_height),
            // They cannot be zeros.
            cell_width: size.cell_width.max(1).into(),
            cell_height: size.cell_height.max(1).into(),
            ..mouse::EncoderSize::default()
        })?;
        Ok(())
    }

    /// Until the window lets it go.
    fn run(mut self) {
        let commands = self.commands.clone();
        loop {
            let output = self.output.clone();
            select! {
                recv(commands) -> command => match command {
                    Ok(command) => self.obey(command),
                    Err(_) => return,
                },
                recv(output) -> heard => match heard {
                    Ok(heard) => { self.hear(heard); }
                    Err(_) => self.lost(),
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
                    Ok(heard) if read < BATCH => read += self.hear(heard),
                    Ok(heard) => {
                        self.hear(heard);
                        break;
                    }
                    Err(_) => break,
                }
            }
            if let Err(error) = self.go_on() {
                tracing::error!("a terminal cannot go on as it should: {error}");
            }
            #[cfg(feature = "test-support")]
            if self.output.is_empty() && commands.is_empty() {
                self.settling.clear();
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
    fn hear(&mut self, output: Output) -> usize {
        self.is_changed = true;
        // A command can have made the file or gone to another folder.
        self.checked = None;
        match output {
            Output::Bytes(bytes) => {
                self.terminal.vt_write(&bytes);
                self.reply();
                if let Some(process) = self.process.upgrade() {
                    process.took(bytes.len());
                }
                return bytes.len();
            }
            Output::Ended(code) => self.end(Event::Ended(code)),
            Output::Failed(reason) => self.end(Event::Failed(reason)),
        }
        0
    }

    /// The output has stopped without an end.
    fn lost(&mut self) {
        self.end(Event::Failed("Its program was lost".into()));
    }

    fn end(&mut self, event: Event) {
        self.output = never();
        self.ended = None;
        self.tell(event);
    }

    /// What the library has answered to the program.
    fn reply(&mut self) {
        let replies = std::mem::take(&mut *self.replies.borrow_mut());
        self.write(replies);
    }

    fn write(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        // It is gone after the terminal was closed.
        if let Some(process) = self.process.upgrade() {
            process.write(bytes);
        }
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Drawn => {
                self.is_wanted = true;
                return;
            }
            #[cfg(feature = "test-support")]
            Command::Settle(waiting) => return self.settling.push(waiting),
            _ => {}
        }
        // What only goes to the program is seen by its answer. A frame without it would make the answer
        // wait until the window has drawn that frame.
        self.is_changed |= !matches!(
            command,
            Command::Key(_)
                | Command::Write(_)
                | Command::Paste { .. }
                | Command::Focus(_)
                | Command::Copy
        );
        if let Err(error) = self.try_to_obey(command) {
            tracing::error!("a terminal cannot do what it is told: {error}");
        }
        self.reply();
    }

    fn try_to_obey(&mut self, command: Command) -> Result<(), Error> {
        match command {
            Command::Drawn => {}
            #[cfg(feature = "test-support")]
            Command::Settle(_) => {}
            Command::Resize(size) => {
                self.size.set(size);
                self.fit()?;
                if let Some(process) = self.process.upgrade() {
                    process.resize(size);
                }
            }
            Command::Configure(options) => {
                self.options = options;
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
                    self.tell(Event::TextCopied(text));
                }
            }
            Command::Search(needle) => self.search(&needle)?,
            Command::SearchSelection => {
                if let Some(text) = self.selected()? {
                    self.search(&text)?;
                    self.tell(Event::SelectionSearched(text));
                }
            }
            Command::NavigateSearch(is_next) => self.go_to_found(is_next)?,
            Command::ClearScreen => self.clear()?,
        }
        Ok(())
    }

    /// The history comes back to its end and the selection goes away when the user types.
    fn typed(&mut self) -> Result<(), Error> {
        self.is_changed |= self.terminal.selection()?.is_some()
            || !self.terminal.viewport_active()?;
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
            // It writes the other characters of the keyboard.
            .set_macos_option_as_alt(key::OptionAsAlt::False)
            .encode_to_vec(&self.key, &mut bytes)?;
        // The library knows only control and `_`, which is the same key with shift.
        let is_minus =
            (input.key, input.modifiers) == (key::Key::Minus, key::Mods::CTRL);
        if is_minus && bytes.is_empty() && input.action != key::Action::Release {
            bytes.push(0x1f);
        }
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
            Err(Error::Rejected) => {
                self.tell(Event::PasteHeld(text));
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn scroll(&mut self, scroll: Scroll) -> Result<(), Error> {
        let rows = isize::try_from(self.size.get().lines).unwrap_or(isize::MAX);
        self.terminal.scroll_viewport(match scroll {
            Scroll::Top => ScrollViewport::Top,
            Scroll::Bottom => ScrollViewport::Bottom,
            Scroll::Pages(pages) => ScrollViewport::Delta(pages * rows),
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
            y: nth(y, size.cell_height, size.lines).into(),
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
                self.pressed_link = link.as_ref().map(|(_, to)| to.clone());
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
                if let (Some(pressed), Some((_, to))) = (pressed, &link)
                    && pressed == *to
                {
                    self.tell(match pressed {
                        Target::Address(address) => Event::LinkClicked(address),
                        Target::File(place) => Event::PathClicked(place),
                    });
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
        self.marks.link = link.map(|(link, _)| link);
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
        if input.clicks <= 1 {
            self.selecting.pressed += APART;
        }
        let at = Point::Viewport(self.cell_at(input.x, input.y));
        let cell = self.terminal.grid_ref(at)?;
        let selection = self
            .selecting
            .press
            .set_repeat_distance(f64::from(self.size.get().cell_width))?
            .set_time(self.selecting.pressed)?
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
            screen_height: u32::from(size.lines) * u32::from(size.cell_height),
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
        let is_plain = input.modifiers.is_empty() && !input.is_coming;
        if is_click && is_plain && self.options.does_click_move {
            let arrows = self.arrows_to(self.cell_at(input.x, input.y))?;
            self.write(arrows);
        }
        Ok(())
    }

    // The cursor in a command

    /// The arrows that move the cursor in the command that the user writes to a cell. The shell has to
    /// mark its prompt, as the integration does. A place in its lines but out of it is taken for its
    /// nearer end.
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
        self.terminal.grid_ref(at)?.cell()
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
        while last + 1 < self.size.get().lines.into()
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
    fn link_at(
        &mut self,
        input: MouseInput,
    ) -> Result<Option<(Link, Target)>, Error> {
        let size = self.size.get();
        let is_in = input.x >= 0.
            && input.y >= 0.
            && input.x < f32::from(size.columns) * f32::from(size.cell_width)
            && input.y < f32::from(size.lines) * f32::from(size.cell_height);
        if !is_in || !input.modifiers.contains(key::Mods::SUPER) {
            self.checked = None;
            return Ok(None);
        }
        let at = self.cell_at(input.x, input.y);
        let row = u16::try_from(at.y).unwrap_or(u16::MAX);
        match self.address_in(at.x, row)? {
            Some(address) => {
                let link = self.marked_link(at.x, row, address.clone())?;
                Ok(Some((link, Target::Address(address))))
            }
            None => self.written_link(at.x, row),
        }
    }

    /// The address that the program has given to a cell.
    fn address_in(&self, x: u16, row: u16) -> Result<Option<String>, Error> {
        let at = Point::Viewport(Coordinate { x, y: row.into() });
        let cell = self.terminal.grid_ref(at)?;
        let mut address = vec![0; 256];
        let length = match cell.hyperlink_uri(&mut address) {
            Err(Error::OutOfSpace { required }) => {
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

    /// An address or a path that is only a text. It can go on in the next lines.
    fn written_link(
        &mut self,
        x: u16,
        row: u16,
    ) -> Result<Option<(Link, Target)>, Error> {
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
        while last + 1 < size.lines.min(row + LINK_LINES)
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
        let address = links::address_at(&written, under).map(|range| {
            let address = written[range.clone()].to_string();
            (range, Target::Address(address))
        });
        let found = address.or_else(|| {
            let (range, place) = self.file_at(&written, under)?;
            Some((range, Target::File(place)))
        });
        let Some((range, target)) = found else {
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
        let address = match &target {
            Target::Address(address) => address.clone(),
            Target::File(place) => {
                let numbers = [place.line, place.column].into_iter().flatten();
                numbers.fold(place.path.display().to_string(), |all, number| {
                    format!("{all}:{number}")
                })
            }
        };
        Ok(Some((Link { address, spans }, target)))
    }

    /// The file whose path is under the mouse. The disk is not asked while the mouse stays over one text.
    fn file_at(
        &mut self,
        text: &str,
        at: usize,
    ) -> Option<(Range<usize>, FilePlace)> {
        let written = links::paths_at(text, at);
        let known = self.checked.take().filter(|it| it.written == written);
        let checked = known.unwrap_or_else(|| {
            let process = self.process.upgrade();
            let folder = process
                .and_then(|it| it.folder())
                .unwrap_or_else(|| self.folder.clone());
            let home = std::env::home_dir();
            let found = written.iter().find_map(|it| {
                let path = links::whole_path(&it.path, &folder, home.as_deref())?;
                let place = FilePlace {
                    path,
                    line: it.line,
                    column: it.column,
                };
                place.path.is_file().then_some((it.range.clone(), place))
            });
            Checked { written, found }
        });
        self.checked.insert(checked).found.clone()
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
            for y in start.y..=end.y.min(u32::from(size.lines)) {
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
            self.tell(Event::ScreenChanged(Box::new(frame)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use crossbeam_channel::Sender;
    use futures::channel::mpsc::UnboundedReceiver;

    use super::*;

    /// The process of a terminal without one.
    struct Nobody;

    impl Process for Nobody {
        fn write(&self, _: Vec<u8>) {}

        fn resize(&self, _: Size) {}

        fn took(&self, _: usize) {}

        fn running(&self) -> Option<String> {
            None
        }

        fn folder(&self) -> Option<PathBuf> {
            None
        }
    }

    /// A program that only keeps what it is given.
    #[derive(Default)]
    struct Program {
        given: Mutex<Vec<u8>>,
    }

    impl Program {
        /// What it was given since the last time.
        fn take(&self) -> String {
            let given = std::mem::take(&mut *self.given.lock().unwrap());
            String::from_utf8(given).unwrap()
        }
    }

    impl Process for Program {
        fn write(&self, bytes: Vec<u8>) {
            self.given.lock().unwrap().extend(bytes);
        }

        fn resize(&self, _: Size) {}

        fn took(&self, _: usize) {}

        fn running(&self) -> Option<String> {
            None
        }

        fn folder(&self) -> Option<PathBuf> {
            None
        }
    }

    /// The same as [`core`] with a program, which lives as long as who holds it.
    fn core_of(text: &str) -> (Core, UnboundedReceiver<Event>, Arc<Program>) {
        let (mut core, heard) = core(text);
        let program = Arc::new(Program::default());
        let process: Arc<dyn Process> = program.clone();
        core.process = Arc::downgrade(&process);
        (core, heard, program)
    }

    /// The lines on the screen, after all that was told and written before.
    fn screen(core: &mut Core, heard: &mut UnboundedReceiver<Event>) -> String {
        core.obey(Command::Drawn);
        core.is_changed = true;
        core.go_on().unwrap();
        let mut frames = events(heard).into_iter().filter_map(|event| match event {
            Event::ScreenChanged(frame) => Some(frame.text()),
            _ => None,
        });
        frames.next_back().unwrap()
    }

    /// A terminal without a shell, whose cell has ten by twenty pixels.
    fn core(text: &str) -> (Core, UnboundedReceiver<Event>) {
        core_in(PathBuf::from("/"), text)
    }

    /// The same, which was started in the folder.
    fn core_in(folder: PathBuf, text: &str) -> (Core, UnboundedReceiver<Event>) {
        let size = Size {
            columns: 20,
            lines: 4,
            cell_width: 10,
            cell_height: 20,
        };
        let (events, heard) = futures::channel::mpsc::unbounded();
        let gone: Weak<dyn Process> = Weak::<Nobody>::new();
        let mut core = Core::new(Setup {
            options: Arc::default(),
            size,
            process: gone,
            folder,
            output: never(),
            commands: never(),
            events,
            ended: oneshot::channel().0,
        })
        .unwrap();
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
            clicks: 1,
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
        for clicks in 1..=2 {
            core.obey(Command::Mouse(MouseInput {
                action: MouseAction::Press(LEFT),
                x: 95.,
                y: 10.,
                modifiers: none,
                clicks,
                is_coming: false,
            }));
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
            matches!(&opened[..], [Event::LinkClicked(it)] if *it == link.address),
            "{opened:?}"
        );
    }

    #[test]
    fn a_path_over_two_lines_is_one_link_and_a_click_tells_the_place() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("long-name-of.rs");
        fs::write(&path, "").unwrap();
        let text = "error in ./long-name-of.rs:42:7, sorry";
        let (mut core, mut heard) = core_in(folder.path().into(), text);
        let command = key::Mods::SUPER;
        mouse(&mut core, MouseAction::Move, (2.5, 1.5), key::Mods::empty());
        assert_eq!(core.marks.link, None);
        mouse(&mut core, MouseAction::Move, (2.5, 1.5), command);
        let link = core.marks.link.clone().unwrap();
        assert_eq!(link.address, format!("{}:42:7", path.display()));
        let spans =
            [(0, 9..20), (1, 0..11)].map(|(row, columns)| Span { row, columns });
        assert_eq!(link.spans, spans);

        mouse(&mut core, MouseAction::Press(LEFT), (2.5, 1.5), command);
        mouse(&mut core, MouseAction::Release(LEFT), (9.5, 0.5), command);
        let place = FilePlace {
            path,
            line: Some(42),
            column: Some(7),
        };
        let opened = events(&mut heard);
        assert!(
            matches!(&opened[..], [Event::PathClicked(it)] if *it == place),
            "{opened:?}"
        );
    }

    #[test]
    fn a_path_is_a_link_only_when_the_disk_has_it_and_it_is_asked_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        let (mut core, _heard) = core_in(folder.path().into(), "a.rs:1");
        let mut is_link = |x: f32, modifiers: key::Mods| {
            mouse(&mut core, MouseAction::Move, (x, 0.5), modifiers);
            core.marks.link.is_some()
        };
        let command = key::Mods::SUPER;
        assert!(!is_link(0.5, command));
        fs::write(&path, "").unwrap();
        // The mouse is still over the same text.
        assert!(!is_link(1.5, command));
        assert!(!is_link(1.5, key::Mods::empty()));
        assert!(is_link(1.5, command));
        fs::remove_file(&path).unwrap();
        assert!(is_link(2.5, command));

        // What has run since then can have removed it.
        core.hear(Output::Bytes(b"\r\n".to_vec()));
        mouse(&mut core, MouseAction::Move, (2.5, 0.5), command);
        assert_eq!(core.marks.link, None);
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

    #[test]
    fn a_link_is_under_the_mouse_up_to_the_edges_of_the_screen() {
        let text = format!("\x1b]8;;https://x.cz\x1b\\{}", "x".repeat(80));
        let (mut core, _heard) = core(&text);
        let mut is_link = |place| {
            mouse(&mut core, MouseAction::Move, place, key::Mods::SUPER);
            core.marks.link.is_some()
        };
        for inside in [(0., 0.), (19.9, 0.), (0., 3.9), (19.9, 3.9)] {
            assert!(is_link(inside), "{inside:?}");
        }
        for outside in [(20., 1.), (1., 4.), (-0.1, 1.), (1., -0.1), (25., 9.)] {
            assert!(!is_link(outside), "{outside:?}");
        }
    }

    /// The rest of the address is below the screen, after the user has scrolled up.
    #[test]
    fn a_link_ends_with_the_screen() {
        let (mut core, _heard) =
            core("1\r\n2\r\n3\r\nhttps://example.com/a/long/path\r\n6\r\n7");
        core.obey(Command::Scroll(Scroll::Top));
        mouse(&mut core, MouseAction::Move, (19.5, 3.5), key::Mods::SUPER);
        let link = core.marks.link.clone().unwrap();
        assert_eq!(
            link.spans,
            [Span {
                row: 3,
                columns: 0..20
            }]
        );
    }

    #[test]
    fn the_colours_of_the_settings_are_on_the_screen_at_once() {
        let (mut core, mut heard) = core("\x1b[31mr\x1b[0m \x1b[1mb\x1b[0m");
        let mut colours = |options: Options| {
            core.obey(Command::Configure(Arc::new(options)));
            core.obey(Command::Drawn);
            core.go_on().unwrap();
            let frame =
                events(&mut heard)
                    .into_iter()
                    .find_map(|event| match event {
                        Event::ScreenChanged(frame) => Some(frame),
                        _ => None,
                    });
            let frame = frame.unwrap();
            let runs = frame.lines[0].runs.iter();
            runs.map(|it| it.look.color).collect::<Vec<_>>()
        };
        let [red, bold] = [(200, 1, 2), (3, 4, 5)]
            .map(|(r, g, b)| libghostty_vt::color::Rgb { r, g, b });
        let mut options = Options::default();
        let white = options.bold;
        assert_eq!(colours(options.clone()), [white, white]);
        options.palette[1] = red;
        options.bold = bold;
        assert_eq!(colours(options), [red, bold]);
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
    fn a_key_is_shown_by_its_echo_and_not_before() {
        let (mut core, mut heard) = core("text");
        let mut shown = |core: &mut Core| {
            core.go_on().unwrap();
            let is_frame = |it: &Event| matches!(it, Event::ScreenChanged(_));
            events(&mut heard).iter().filter(|it| is_frame(it)).count()
        };
        let letter = || {
            Command::Key(KeyInput {
                action: key::Action::Press,
                key: key::Key::A,
                modifiers: key::Mods::empty(),
                consumed: key::Mods::empty(),
                text: Some("a".into()),
                unshifted: 'a',
            })
        };
        assert_eq!(shown(&mut core), 1);
        core.obey(Command::Drawn);
        // A frame without the echo would make the echo wait until the window has drawn it.
        core.obey(letter());
        assert_eq!(shown(&mut core), 0);
        core.hear(Output::Bytes(b"a".to_vec()));
        assert_eq!(shown(&mut core), 1);

        // The selection goes away by the key itself.
        core.obey(Command::SelectAll);
        core.obey(Command::Drawn);
        assert_eq!(shown(&mut core), 1);
        core.obey(Command::Drawn);
        core.obey(letter());
        assert_eq!(shown(&mut core), 1);
    }

    #[test]
    fn a_half_drawn_screen_is_not_shown() {
        let (mut core, mut heard) = core("before");
        let first_line = |heard: &mut UnboundedReceiver<Event>| {
            events(heard).into_iter().find_map(|event| match event {
                Event::ScreenChanged(frame) => {
                    Some(frame.lines[0].runs[0].text.clone())
                }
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
            matches!(&copied[..], [Event::TextCopied(text)] if text == "ahoj"),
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

    /// What the terminal says after `output`, in a few words.
    fn told(output: &str) -> Vec<String> {
        let (_core, mut heard) = core(output);
        let told = events(&mut heard).into_iter().map(|event| match event {
            Event::CommandStarted => "started".to_string(),
            Event::CommandEnded(code) => format!("ended {code:?}"),
            Event::NotificationAsked { title, body } => format!("{title}|{body}"),
            other => panic!("{other:?}"),
        });
        told.collect()
    }

    #[test]
    fn a_command_ends_once_with_its_code() {
        let run = |end: &str| {
            format!("{PROMPT}make\r\n\x1b]133;C\x07done\r\n\x1b]133;D{end}\x07")
        };
        assert_eq!(told(&run(";0")), ["started", "ended Some(0)"]);
        assert_eq!(told(&run(";2")), ["started", "ended Some(2)"]);
        assert_eq!(told(&run("")), ["started", "ended None"]);
        // An empty line and the first prompt have an end without a command.
        let nothing =
            format!("\x1b]133;D;0\x07{PROMPT}\r\n\x1b]133;D;0\x07{PROMPT}");
        assert_eq!(told(&nothing), [] as [String; 0]);
        // One whose end was not told does not go on until the next one.
        let lost = format!("\x1b]133;C\x07{PROMPT}\r\n\x1b]133;D;0\x07");
        assert_eq!(told(&lost), ["started"]);
        // The prompt on the right side and that of another line are no new prompts.
        let more =
            "\x1b]133;C\x07\x1b]133;P;k=r\x07\x1b]133;A;k=s\x07\x1b]133;D;1\x07";
        assert_eq!(told(more), ["started", "ended Some(1)"]);
    }

    #[test]
    fn a_program_asks_for_a_notification() {
        assert_eq!(told("\x1b]9;it is ready\x07"), ["|it is ready"]);
        let both = "\x1b]777;notify;Claude;needs you\x1b\\";
        assert_eq!(told(both), ["Claude|needs you"]);
        // This is how far a program is, which is no text for the user.
        assert_eq!(told("\x1b]9;4;1;50\x07"), [] as [String; 0]);
    }

    #[test]
    fn a_program_has_the_size_of_now() {
        let (mut core, mut heard, program) = core_of("");
        let asked = b"\x1b[14t\x1b[16t\x1b[18t";
        core.hear(Output::Bytes(asked.to_vec()));
        assert_eq!(program.take(), "\x1b[4;80;200t\x1b[6;20;10t\x1b[8;4;20t");

        core.obey(Command::Resize(Size {
            columns: 30,
            lines: 6,
            cell_width: 9,
            cell_height: 18,
        }));
        core.hear(Output::Bytes(asked.to_vec()));
        assert_eq!(program.take(), "\x1b[4;108;270t\x1b[6;18;9t\x1b[8;6;30t");
        let long = "abcdefghij".repeat(4);
        core.hear(Output::Bytes(long.clone().into_bytes()));
        let wrapped = [&long[..30], &long[30..]].join("\n");
        assert_eq!(screen(&mut core, &mut heard), wrapped);
    }

    #[test]
    fn a_program_gets_the_place_of_the_mouse_in_pixels() {
        let (mut core, _heard, program) = core_of("\x1b[?1003h\x1b[?1016h");
        let none = key::Mods::empty();
        // Near to the far corner, which is at 200 and 80.
        mouse(&mut core, MouseAction::Move, (18.5, 3.5), none);
        assert_eq!(program.take(), "\x1b[<35;185;70M");
        mouse(&mut core, MouseAction::Press(LEFT), (19.5, 3.5), none);
        assert_eq!(program.take(), "\x1b[<0;195;70M");
        mouse(&mut core, MouseAction::Release(LEFT), (15., 3.), none);
        assert_eq!(program.take(), "\x1b[<0;150;60m");

        core.obey(Command::Resize(Size {
            columns: 40,
            lines: 8,
            cell_width: 10,
            cell_height: 20,
        }));
        mouse(&mut core, MouseAction::Move, (38.5, 7.5), none);
        assert_eq!(program.take(), "\x1b[<35;385;150M");
        mouse(&mut core, MouseAction::Press(LEFT), (39.5, 7.5), none);
        assert_eq!(program.take(), "\x1b[<0;395;150M");
    }

    #[test]
    fn only_a_plain_click_moves_the_cursor() {
        let (mut core, _heard, program) = core_of(&format!("{PROMPT}echo abc"));
        // The cursor is at the cell 10.
        let click = |core: &mut Core, modifiers, clicks, is_coming| {
            for action in [MouseAction::Press(LEFT), MouseAction::Release(LEFT)] {
                core.obey(Command::Mouse(MouseInput {
                    action,
                    x: 75.,
                    y: 10.,
                    modifiers,
                    clicks,
                    is_coming,
                }));
            }
        };
        let none = key::Mods::empty();
        click(&mut core, none, 1, false);
        let back = "\x1b[D".repeat(3);
        assert_eq!(program.take(), back);
        // The second click of two selects a word.
        click(&mut core, none, 2, false);
        assert_eq!(program.take(), "", "a second click");
        for (modifiers, is_coming) in [
            (key::Mods::ALT, false),
            (key::Mods::CTRL, false),
            (none, true),
        ] {
            click(&mut core, modifiers, 1, is_coming);
            assert_eq!(program.take(), "", "{modifiers:?}, {is_coming}");
        }

        mouse(&mut core, MouseAction::Press(LEFT), (2.5, 0.5), none);
        mouse(&mut core, MouseAction::Move, (7.5, 0.5), none);
        mouse(&mut core, MouseAction::Release(LEFT), (7.5, 0.5), none);
        assert_eq!(program.take(), "", "a selection");
        // Let go without a press here, as after one in another terminal.
        mouse(&mut core, MouseAction::Release(LEFT), (7.5, 0.5), none);
        assert_eq!(program.take(), "", "no press");

        let options = Options {
            does_click_move: false,
            ..Options::default()
        };
        core.obey(Command::Configure(Arc::new(options)));
        click(&mut core, none, 1, false);
        assert_eq!(program.take(), "", "the user does not want it");
        core.obey(Command::Configure(Arc::default()));
        click(&mut core, none, 1, false);
        assert_eq!(program.take(), back);
    }

    #[test]
    fn a_click_reaches_the_last_line_of_the_screen() {
        // Two lines of an output and a command over the two that are left. The cursor is at its beginning.
        let written = format!("one\r\ntwo\r\n{PROMPT}{}\x1b[3;3H", "a".repeat(22));
        let (mut core, _heard) = core(&written);
        assert_eq!(moves(&mut core, 2, 3), 18 + 2);
        assert_eq!(moves(&mut core, 5, 2), 3);
        assert_eq!(moves(&mut core, 1, 1), 0);

        // What the command has written is under it.
        let run =
            format!("{PROMPT}{}\r\n\x1b]133;C\x07out\x1b[1;3H", "a".repeat(22));
        let (mut core, _heard) = super::tests::core(&run);
        assert_eq!(moves(&mut core, 1, 2), 0);
    }

    #[test]
    fn a_page_of_the_history_is_one_screen() {
        let lines: Vec<_> = (1..=20).map(|it| it.to_string()).collect();
        let (mut core, mut heard) = core(&lines.join("\r\n"));
        let mut shown = |scroll| {
            core.obey(Command::Scroll(scroll));
            screen(&mut core, &mut heard).replace('\n', " ")
        };
        assert_eq!(shown(Scroll::Bottom), "17 18 19 20");
        assert_eq!(shown(Scroll::Pages(-1)), "13 14 15 16");
        assert_eq!(shown(Scroll::Pages(-2)), "5 6 7 8");
        assert_eq!(shown(Scroll::Pages(1)), "9 10 11 12");
        assert_eq!(shown(Scroll::Top), "1 2 3 4");
    }

    #[test]
    fn a_selection_moves_the_history_only_over_the_edge() {
        let lines: Vec<_> = (1..=20).map(|it| it.to_string()).collect();
        let (mut core, mut heard) = core(&lines.join("\r\n"));
        core.obey(Command::Scroll(Scroll::Top));
        let mut pull_to = |row: f32| {
            let none = key::Mods::empty();
            core.obey(Command::Scroll(Scroll::Pages(-5)));
            core.obey(Command::Scroll(Scroll::Pages(1)));
            mouse(&mut core, MouseAction::Press(LEFT), (0.5, 1.5), none);
            mouse(&mut core, MouseAction::Move, (1.5, row), none);
            // Its time has come.
            let next = core.selecting.next_tick;
            core.selecting.next_tick = next.map(|_| Instant::now());
            let shown = screen(&mut core, &mut heard).replace('\n', " ");
            mouse(&mut core, MouseAction::Release(LEFT), (1.5, row), none);
            shown
        };
        assert_eq!(pull_to(3.5), "5 6 7 8");
        assert_eq!(pull_to(4.5), "6 7 8 9");
        assert_eq!(pull_to(-0.5), "4 5 6 7");
    }

    #[test]
    fn control_and_minus_write_once() {
        let (mut core, _heard, program) = core_of("");
        let mut given = |action| {
            core.obey(Command::Key(KeyInput {
                action,
                key: key::Key::Minus,
                modifiers: key::Mods::CTRL,
                consumed: key::Mods::empty(),
                text: None,
                unshifted: '-',
            }));
            program.take()
        };
        assert_eq!(given(key::Action::Press), "\x1f");
        assert_eq!(given(key::Action::Repeat), "\x1f");
        assert_eq!(given(key::Action::Release), "");
    }

    /// A terminal on its thread, as the window has it. It ends with the sender.
    fn started(
        process: Weak<dyn Process>,
        output: Receiver<Output>,
    ) -> (Sender<Command>, UnboundedReceiver<Event>) {
        let (events, heard) = futures::channel::mpsc::unbounded();
        let (commands, told) = crossbeam_channel::unbounded();
        start(Setup {
            options: Arc::default(),
            size: Size {
                columns: 20,
                lines: 4,
                cell_width: 10,
                cell_height: 20,
            },
            process,
            folder: PathBuf::from("/"),
            output,
            commands: told,
            events,
            ended: oneshot::channel().0,
        })
        .unwrap();
        (commands, heard)
    }

    /// Waits for an event. A failure is when it does not come in far more time than it takes.
    fn wait_for<T>(
        heard: &mut UnboundedReceiver<Event>,
        find: impl Fn(Event) -> Option<T>,
    ) -> T {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if let Some(found) = heard.try_recv().ok().and_then(&find) {
                return found;
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("it never came");
    }

    #[test]
    fn a_program_that_is_lost_is_told() {
        let (output, told) = crossbeam_channel::unbounded();
        let (_commands, mut heard) = started(Weak::<Nobody>::new(), told);
        drop(output);
        let why = wait_for(&mut heard, |event| match event {
            Event::Failed(why) => Some(why),
            _ => None,
        });
        assert_eq!(why, "Its program was lost");
    }

    #[test]
    fn a_picture_in_png_is_shown() {
        // One red pixel.
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
        let (output, told) = crossbeam_channel::unbounded();
        let (commands, mut heard) = started(Weak::<Nobody>::new(), told);
        let shown = format!("\x1b_Ga=T,f=100,c=2,r=1;{PNG}\x1b\\");
        output.send(Output::Bytes(shown.into_bytes())).unwrap();
        // The first frame can be older than the picture.
        commands.send(Command::Drawn).unwrap();
        let pixels = wait_for(&mut heard, |event| match event {
            Event::ScreenChanged(frame) => {
                frame.pictures.first().map(|it| it.image.pixels.clone())
            }
            _ => None,
        });
        assert_eq!(pixels, [0xff, 0, 0, 0xff]);
    }

    /// A program that writes more as soon as something of it was read.
    struct Endless(Sender<Output>);

    impl Process for Endless {
        fn write(&self, _: Vec<u8>) {}

        fn resize(&self, _: Size) {}

        fn took(&self, _: usize) {
            let more = Output::Bytes(vec![b'y'; 1 << 16]);
            // Nobody reads it after the end of the test.
            drop(self.0.send(more));
        }

        fn running(&self) -> Option<String> {
            None
        }

        fn folder(&self) -> Option<PathBuf> {
            None
        }
    }

    #[test]
    fn a_program_that_never_stops_writing_is_seen() {
        let (output, told) = crossbeam_channel::unbounded();
        let program: Arc<dyn Process> = Arc::new(Endless(output));
        program.took(0);
        let (_commands, mut heard) = started(Arc::downgrade(&program), told);
        wait_for(&mut heard, |event| {
            matches!(event, Event::ScreenChanged(_)).then_some(())
        });
    }
}

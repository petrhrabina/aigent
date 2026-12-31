//! One terminal in the window: Ghostty calls it a surface. It shows the frames of its [`Terminal`] and
//! gives it the keys and the mouse.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{self, Input, InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, ClipboardItem, Context, CursorHideMode,
    CursorStyle, DispatchPhase, Div, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent,
    Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, RenderImage, Role,
    ScrollDelta, ScrollEvent, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Subscription, Task, TestSupportExt, UTF16Selection, Window, canvas, div,
    px, relative, size,
};
use image::RgbaImage;
use libghostty_vt::selection::Adjustment;
use libghostty_vt::{key, mouse};
use settings::Settings;
use terminal::{
    Command, Frame, Id, Image, KeyInput, MouseAction, MouseInput, Scroll, Size,
    Terminal, TerminalEvent, Terminals,
};
use ui::confirm;
use window::WindowState;

use crate::actions::{
    Copy, EndSearch, ExtendSelectionDown, ExtendSelectionLeft, ExtendSelectionRight,
    ExtendSelectionUp, Paste, ScrollPageDown, ScrollPageUp, ScrollToBottom,
    ScrollToTop,
};
use crate::drawing::{self, CursorLook, Metrics, Painter};
use crate::{gamut, keys, look};

/// The context of the keys that hold only in a terminal.
const CONTEXT: &str = "Terminal";

/// How long the cursor is seen and how long it is not.
const BLINK: Duration = Duration::from_millis(600);

/// How long the new size is said after the last change of it.
const SIZE_SHOWN: Duration = Duration::from_millis(750);

/// How long the bar of the history is seen after the last move of it.
const BAR_SHOWN: Duration = Duration::from_secs(1);

/// How many lines one step of a wheel is. A trackpad says how far it goes by itself.
const WHEEL_STEP: f32 = 3.;

/// What a command of the window does in one terminal.
#[derive(Clone, Copy, Debug)]
pub enum Act {
    /// These bytes are for the program.
    Write(&'static [u8]),
    /// Moves the history by commands, up is negative.
    GoToPrompt(isize),
    Clear,
    SelectAll,
    /// Opens the field with the text to look for.
    Search,
    /// Takes the selected text for the one to look for.
    SearchSelection,
    /// Whether to the next one, which is the older one.
    Find(bool),
}

/// The bell that the tab of the terminal shows has come up or gone out.
pub(crate) struct BellChanged;

/// A picture as the display has it.
struct Drawn {
    /// Of which pixels it is made, or is being made.
    image: Arc<Image>,
    /// `None` until the first one is ready.
    pixels: Option<Arc<RenderImage>>,
    _making: Option<Task<()>>,
}

pub(crate) struct Surface {
    state: Entity<WindowState>,
    terminals: Entity<Terminals>,
    id: Id,
    terminal: Entity<Terminal>,
    settings: Arc<Settings>,
    focus: FocusHandle,
    /// Whether it is in the selected tab of its group.
    is_shown: bool,
    /// The last one that was to be seen.
    frame: Option<Arc<Frame>>,
    /// By the numbers that the program has given to them.
    images: HashMap<u32, Drawn>,
    has_bell: bool,

    metrics: Option<Metrics>,
    size: Option<Size>,
    /// Where the first cell was drawn the last time.
    origin: Point<Pixels>,

    /// The key that waits whether the input of macOS makes a text of it.
    pressed: Option<KeyInput>,
    /// A text that is being put together, such as an accent that waits for its letter.
    composed: Option<String>,
    /// The part of a line that the wheel has moved by.
    scrolled: f32,
    mouse: Option<(Point<Pixels>, Modifiers)>,
    /// The button that was pressed over it and is held.
    held: Option<Held>,

    search: Option<SearchBar>,
    is_blinked_off: bool,
    blinking: Option<Task<()>>,
    /// The size and the bar of the history are seen while these wait.
    size_shown: Option<Task<()>>,
    bar_shown: Option<Task<()>>,
    _watches: [Subscription; 5],
}

#[derive(Clone, Copy)]
struct Held {
    /// The press has brought the user here from elsewhere.
    is_coming: bool,
    /// Which one of those that follow each other it was.
    clicks: usize,
}

struct SearchBar {
    input: Entity<InputState>,
    _watch: Subscription,
}

impl Surface {
    pub fn new(
        state: Entity<WindowState>,
        terminals: Entity<Terminals>,
        id: Id,
        terminal: Entity<Terminal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let watches = [
            cx.on_focus_in(&focus, window, |this, window, cx| {
                this.focus_changed(true, window, cx);
            }),
            cx.on_focus_out(&focus, window, |this, _, window, cx| {
                this.focus_changed(false, window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if this.focus.is_focused(window) {
                    this.focus_changed(window.is_window_active(), window, cx);
                }
            }),
            cx.subscribe_in(&terminal, window, |this, _, event, window, cx| {
                this.hear(event, window, cx);
            }),
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.follow_settings(window, cx);
            }),
        ];
        let settings = state.read(cx).settings(cx).clone();
        terminal.update(cx, |it, _| it.configure(look::options(&settings)));
        Self {
            state,
            terminals,
            id,
            terminal,
            settings,
            focus,
            is_shown: false,
            frame: None,
            images: HashMap::new(),
            has_bell: false,
            metrics: None,
            size: None,
            origin: Point::default(),
            pressed: None,
            composed: None,
            scrolled: 0.,
            mouse: None,
            held: None,
            search: None,
            is_blinked_off: false,
            blinking: None,
            size_shown: None,
            bar_shown: None,
            _watches: watches,
        }
    }

    pub(crate) fn has_bell(&self) -> bool {
        self.has_bell
    }

    fn follow_settings(&mut self, window: &Window, cx: &mut Context<Self>) {
        let settings = self.state.read(cx).settings(cx);
        if Arc::ptr_eq(settings, &self.settings) {
            return;
        }
        self.settings = settings.clone();
        let options = look::options(&self.settings);
        self.terminal.update(cx, |it, _| it.configure(options));
        self.metrics = None;
        self.hide_mouse(window, cx);
        cx.notify();
    }

    fn tell(&self, command: Command, cx: &mut App) {
        self.terminal.update(cx, |it, _| it.tell(command));
    }

    /// Does what a command of the window or a key wants.
    pub fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let command = match act {
            Act::Write(bytes) => Command::Write(bytes.to_vec()),
            Act::GoToPrompt(by) => Command::Scroll(Scroll::Prompts(by)),
            Act::Clear => Command::ClearScreen,
            Act::SelectAll => Command::SelectAll,
            Act::Search => return self.open_search(window, cx),
            Act::SearchSelection => Command::SearchSelection,
            Act::Find(is_next) => Command::NavigateSearch(is_next),
        };
        self.tell(command, cx);
    }

    // What the terminal says

    /// Its tab was selected, or another one of its group.
    pub(crate) fn set_shown(
        &mut self,
        is_shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_shown = is_shown;
        if is_shown {
            self.show(window, cx);
            // The frame is as old as the last time it was seen.
            self.tell(Command::Drawn, cx);
        }
    }

    fn hear(
        &mut self,
        event: &TerminalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // The tab of a hidden one is drawn too, but no new output is seen by it.
            TerminalEvent::ScreenChanged if !self.is_shown => {}
            TerminalEvent::ScreenChanged => self.show(window, cx),
            // The tab says it, and the rest is up to the window.
            TerminalEvent::Ended
            | TerminalEvent::PathClicked { .. }
            | TerminalEvent::CommandEnded { .. }
            | TerminalEvent::NotificationAsked { .. } => {}
            TerminalEvent::BellRang => {
                let is_here = self.focus.is_focused(window);
                if !is_here || !window.is_window_active() {
                    self.has_bell = true;
                    cx.emit(BellChanged);
                }
            }
            TerminalEvent::TextCopied(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
            TerminalEvent::PasteHeld(text) => self.ask_to_paste(text, window, cx),
            TerminalEvent::LinkClicked(address) => cx.open_url(address),
            TerminalEvent::SelectionSearched(text) => {
                self.open_search(window, cx);
                if let Some(bar) = &self.search {
                    bar.input.update(cx, |it, cx| {
                        it.set_value(text.clone(), window, cx);
                    });
                }
            }
        }
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = self.terminal.read(cx).frame().cloned() else {
            return;
        };
        let before = self.frame.replace(frame.clone());
        let has_moved =
            before.is_some_and(|it| it.scrollbar.offset != frame.scrollbar.offset);
        let is_away =
            frame.scrollbar.offset + frame.scrollbar.len < frame.scrollbar.total;
        if has_moved && is_away {
            self.bar_shown = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(BAR_SHOWN).await;
                Self::later(&this, cx, |this| this.bar_shown = None);
            }));
        }
        self.make_pictures(&frame, window, cx);
        self.blink(window, cx);
        cx.notify();
    }

    /// Makes the pixels for the display of those pictures that are new, in the background as they can be
    /// millions. An animated one shows its last pixels until the next ones are there.
    fn make_pictures(
        &mut self,
        frame: &Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Those that are gone would stay in the memory of the display.
        let is_kept = |id: u32| frame.pictures.iter().any(|it| it.image.id == id);
        for (_, gone) in self.images.extract_if(|id, _| !is_kept(*id)) {
            forget(gone.pixels, window);
        }
        for image in frame.pictures.iter().map(|it| &it.image) {
            let known = self.images.get(&image.id);
            if known.is_some_and(|it| Arc::ptr_eq(&it.image, image)) {
                continue;
            }
            let source = image.clone();
            let making = cx.background_spawn(async move { pixels(&source) });
            let id = image.id;
            let making = cx.spawn_in(window, async move |this, cx| {
                let made = making.await;
                let taken = this.update_in(cx, |this, window, cx| {
                    if let Some(drawn) = this.images.get_mut(&id) {
                        let old = std::mem::replace(&mut drawn.pixels, made);
                        forget(old, window);
                        cx.notify();
                    }
                });
                if taken.is_err() {
                    tracing::debug!("a picture came to a closed terminal");
                }
            });
            let old = self.images.remove(&id).and_then(|it| it.pixels);
            self.images.insert(
                id,
                Drawn {
                    image: image.clone(),
                    pixels: old,
                    _making: Some(making),
                },
            );
        }
    }

    /// Changes something from a task, when the terminal is still there.
    fn later(
        this: &gpui_kit::WeakEntity<Self>,
        cx: &mut gpui_kit::AsyncApp,
        change: impl FnOnce(&mut Self),
    ) -> bool {
        let changed = this.update(cx, |this, cx| {
            change(this);
            cx.notify();
        });
        changed.is_ok()
    }

    /// The cursor blinks only where the user is. Each new frame shows it.
    fn blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.is_blinked_off = false;
        let cursor = self.frame.as_ref().and_then(|it| it.cursor.as_ref());
        let does_blink = cursor.is_some_and(|it| it.does_blink)
            && self.focus.is_focused(window)
            && window.is_window_active();
        self.blinking = does_blink.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(BLINK).await;
                    let is_there = Self::later(&this, cx, |this| {
                        this.is_blinked_off = !this.is_blinked_off;
                    });
                    if !is_there {
                        break;
                    }
                }
            })
        });
    }

    fn focus_changed(
        &mut self,
        is_focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tell(Command::Focus(is_focused), cx);
        self.hide_mouse(window, cx);
        if is_focused {
            self.select(cx);
            if std::mem::take(&mut self.has_bell) {
                cx.emit(BellChanged);
            }
        } else {
            self.composed = None;
        }
        self.blink(window, cx);
        cx.notify();
    }

    fn select(&self, cx: &mut Context<Self>) {
        self.terminals
            .update(cx, |terminals, cx| terminals.select(self.id, cx));
    }

    /// Takes the focus. The state is told at once, the event of the focus comes only with the next frame.
    pub(crate) fn come_to(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.select(cx);
    }

    /// Whether a letter hides the mouse is one switch for the whole application, so it is the setting of
    /// terminals only while the user is in one.
    fn hide_mouse(&self, window: &Window, cx: &mut App) {
        let context = window.context_stack();
        let is_terminal = context.iter().any(|it| it.contains(CONTEXT));
        let is_hidden = self.settings.terminal.hide_mouse_while_typing;
        cx.set_cursor_hide_mode(if is_terminal && !is_hidden {
            CursorHideMode::Never
        } else {
            CursorHideMode::default()
        });
    }

    // Keys

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Those of the search come here too.
        if !self.focus.is_focused(window) {
            return;
        }
        let pressed = &event.keystroke;
        self.pressed = None;
        // Those with the command key are for macOS.
        if pressed.modifiers.platform {
            return;
        }
        let action = if event.is_held {
            key::Action::Repeat
        } else {
            key::Action::Press
        };
        let Some(input) = keys::input(pressed, action) else {
            return;
        };
        // A held key would open the menu with accents.
        if keys::is_written(pressed) && !event.is_held {
            self.pressed = Some(input);
            return;
        }
        self.tell(Command::Key(input), cx);
        cx.stop_propagation();
    }

    fn on_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.platform || !self.focus.is_focused(window) {
            return;
        }
        if let Some(input) = keys::input(&event.keystroke, key::Action::Release) {
            self.tell(Command::Key(input), cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|it| it.text());
        if let Some(text) = text {
            let is_allowed = false;
            self.tell(Command::Paste { text, is_allowed }, cx);
        }
    }

    fn ask_to_paste(&self, text: &str, window: &mut Window, cx: &mut App) {
        let (terminal, text) = (self.terminal.clone(), text.to_string());
        let description = format!(
            "The program can take a line of it for a command and run it at once:\n\n{}",
            shortened(&text)
        );
        confirm(
            "Paste this text?",
            description,
            "Paste",
            move |cx| {
                let command = Command::Paste {
                    text: text.clone(),
                    is_allowed: true,
                };
                terminal.update(cx, |it, _| it.tell(command));
            },
            window,
            cx,
        );
    }

    /// Files that were dropped are written by their paths, so that a shell reads each as one word.
    fn on_drop(&mut self, files: &ExternalPaths, cx: &mut Context<Self>) {
        let paths = files.paths().iter();
        let paths: Vec<_> = paths.map(|it| escaped(&it.to_string_lossy())).collect();
        let command = Command::Paste {
            text: paths.join(" "),
            is_allowed: true,
        };
        self.tell(command, cx);
    }

    /// A program with the whole screen has no history here, so it gets the key.
    fn scroll(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        if self.frame.as_ref().is_some_and(|it| it.is_whole_screen) {
            cx.propagate();
        } else {
            self.tell(Command::Scroll(scroll), cx);
        }
    }

    /// Without a selection the program gets the key.
    fn extend(&mut self, by: Adjustment, cx: &mut Context<Self>) {
        if self.frame.as_ref().is_some_and(|it| it.has_selection) {
            self.tell(Command::AdjustSelection(by), cx);
        } else {
            cx.propagate();
        }
    }

    // The search

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
            let watch = cx.subscribe_in(
                &input,
                window,
                |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let needle = input.read(cx).value().to_string();
                        this.tell(Command::Search(needle), cx);
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.tell(Command::NavigateSearch(!shift), cx);
                    }
                    _ => {}
                },
            );
            self.search = Some(SearchBar {
                input,
                _watch: watch,
            });
        }
        if let Some(bar) = &self.search {
            bar.input.update(cx, |it, cx| it.focus(window, cx));
        }
        cx.notify();
    }

    /// Without a search the program gets the key.
    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_none() {
            return cx.propagate();
        }
        self.tell(Command::Search(String::new()), cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    // The mouse

    fn mouse_input(
        &self,
        action: MouseAction,
        position: Point<Pixels>,
        modifiers: Modifiers,
    ) -> Option<MouseInput> {
        let pixel = self.metrics.as_ref()?.pixel;
        let at = position - self.origin;
        Some(MouseInput {
            action,
            x: at.x / pixel,
            y: at.y / pixel,
            modifiers: keys::mods(modifiers),
            clicks: self.held.map_or(1, |it| it.clicks),
            is_coming: self.held.is_some_and(|it| it.is_coming),
        })
    }

    fn use_mouse(
        &mut self,
        action: MouseAction,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut App,
    ) {
        self.mouse = Some((position, modifiers));
        if let Some(input) = self.mouse_input(action, position, modifiers) {
            self.tell(Command::Mouse(input), cx);
        }
    }

    fn on_press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.held = Some(Held {
            is_coming: !self.focus.is_focused(window),
            clicks: event.click_count,
        });
        self.come_to(window, cx);
        if let Some(button) = button(event.button) {
            let action = MouseAction::Press(button);
            self.use_mouse(action, event.position, event.modifiers, cx);
        }
    }

    fn on_release(&mut self, event: &MouseUpEvent, cx: &mut App) {
        // It was pressed in another one.
        if self.held.is_none() {
            return;
        }
        if let Some(button) = button(event.button) {
            let action = MouseAction::Release(button);
            self.use_mouse(action, event.position, event.modifiers, cx);
        }
        self.held = None;
    }

    /// The terminal is told of each move only when it can do something with it.
    fn on_move(&mut self, event: &MouseMoveEvent, cx: &mut App) {
        let is_tracked = self.frame.as_ref().is_some_and(|it| it.is_mouse_tracked);
        let has_link = self
            .frame
            .as_ref()
            .is_some_and(|it| it.marks.link.is_some());
        let is_used = event.pressed_button.is_some()
            || is_tracked
            || has_link
            || event.modifiers.platform;
        if is_used {
            self.use_mouse(MouseAction::Move, event.position, event.modifiers, cx);
        } else {
            self.mouse = Some((event.position, event.modifiers));
        }
    }

    /// A link is seen as soon as the command key is pressed over it.
    fn on_modifiers(&mut self, event: &ModifiersChangedEvent, cx: &mut App) {
        if let Some((position, before)) = self.mouse
            && before.platform != event.modifiers.platform
        {
            self.use_mouse(MouseAction::Move, position, event.modifiers, cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, cx: &mut App) {
        let Some(metrics) = &self.metrics else {
            return;
        };
        self.scrolled += match event.delta {
            ScrollDelta::Pixels(by) => by.y / metrics.cell.height,
            ScrollDelta::Lines(by) => by.y * WHEEL_STEP,
        };
        let lines = self.scrolled.trunc();
        self.scrolled -= lines;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "it is a whole number, and one move of the wheel is not of billions of lines"
        )]
        let lines = lines as i32;
        if lines != 0 {
            let action = MouseAction::Wheel(lines);
            self.use_mouse(action, event.position, event.modifiers, cx);
        }
    }

    // How it looks

    /// Is called while it is drawn, so what draws it again comes right after.
    fn place(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Metrics {
        let pixel = px(1. / window.scale_factor());
        let known = self.metrics.take().filter(|it| it.pixel == pixel);
        let metrics = known.unwrap_or_else(|| {
            let line_height = self.settings.terminal_line_height();
            Metrics::new(self.settings.terminal_font(), line_height, window)
        });
        self.metrics = Some(metrics.clone());
        self.origin = bounds.origin;
        let size = metrics.fit(bounds.size);
        if self.size != Some(size) {
            let is_first = self.size.replace(size).is_none();
            let (terminals, id) = (self.terminals.clone(), self.id);
            let shell = look::chosen_shell(&self.settings);
            // The first one starts the program.
            cx.defer(move |cx| {
                terminals.update(cx, |it, cx| it.fit(id, size, shell, cx));
            });
            if !is_first {
                cx.defer_in(window, |this, _, cx| this.say_size(cx));
            }
        }
        metrics
    }

    fn say_size(&mut self, cx: &mut Context<Self>) {
        self.size_shown = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SIZE_SHOWN).await;
            Self::later(&this, cx, |this| this.size_shown = None);
        }));
        cx.notify();
    }

    fn cursor_look(&self, window: &Window) -> CursorLook {
        if !self.focus.is_focused(window) || !window.is_window_active() {
            CursorLook::Hollow
        } else if self.is_blinked_off || self.composed.is_some() {
            CursorLook::Hidden
        } else {
            CursorLook::Whole
        }
    }

    fn paint(
        this: &Entity<Self>,
        bounds: Bounds<Pixels>,
        (metrics, hitbox): (Metrics, Hitbox),
        window: &mut Window,
        cx: &mut App,
    ) {
        let surface = this.read(cx);
        let look = surface.cursor_look(window);
        let focus = surface.focus.clone();
        let mut cursor = CursorStyle::IBeam;
        if let Some(frame) = surface.frame.clone() {
            cursor = cursor_style(&frame);
            let shaped = drawing::shape(&frame, &metrics, window);
            let painter = Painter {
                metrics: &metrics,
                origin: bounds.origin,
                images: &|id| surface.images.get(&id)?.pixels.clone(),
            };
            drawing::paint(&frame, &shaped, &painter, look, window);
            let terminal = surface.terminal.clone();
            terminal.update(cx, |it, _| it.tell(Command::Drawn));
        }
        window.set_cursor_style(cursor, &hitbox);
        let input = ElementInputHandler::new(bounds, this.clone());
        window.handle_input(&focus, input, cx);
        Self::listen(this, &Rc::new(hitbox), window);
    }

    /// The mouse is listened to by the window and not by an element, as a selection goes on outside of
    /// the terminal too.
    fn listen(this: &Entity<Self>, hitbox: &Rc<Hitbox>, window: &mut Window) {
        let (surface, over) = (this.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.is_hovered(window) {
                surface.update(cx, |it, cx| it.on_press(event, window, cx));
            }
        });
        let surface = this.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                surface.update(cx, |it, cx| it.on_release(event, cx));
            }
        });
        let (surface, over) = (this.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            // What was pressed here goes on also out of the terminal.
            let is_ours = match event.pressed_button {
                Some(_) => surface.read(cx).held.is_some(),
                None => over.is_hovered(window),
            };
            if phase == DispatchPhase::Bubble && is_ours {
                surface.update(cx, |it, cx| it.on_move(event, cx));
            }
        });
        let (surface, over) = (this.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.should_handle_scroll(window) {
                surface.update(cx, |it, cx| it.on_scroll(event, cx));
                cx.stop_propagation();
            }
        });
    }

    /// A small text over the terminal.
    fn note(&self, text: impl Into<SharedString>) -> gpui_kit::Div {
        let foreground = look::foreground(&self.settings);
        let background = look::background(&self.settings);
        div()
            .absolute()
            .px_2()
            .py_0p5()
            .text_size(px(12.))
            .bg(background.blend(foreground.opacity(0.12)))
            .text_color(foreground)
            .child(text.into())
    }

    fn overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if let Some(size) = self.size.filter(|_| self.size_shown.is_some()) {
            let text = format!("{} ⨯ {}", size.columns, size.lines);
            let centered = div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(self.note(text).relative().rounded_md());
            overlays.push(centered.into_any_element());
        }
        let frame = self.frame.as_ref();
        if let Some(link) = frame.and_then(|it| it.marks.link.as_ref()) {
            let address = shortened(&link.address);
            let note = self.note(address).left_0().bottom_0().rounded_tr_md();
            overlays.push(note.into_any_element());
        }
        if self.bar_shown.is_some()
            && let Some(bar) = frame.map(|it| it.scrollbar)
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "it is only a place on the display"
            )]
            let part = |rows: u64| rows as f32 / bar.total.max(1) as f32;
            let thumb = div()
                .absolute()
                .right(px(2.))
                .w(px(7.))
                .top(relative(part(bar.offset)))
                .h(relative(part(bar.len).max(0.02)))
                .rounded_full()
                .bg(look::foreground(&self.settings).opacity(0.4));
            overlays.push(thumb.into_any_element());
        }
        if let Some(bar) = &self.search {
            overlays.push(self.search_bar(bar, cx).into_any_element());
        }
        overlays
    }

    fn search_bar(
        &self,
        bar: &SearchBar,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let found = self.frame.as_ref().and_then(|it| it.marks.search);
        let count = match found {
            Some((0, count)) => count.to_string(),
            Some((at, count)) => format!("{at}/{count}"),
            None => String::new(),
        };
        self.note("")
            .id("terminal-search")
            .test_support()
            .occlude()
            .top_1()
            .right_1()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .on_action(cx.listener(|this, _: &input::Escape, window, cx| {
                this.close_search(window, cx);
            }))
            .child(
                div()
                    .w(px(200.))
                    .child(Input::new(&bar.input).appearance(false)),
            )
            .child(
                div()
                    .id("terminal-found")
                    .role(Role::Label)
                    .aria_label(count.clone())
                    .test_support()
                    .min_w(px(30.))
                    .child(count),
            )
    }
}

impl EventEmitter<BellChanged> for Surface {}

impl Focusable for Surface {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Surface {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        ui::built("terminal");
        let (placed, painted) = (cx.entity(), cx.entity());
        let cells = canvas(
            move |bounds, window, cx| {
                let metrics =
                    placed.update(cx, |it, cx| it.place(bounds, window, cx));
                (
                    metrics,
                    window.insert_hitbox(bounds, HitboxBehavior::Normal),
                )
            },
            move |bounds, ready, window, cx| {
                Self::paint(&painted, bounds, ready, window, cx);
            },
        );
        let composed = self.composed.as_ref().map(|text| {
            let caret = self.caret();
            self.note(text.clone())
                .px_0()
                .py_0()
                .left(caret.origin.x - self.origin.x)
                .top(caret.origin.y - self.origin.y)
                .underline()
        });
        // A program can choose the background, then it is also around the cells.
        let background = self.frame.as_ref().map(|it| gamut::hsla(it.background));
        let background =
            background.unwrap_or_else(|| look::background(&self.settings));
        let screen = div()
            .id("terminal")
            .relative()
            .size_full()
            .bg(background)
            .key_context(CONTEXT)
            .track_focus(&self.focus);
        let screen = Self::with_actions(screen, cx);
        screen
            .test_support()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_modifiers_changed(cx.listener(|this, event, _, cx| {
                this.on_modifiers(event, cx);
            }))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                this.on_drop(files, cx);
            }))
            .p(px(self.settings.terminal_padding()))
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(cells.size_full())
                    .children(composed),
            )
            .children(self.overlays(cx))
    }
}

impl Surface {
    /// The actions that hold only with the focus in the terminal.
    fn with_actions(screen: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let screen = screen
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                this.tell(Command::Copy, cx);
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            // The menu of the application has one Copy and Paste for all, that of the text fields.
            .on_action(cx.listener(|this, _: &input::Copy, _, cx| {
                this.tell(Command::Copy, cx);
            }))
            .on_action(cx.listener(|this, _: &input::Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &EndSearch, window, cx| {
                this.close_search(window, cx);
            }));
        let screen = screen
            .on_action(cx.listener(|this, _: &ScrollPageUp, _, cx| {
                this.scroll(Scroll::Pages(-1), cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollPageDown, _, cx| {
                this.scroll(Scroll::Pages(1), cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollToTop, _, cx| {
                this.scroll(Scroll::Top, cx);
            }))
            .on_action(cx.listener(|this, _: &ScrollToBottom, _, cx| {
                this.scroll(Scroll::Bottom, cx);
            }));
        screen
            .on_action(cx.listener(|this, _: &ExtendSelectionLeft, _, cx| {
                this.extend(Adjustment::Left, cx);
            }))
            .on_action(cx.listener(|this, _: &ExtendSelectionRight, _, cx| {
                this.extend(Adjustment::Right, cx);
            }))
            .on_action(cx.listener(|this, _: &ExtendSelectionUp, _, cx| {
                this.extend(Adjustment::Up, cx);
            }))
            .on_action(cx.listener(|this, _: &ExtendSelectionDown, _, cx| {
                this.extend(Adjustment::Down, cx);
            }))
    }

    /// The cell of the cursor in the window.
    fn caret(&self) -> Bounds<Pixels> {
        let cursor = self.frame.as_ref().and_then(|it| it.cursor.as_ref());
        match (cursor, &self.metrics) {
            (Some(cursor), Some(metrics)) => {
                metrics.cells(self.origin, cursor.row, cursor.columns.clone())
            }
            _ => Bounds::new(self.origin, size(px(0.), px(0.))),
        }
    }
}

/// The input of macOS, which puts letters together. The terminal has no text that it could change, so it
/// says only where the cursor is.
impl EntityInputHandler for Surface {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let composed = self.composed.as_ref()?;
        Some(0..composed.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composed = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_composed = self.composed.take().is_some();
        let pressed = self.pressed.take();
        // The key is the one that has written the text, unless the text was put together from more.
        let command = match pressed.filter(|_| !was_composed) {
            Some(pressed) => Command::Key(KeyInput {
                text: Some(text.to_string()),
                ..pressed
            }),
            None => Command::Write(text.as_bytes().to_vec()),
        };
        self.tell(command, cx);
        // The letter itself is drawn once the program has written it.
        if was_composed {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pressed = None;
        self.composed = (!text.is_empty()).then(|| text.to_string());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.caret())
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// The pixels as GPUI has them: blue, green, red and alpha, in the colours of the display.
fn pixels(image: &Image) -> Option<Arc<RenderImage>> {
    let (pixels, _) = image.pixels.as_chunks::<4>();
    let pixels = pixels.iter().flat_map(|&[red, green, blue, alpha]| {
        let [red, green, blue] = gamut::pixel([red, green, blue]);
        [blue, green, red, alpha]
    });
    let (width, height) = image.size;
    let Some(made) = RgbaImage::from_raw(width, height, pixels.collect()) else {
        tracing::warn!("a picture of a program cannot be drawn");
        return None;
    };
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(made)])))
}

/// Takes a picture out of the memory of the display.
fn forget(pixels: Option<Arc<RenderImage>>, window: &mut Window) {
    if let Some(pixels) = pixels
        && let Err(error) = window.drop_image(pixels)
    {
        tracing::warn!("a picture is not forgotten: {error:#}");
    }
}

fn button(button: MouseButton) -> Option<mouse::Button> {
    Some(match button {
        MouseButton::Left => mouse::Button::Left,
        MouseButton::Right => mouse::Button::Right,
        MouseButton::Middle => mouse::Button::Middle,
        MouseButton::Navigate(_) => return None,
    })
}

/// The mouse over a link is a hand, and otherwise as the program wants it.
fn cursor_style(frame: &Frame) -> CursorStyle {
    if frame.marks.link.is_some() {
        return CursorStyle::PointingHand;
    }
    match frame.mouse_shape {
        mouse::Shape::Pointer => CursorStyle::PointingHand,
        mouse::Shape::Crosshair | mouse::Shape::Cell => CursorStyle::Crosshair,
        mouse::Shape::Grab => CursorStyle::OpenHand,
        mouse::Shape::Grabbing => CursorStyle::ClosedHand,
        mouse::Shape::ColResize | mouse::Shape::EwResize => {
            CursorStyle::ResizeLeftRight
        }
        mouse::Shape::RowResize | mouse::Shape::NsResize => {
            CursorStyle::ResizeUpDown
        }
        mouse::Shape::Text if !frame.is_mouse_tracked => CursorStyle::IBeam,
        _ => CursorStyle::Arrow,
    }
}

fn shortened(text: &str) -> String {
    const LONGEST: usize = 200;
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// With a backslash before all that a shell would not take for a part of a word.
fn escaped(path: &str) -> String {
    let mut escaped = String::with_capacity(path.len());
    for letter in path.chars() {
        let is_plain = letter.is_alphanumeric() || "/._-+,:@%".contains(letter);
        if !is_plain {
            escaped.push('\\');
        }
        escaped.push(letter);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_one_word_for_a_shell() {
        assert_eq!(escaped("/a b/ž (1).png"), r"/a\ b/ž\ \(1\).png");
    }

    #[test]
    fn a_picture_has_the_colours_and_the_order_of_the_display() {
        let image = Image {
            id: 1,
            size: (1, 1),
            pixels: vec![255, 0, 0, 200],
        };
        let made = pixels(&image).unwrap();
        assert_eq!(made.as_bytes(0), Some(&[35, 51, 234, 200][..]));
    }

    #[test]
    fn a_long_text_is_cut_between_letters() {
        assert_eq!(shortened("ab"), "ab");
        assert_eq!(shortened(&"ž".repeat(300)).chars().count(), 201);
    }
}

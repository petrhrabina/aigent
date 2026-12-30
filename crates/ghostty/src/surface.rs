//! One terminal in the window: Ghostty calls it a surface. It shows the frames of its [`Emulator`] and
//! gives it the keys and the mouse.

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::unbounded;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, ClipboardItem, Context, CursorStyle,
    DispatchPhase, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, Hitbox, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, KeyUpEvent,
    Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, NoAction, ParentElement, Pixels, Point, PromptLevel, Render,
    ScrollDelta, ScrollEvent, SharedString, Styled, Subscription, Task,
    TestSupportExt, UTF16Selection, Window, canvas, div, px, relative, size,
};
use libghostty_vt::{key, mouse};

use crate::config::Config;
use crate::drawing::{self, CursorLook, Metrics};
use crate::emulator::{Command, Emulator, Event, KeyInput, MouseAction, MouseInput};
use crate::frame::Frame;
use crate::gamut::hsla;
use crate::keybinds::{Action, FontSize, SurfaceAction};
use crate::keys;
use crate::shell::{self, Size};

/// Where the keys of a terminal hold.
const CONTEXT: &str = "Terminal";

/// How long the cursor is seen and how long it is not.
const BLINK: Duration = Duration::from_millis(600);

/// How long the new size is said after the last change of it.
const SIZE_SHOWN: Duration = Duration::from_millis(750);

/// How long the bar of the history is seen after the last move of it.
const BAR_SHOWN: Duration = Duration::from_secs(1);

/// The font is not made smaller or bigger than this.
const FONT_SIZES: Range<f32> = 4.0..200.0;

/// The kit moves the focus by the tabulator, in a terminal it belongs to the program. Is called after the
/// kit has bound its keys.
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NoAction, Some(CONTEXT)),
        KeyBinding::new("shift-tab", NoAction, Some(CONTEXT)),
    ]);
}

/// What the window has to know of a terminal.
pub(crate) enum SurfaceEvent {
    /// A key whose action is not about this terminal alone.
    Action(Action),
    /// Its title or its bell, which the title says.
    Titled,
    /// The user has come to it.
    Focused,
    /// Its shell has ended, so there is nothing to show.
    Closed,
}

pub(crate) struct Surface {
    config: Arc<Config>,
    focus: FocusHandle,
    folder: PathBuf,
    emulator: Option<Emulator>,
    /// The number of the process of the shell, while it runs.
    pid: Option<u32>,
    frame: Option<Rc<Frame>>,
    title: Option<String>,
    has_bell: bool,
    /// Why it does not run.
    failure: Option<String>,

    font_size: f32,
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
    listening: Option<Task<()>>,
    _watches: [Subscription; 2],
}

#[derive(Clone, Copy)]
struct Held {
    /// The press has brought the user here from elsewhere.
    is_coming: bool,
}

struct SearchBar {
    input: Entity<InputState>,
    _watch: Subscription,
}

impl Surface {
    pub fn new(
        config: Arc<Config>,
        folder: PathBuf,
        font_size: f32,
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
        ];
        Self {
            config,
            focus,
            folder,
            emulator: None,
            pid: None,
            frame: None,
            title: None,
            has_bell: false,
            failure: None,
            font_size,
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
            listening: None,
            _watches: watches,
        }
    }

    pub fn title(&self) -> SharedString {
        let title = self.config.title.as_ref().or(self.title.as_ref());
        let title = title.filter(|it| !it.is_empty()).cloned();
        let title = title.unwrap_or_else(|| {
            let folder = self.folder();
            let name = folder.file_name().unwrap_or(folder.as_os_str());
            name.to_string_lossy().into_owned()
        });
        if self.has_bell {
            format!("🔔 {title}").into()
        } else {
            title.into()
        }
    }

    /// The folder that the shell is in, where a new terminal starts.
    pub fn folder(&self) -> PathBuf {
        let folder = self.pid.and_then(shell::folder_of);
        folder.unwrap_or_else(|| self.folder.clone())
    }

    /// What would end with it.
    pub fn running(&self) -> Option<String> {
        self.pid.and_then(shell::running_in)
    }

    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    #[cfg(test)]
    pub fn frame(&self) -> Option<Frame> {
        self.frame.as_deref().cloned()
    }

    /// The size of the cells, once it was drawn.
    pub fn cell(&self) -> Option<gpui_kit::Size<Pixels>> {
        self.metrics.as_ref().map(|it| it.cell)
    }

    pub fn configure(&mut self, config: Arc<Config>, cx: &mut Context<Self>) {
        // A size that the user has changed by a key stays.
        if self.font_size.to_bits() == self.config.font_size.to_bits() {
            self.font_size = config.font_size;
        }
        self.config = config.clone();
        self.metrics = None;
        self.tell(Command::Configure(config));
        cx.notify();
    }

    pub(crate) fn change_font(&mut self, by: FontSize, cx: &mut Context<Self>) {
        self.font_size = match by {
            FontSize::By(points) => self.font_size + points,
            FontSize::Reset => self.config.font_size,
        }
        .clamp(FONT_SIZES.start, FONT_SIZES.end);
        self.metrics = None;
        cx.notify();
    }

    fn tell(&self, command: Command) {
        if let Some(emulator) = &self.emulator {
            emulator.tell(command);
        }
    }

    // What the terminal says

    /// Starts the shell with the first size that is known.
    fn start(&mut self, size: Size, window: &mut Window, cx: &mut Context<Self>) {
        let (events, mut heard) = unbounded();
        let started =
            Emulator::start(self.config.clone(), self.folder.clone(), size, events);
        match started {
            Ok(emulator) => self.emulator = Some(emulator),
            Err(error) => {
                tracing::error!("a terminal does not start: {error}");
                self.failure = Some(error.to_string());
                return;
            }
        }
        self.listening = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = heard.next().await {
                let told = this.update_in(cx, |this, window, cx| {
                    this.hear(event, window, cx);
                });
                if told.is_err() {
                    break;
                }
            }
        }));
    }

    fn hear(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Started(pid) => self.pid = Some(pid),
            Event::Frame(frame) => self.show(*frame, window, cx),
            Event::Title(title) => {
                self.title = Some(title);
                cx.emit(SurfaceEvent::Titled);
            }
            Event::Bell => {
                let is_here = self.focus.is_focused(window);
                if !is_here || !window.is_window_active() {
                    self.has_bell = true;
                    cx.emit(SurfaceEvent::Titled);
                }
            }
            Event::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Event::UnsafePaste(text) => Self::ask_to_paste(text, window, cx),
            Event::Open(address) => cx.open_url(&address),
            Event::Searched(text) => {
                self.open_search(window, cx);
                if let Some(bar) = &self.search {
                    bar.input
                        .update(cx, |it, cx| it.set_value(text, window, cx));
                }
            }
            Event::Ended(code) => {
                self.pid = None;
                tracing::debug!("the shell has ended with {code:?}");
                cx.emit(SurfaceEvent::Closed);
            }
            Event::Failed(reason) => {
                self.failure = Some(reason);
                cx.notify();
            }
        }
    }

    fn show(&mut self, frame: Frame, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.frame.replace(Rc::new(frame));
        let Some(frame) = &self.frame else {
            return;
        };
        let has_moved = before
            .as_ref()
            .is_some_and(|it| it.scrollbar.offset != frame.scrollbar.offset);
        let is_away =
            frame.scrollbar.offset + frame.scrollbar.len < frame.scrollbar.total;
        if has_moved && is_away {
            self.bar_shown = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(BAR_SHOWN).await;
                Self::later(&this, cx, |this| this.bar_shown = None);
            }));
        }
        // The pictures that are gone would stay in the memory of the display.
        for old in before.iter().flat_map(|it| &it.pictures) {
            let is_kept =
                frame.pictures.iter().any(|it| it.image.id == old.image.id);
            if !is_kept && let Err(error) = window.drop_image(old.image.clone()) {
                tracing::warn!("a picture is not forgotten: {error:#}");
            }
        }
        self.blink(window, cx);
        cx.notify();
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
        self.tell(Command::Focus(is_focused));
        if is_focused {
            cx.emit(SurfaceEvent::Focused);
            if std::mem::take(&mut self.has_bell) {
                cx.emit(SurfaceEvent::Titled);
            }
        } else {
            self.composed = None;
        }
        self.blink(window, cx);
        cx.notify();
    }

    /// The window has come to the front or has gone.
    pub(crate) fn activation_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus.is_focused(window) {
            self.focus_changed(window.is_window_active(), window, cx);
        }
    }

    // Keys

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pressed = &event.keystroke;
        self.pressed = None;
        let action = self.config.keybinds.action_of(pressed).cloned();
        if let Some(action) = action.filter(|_| self.composed.is_none())
            && self.act(action, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        // The rest with the command key is for macOS.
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
        self.tell(Command::Key(input));
        cx.stop_propagation();
    }

    fn on_key_up(
        &mut self,
        event: &KeyUpEvent,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.platform {
            return;
        }
        if let Some(input) = keys::input(&event.keystroke, key::Action::Release) {
            self.tell(Command::Key(input));
        }
    }

    /// Does what a key is bound to. False when there is nothing to do, so the program gets the key.
    fn act(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            Action::Ignore => true,
            Action::Surface(action) => self.do_own(action, window, cx),
            action => {
                cx.emit(SurfaceEvent::Action(action));
                true
            }
        }
    }

    fn do_own(
        &mut self,
        action: SurfaceAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let has_selection = self.frame.as_ref().is_some_and(|it| it.has_selection);
        let command = match action {
            SurfaceAction::Text(bytes) => Command::Write(bytes),
            SurfaceAction::Copy => Command::Copy,
            SurfaceAction::Paste => {
                let text = cx.read_from_clipboard().and_then(|it| it.text());
                let Some(text) = text else {
                    return true;
                };
                Command::Paste {
                    text,
                    is_allowed: false,
                }
            }
            SurfaceAction::SelectAll => Command::SelectAll,
            SurfaceAction::AdjustSelection(_) if !has_selection => return false,
            SurfaceAction::AdjustSelection(by) => Command::AdjustSelection(by),
            SurfaceAction::Scroll(scroll) => Command::Scroll(scroll),
            SurfaceAction::ClearScreen => Command::ClearScreen,
            SurfaceAction::Reset => Command::Reset,
            SurfaceAction::StartSearch => {
                self.open_search(window, cx);
                return true;
            }
            SurfaceAction::SearchSelection => Command::SearchSelection,
            SurfaceAction::EndSearch => {
                return self.close_search(window, cx);
            }
            SurfaceAction::NavigateSearch(is_next) => {
                Command::NavigateSearch(is_next)
            }
        };
        self.tell(command);
        true
    }

    fn ask_to_paste(text: String, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Paste this text?",
            Some(
                "It has more lines, so the shell can run a part of it at once. \n\n"
                    .to_string()
                    .as_str(),
            )
            .map(|it| format!("{it}{}", shortened(&text)))
            .as_deref(),
            &["Paste", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                Self::later(&this, cx, |this| {
                    this.tell(Command::Paste {
                        text,
                        is_allowed: true,
                    });
                });
            }
        })
        .detach();
    }

    /// Files that were dropped are written by their paths, so that a shell reads each as one word.
    fn on_drop(&mut self, files: &ExternalPaths) {
        let paths = files.paths().iter();
        let paths: Vec<_> = paths.map(|it| escaped(&it.to_string_lossy())).collect();
        self.tell(Command::Paste {
            text: paths.join(" "),
            is_allowed: true,
        });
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
                        this.tell(Command::Search(needle));
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.tell(Command::NavigateSearch(!shift));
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

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.search.take().is_none() {
            return false;
        }
        self.tell(Command::Search(String::new()));
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    /// The keys while the user writes what to look for.
    fn on_search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = self.config.keybinds.action_of(&event.keystroke).cloned();
        let is_ours = match action {
            Some(Action::Surface(
                action @ (SurfaceAction::EndSearch
                | SurfaceAction::StartSearch
                | SurfaceAction::NavigateSearch(_)),
            )) => self.do_own(action, window, cx),
            _ => false,
        };
        if is_ours {
            cx.stop_propagation();
        }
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
            is_coming: self.held.is_some_and(|it| it.is_coming),
        })
    }

    fn use_mouse(
        &mut self,
        action: MouseAction,
        position: Point<Pixels>,
        modifiers: Modifiers,
    ) {
        self.mouse = Some((position, modifiers));
        if let Some(input) = self.mouse_input(action, position, modifiers) {
            self.tell(Command::Mouse(input));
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
        });
        self.focus.focus(window, cx);
        if let Some(button) = button(event.button) {
            let action = MouseAction::Press(button);
            self.use_mouse(action, event.position, event.modifiers);
        }
    }

    fn on_release(&mut self, event: &MouseUpEvent) {
        // It was pressed in another one.
        if self.held.is_none() {
            return;
        }
        if let Some(button) = button(event.button) {
            let action = MouseAction::Release(button);
            self.use_mouse(action, event.position, event.modifiers);
        }
        self.held = None;
    }

    /// The terminal is told of each move only when it can do something with it.
    fn on_move(&mut self, event: &MouseMoveEvent) {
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
            self.use_mouse(MouseAction::Move, event.position, event.modifiers);
        } else {
            self.mouse = Some((event.position, event.modifiers));
        }
    }

    /// A link is seen as soon as the command key is pressed over it.
    fn on_modifiers(&mut self, event: &ModifiersChangedEvent) {
        if let Some((position, before)) = self.mouse
            && before.platform != event.modifiers.platform
        {
            self.use_mouse(MouseAction::Move, position, event.modifiers);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent) {
        let Some(metrics) = &self.metrics else {
            return;
        };
        self.scrolled += match event.delta {
            ScrollDelta::Pixels(by) => {
                by.y / metrics.cell.height * self.config.wheel_precise
            }
            ScrollDelta::Lines(by) => by.y * self.config.wheel_discrete,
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
            self.use_mouse(action, event.position, event.modifiers);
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
        let metrics = match self.metrics.take().filter(|it| it.pixel == pixel) {
            Some(metrics) => metrics,
            None => Metrics::new(&self.config, self.font_size, window),
        };
        self.metrics = Some(metrics.clone());
        self.origin = bounds.origin;
        let size = metrics.fit(bounds.size);
        if self.size != Some(size) {
            let is_first = self.size.replace(size).is_none();
            if is_first {
                self.start(size, window, cx);
            } else {
                self.tell(Command::Resize(size));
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
            drawing::paint(&frame, &shaped, &metrics, bounds.origin, look, window);
            surface.tell(Command::Drawn);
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
                surface.update(cx, |it, _| it.on_release(event));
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
                surface.update(cx, |it, _| it.on_move(event));
            }
        });
        let (surface, over) = (this.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.should_handle_scroll(window) {
                surface.update(cx, |it, _| it.on_scroll(event));
                cx.stop_propagation();
            }
        });
    }

    fn foreground(&self) -> Hsla {
        hsla(self.config.foreground)
    }

    fn background(&self) -> Hsla {
        hsla(self.config.background)
    }

    /// A small text over the terminal.
    fn note(&self, text: impl Into<SharedString>) -> gpui_kit::Div {
        div()
            .absolute()
            .px_2()
            .py_0p5()
            .text_size(px(12.))
            .bg(self.background().blend(self.foreground().opacity(0.12)))
            .text_color(self.foreground())
            .child(text.into())
    }

    fn overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if let Some(size) = self.size.filter(|_| self.size_shown.is_some()) {
            let text = format!("{} ⨯ {}", size.columns, size.rows);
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
        if let Some(reason) = &self.failure {
            let note = self.note(reason.clone()).left_0().bottom_0();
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
                .bg(self.foreground().opacity(0.4));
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
            .id("search")
            .test_support()
            .occlude()
            .top_1()
            .right_1()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .capture_key_down(cx.listener(Self::on_search_key))
            .child(
                div()
                    .w(px(200.))
                    .child(Input::new(&bar.input).appearance(false)),
            )
            .child(div().min_w(px(30.)).child(count))
    }
}

impl EventEmitter<SurfaceEvent> for Surface {}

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
        let (placed, painted) = (cx.entity(), cx.entity());
        let screen = canvas(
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
        let (x, y) = (self.config.padding_x, self.config.padding_y);
        // A program can choose the background, then it is also around the cells.
        let background = self.frame.as_ref().map(|it| it.background);
        let background = background.filter(|it| *it != self.background());
        div()
            .id("surface")
            .test_support()
            .relative()
            .size_full()
            .when_some(background, Styled::bg)
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_modifiers_changed(cx.listener(|this, event, _, _| {
                this.on_modifiers(event);
            }))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, _| {
                this.on_drop(files);
            }))
            .pl(px(x.0))
            .pr(px(x.1))
            .pt(px(y.0))
            .pb(px(y.1))
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(screen.size_full())
                    .children(composed),
            )
            .children(self.overlays(cx))
    }
}

impl Surface {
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
        self.tell(command);
        cx.notify();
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
    fn a_long_text_is_cut_between_letters() {
        assert_eq!(shortened("ab"), "ab");
        assert_eq!(shortened(&"ž".repeat(300)).chars().count(), 201);
    }
}
